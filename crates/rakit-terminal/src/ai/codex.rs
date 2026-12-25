//! Codex App Server transport ported from RaKit settings/codex_hints.rs.

use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
};

const PROTOCOL_ERROR: &str = "Unable to get a response from Codex App Server.";

pub struct CodexSession {
    server: tokio::sync::Mutex<Option<Server>>,
    shutdown: async_channel::Sender<()>,
    stopped: async_channel::Receiver<()>,
}

impl Default for CodexSession {
    fn default() -> Self {
        let (shutdown, stopped) = async_channel::bounded(1);
        Self {
            server: Default::default(),
            shutdown,
            stopped,
        }
    }
}

impl CodexSession {
    pub async fn close(&self) {
        self.shutdown.close();
        if let Some(mut server) = self.server.lock().await.take() {
            server.terminate();
            let _ = server.child.wait().await;
        }
    }

    pub(super) async fn complete(
        &self,
        model: &str,
        effort: &str,
        instructions: &str,
        details: &str,
    ) -> Result<super::Answer, &'static str> {
        let cancelled = async {
            let _ = self.stopped.recv().await;
            Err("The AI request was cancelled.")
        };
        futures_lite::future::race(cancelled, async {
            let mut slot = self
                .server
                .try_lock()
                .map_err(|_| "Codex App Server is busy.")?;
            tokio::time::timeout(Duration::from_secs(20), async {
                let mut server = match slot.take() {
                    Some(server) => server,
                    None => {
                        let executable = executable()
                            .ok_or("Codex CLI was not found. Install Codex CLI and try again.")?;
                        Server::start(&executable)
                            .await
                            .map_err(|_| PROTOCOL_ERROR)?
                    }
                };
                let text = server
                    .hint(model, effort, instructions, details)
                    .await
                    .map_err(|_| PROTOCOL_ERROR)?;
                *slot = Some(server);
                Ok(super::Answer {
                    text,
                    truncated: false,
                })
            })
            .await
            .map_err(|_| "Codex App Server timed out.")?
        })
        .await
    }
}

struct LoginStatus(Child);

impl Drop for LoginStatus {
    fn drop(&mut self) {
        terminate_group(&mut self.0);
    }
}

impl CodexSession {
    pub(super) async fn check_login(&self) -> Result<(), &'static str> {
        const ERROR: &str = "Unable to check Codex CLI.";
        let cancelled = async {
            let _ = self.stopped.recv().await;
            Err("The AI request was cancelled.")
        };
        futures_lite::future::race(cancelled, async {
            let executable =
                executable().ok_or("Codex CLI was not found. Install Codex CLI and try again.")?;
            let mut command = Command::new(executable);
            command
                .args(["login", "status"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .process_group(0);
            if let Some(home) = std::env::var_os("HOME") {
                command.current_dir(home);
            }
            let mut child = LoginStatus(command.spawn().map_err(|_| ERROR)?);
            let status = tokio::time::timeout(Duration::from_secs(10), child.0.wait())
                .await
                .map_err(|_| ERROR)?
                .map_err(|_| ERROR)?;
            if status.success() {
                Ok(())
            } else {
                Err("Sign in with Codex CLI and try again.")
            }
        })
        .await
    }
}

fn executable() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .into_iter()
        .map(|home| home.join(".local/bin/codex"))
        .chain(["/opt/homebrew/bin/codex", "/usr/local/bin/codex"].map(PathBuf::from))
        .chain(
            std::env::var_os("PATH")
                .iter()
                .flat_map(std::env::split_paths)
                .filter(|path| path.is_absolute())
                .map(|path| path.join("codex")),
        )
        .find(|path| path.is_file())
}

struct Server {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    directory: tempfile::TempDir,
    next_id: u64,
}

impl Server {
    async fn start(executable: &Path) -> Result<Self, String> {
        let mut server = Self::launch(executable, &[]).await?;
        let mcp = server.enabled_mcp().await?;
        if !mcp.is_empty() {
            server.terminate();
            let _ = server.child.wait().await;
            server = Self::launch(executable, &mcp).await?;
            if !server.enabled_mcp().await?.is_empty() {
                return Err(PROTOCOL_ERROR.into());
            }
        }
        Ok(server)
    }

    async fn launch(executable: &Path, disabled_mcp: &[String]) -> Result<Self, String> {
        let directory = tempfile::tempdir().map_err(|_| PROTOCOL_ERROR)?;
        let mut command = Command::new(executable);
        command
            .current_dir(directory.path())
            .env("RUST_LOG", "off")
            .args([
                "app-server",
                "--listen",
                "stdio://",
                "-c",
                "web_search=\"disabled\"",
                "-c",
                "project_doc_max_bytes=0",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .process_group(0);
        for feature in [
            "shell_tool",
            "shell_snapshot",
            "shell_snapshot_v2",
            "unified_exec",
            "view_image",
            "multi_agent",
            "multi_agent_v2",
            "hooks",
            "plugins",
            "browser_use",
            "browser_use_external",
            "browser_use_full_cdp_access",
            "in_app_browser",
            "image_generation",
            "apps",
            "goals",
            "memories",
            "skill_mcp_dependency_install",
        ] {
            command.args(["--disable", feature]);
        }
        command.args([
            "--enable",
            "mcp_lazy_stdio_startup",
            "--enable",
            "skip_host_skill_discovery",
        ]);
        for name in disabled_mcp {
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            {
                return Err(PROTOCOL_ERROR.into());
            }
            command
                .arg("-c")
                .arg(format!("mcp_servers.{name}.enabled=false"));
        }
        let mut child = command.spawn().map_err(|_| PROTOCOL_ERROR)?;
        let input = child.stdin.take().ok_or(PROTOCOL_ERROR)?;
        let output = BufReader::new(child.stdout.take().ok_or(PROTOCOL_ERROR)?);
        let mut server = Self {
            child,
            input,
            output,
            directory,
            next_id: 0,
        };
        server
            .request(
                "initialize",
                json!({"clientInfo":{"name":"rakit","version":env!("CARGO_PKG_VERSION")}}),
            )
            .await?;
        server.send(json!({"method":"initialized"})).await?;
        Ok(server)
    }

    async fn enabled_mcp(&mut self) -> Result<Vec<String>, String> {
        let result = self.request("config/read", json!({})).await?;
        let config = result["config"].as_object().ok_or(PROTOCOL_ERROR)?;
        Ok(config
            .get("mcp_servers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(_, entry)| entry["enabled"].as_bool() != Some(false))
            .map(|(name, _)| name.clone())
            .collect())
    }

    async fn hint(
        &mut self,
        model: &str,
        effort: &str,
        instructions: &str,
        details: &str,
    ) -> Result<String, String> {
        let thread = self
            .request(
                "thread/start",
                json!({
                    "ephemeral":true, "cwd":self.directory.path(), "approvalPolicy":"never",
                    "sandbox":"read-only", "model":(!model.is_empty()).then_some(model),
                    "modelProvider":"openai", "baseInstructions":instructions
                }),
            )
            .await?;
        let thread_id = thread["thread"]["id"].as_str().ok_or(PROTOCOL_ERROR)?;
        let turn = self
            .request(
                "turn/start",
                json!({
                    "threadId":thread_id, "effort":effort, "input":[{"type":"text","text":details}]
                }),
            )
            .await?;
        let turn_id = turn["turn"]["id"].as_str().ok_or(PROTOCOL_ERROR)?;
        let mut answer = String::new();
        loop {
            let event = self.receive().await?;
            let params = &event["params"];
            if params["threadId"].as_str() != Some(thread_id) {
                continue;
            }
            match event["method"].as_str() {
                Some("item/completed")
                    if params["turnId"].as_str() == Some(turn_id)
                        && params["item"]["type"] == "agentMessage" =>
                {
                    let text = params["item"]["text"].as_str().ok_or(PROTOCOL_ERROR)?;
                    if text.len() > super::RESPONSE_LIMIT {
                        return Err("The AI suggestion exceeds its size limit.".into());
                    }
                    answer = text.to_owned();
                }
                Some("turn/completed") if params["turn"]["id"].as_str() == Some(turn_id) => {
                    if params["turn"]["status"] != "completed" {
                        return Err(PROTOCOL_ERROR.into());
                    }
                    break;
                }
                _ => {}
            }
        }
        self.request("thread/unsubscribe", json!({"threadId":thread_id}))
            .await?;
        Ok(answer)
    }

    async fn send(&mut self, message: Value) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(&message).map_err(|_| PROTOCOL_ERROR)?;
        bytes.push(b'\n');
        self.input
            .write_all(&bytes)
            .await
            .map_err(|_| PROTOCOL_ERROR.into())
    }

    async fn receive(&mut self) -> Result<Value, String> {
        const FRAME_LIMIT: u64 = 1024 * 1024;
        let mut line = Vec::new();
        (&mut self.output)
            .take(FRAME_LIMIT + 1)
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| PROTOCOL_ERROR)?;
        if line.len() as u64 > FRAME_LIMIT || line.last() != Some(&b'\n') {
            return Err(PROTOCOL_ERROR.into());
        }
        let value: Value = serde_json::from_slice(&line).map_err(|_| PROTOCOL_ERROR)?;
        if value.get("method").is_some() && value.get("id").is_some() {
            return Err(PROTOCOL_ERROR.into());
        }
        Ok(value)
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"id":id,"method":method,"params":params}))
            .await?;
        loop {
            let response = self.receive().await?;
            if response["id"].as_u64() == Some(id) {
                return response
                    .get("result")
                    .cloned()
                    .ok_or_else(|| PROTOCOL_ERROR.into());
            }
        }
    }

    fn terminate(&mut self) {
        terminate_group(&mut self.child);
    }
}

fn terminate_group(child: &mut Child) {
    if let Some(pid) = child.id() {
        // The child owns this group, and its PID has not been reaped.
        unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.terminate();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuses_app_server_and_cancels_an_unfinished_turn() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = tempfile::tempdir().unwrap();
        let executable = fixture.path().join("codex");
        std::fs::write(&executable, r#"#!/bin/sh
while IFS= read -r line; do
    id=${line#*\"id\":}
    id=${id%%,*}
    case "$line" in
        *'"method":"initialize"'*) printf '{"id":%s,"result":{}}\n' "$id" ;;
        *'"method":"config/read"'*) printf '{"id":%s,"result":{"config":{"mcp_servers":{}}}}\n' "$id" ;;
        *'"method":"thread/start"'*'"model":"fixture-model"'*) printf '{"id":%s,"result":{"thread":{"id":"thread"}}}\n' "$id" ;;
        *'"effort":"medium"'*'"text":"cancel"'*)
            printf '{"id":%s,"result":{"turn":{"id":"turn"}}}\n' "$id" ;;
        *'"effort":"medium"'*'"text":"long"'*)
            printf '{"id":%s,"result":{"turn":{"id":"turn"}}}\n' "$id"
            printf '{"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"type":"agentMessage","text":"'
            printf '%5000s' '' | tr ' ' x
            printf '%s\n' '"}}}'
            printf '%s\n' '{"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}' ;;
        *'"method":"turn/start"'*'"effort":"medium"'*)
            printf '{"id":%s,"result":{"turn":{"id":"turn"}}}\n' "$id"
            printf '%s\n' '{"method":"item/completed","params":{"threadId":"thread","turnId":"other","item":{"type":"agentMessage","text":"stale"}}}'
            printf '%s\n' '{"method":"item/completed","params":{"threadId":"thread","turnId":"turn","item":{"type":"agentMessage","text":"git diff"}}}'
            printf '%s\n' '{"method":"turn/completed","params":{"threadId":"thread","turn":{"id":"turn","status":"completed"}}}' ;;
        *'"method":"thread/unsubscribe"'*) printf '{"id":%s,"result":{}}\n' "$id" ;;
    esac
done
"#).unwrap();
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let codex = CodexSession::default();
                let server = Server::start(&executable).await.unwrap();
                let pid = server.child.id();
                *codex.server.lock().await = Some(server);
                let ask =
                    |details| codex.complete("fixture-model", "medium", "One command", details);
                assert_eq!(ask("git status").await.unwrap().text, "git diff");
                assert_eq!(ask("long").await.unwrap().text, "x".repeat(5000));
                assert_eq!(codex.server.lock().await.as_ref().unwrap().child.id(), pid);
                let stop = async {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    codex.close().await;
                };
                let (result, _) = futures_lite::future::zip(ask("cancel"), stop).await;
                assert_eq!(result.err(), Some("The AI request was cancelled."));
                assert!(codex.server.lock().await.is_none());
            });
    }
}
