//! File and Git requests on the pane's existing OpenSSH connection.

use crate::{
    Terminal, explorer,
    git::{self, Change},
    process_wait::collect_child,
    remote_history,
};
use std::{
    fs,
    io::{Seek, Write},
    os::unix::fs::FileTypeExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone)]
pub struct RemoteTarget {
    terminal: Terminal,
    session: u64,
    revision: u64,
    /// The folder that file requests are confined to.
    cwd: String,
    /// The shell's folder; differs from `cwd` for a file opened before a `cd`.
    shell_cwd: String,
    /// The server account, so a draft is found again after reconnecting.
    host: Option<String>,
    socket: PathBuf,
}

impl PartialEq for RemoteTarget {
    fn eq(&self, other: &Self) -> bool {
        self.same_directory(other) && self.revision == other.revision
    }
}

impl RemoteTarget {
    pub(crate) fn new(terminal: Terminal) -> Option<Self> {
        let shell = terminal.shell_context();
        let cwd = shell
            .remote_cwd
            .filter(|_| shell.remote_session != 0 && !terminal.input.is_closed())?;
        // A saved connection owns its whole socket directory. A local shell reuses
        // its directory and names each manual connection after its generation.
        let socket_number = if terminal.is_ssh() {
            1
        } else {
            shell.ssh_generation
        };
        let socket = terminal
            .shared
            .remote_sockets
            .lock()
            .unwrap()
            .as_ref()?
            .join(format!("m-{socket_number}"));
        Some(Self {
            terminal,
            session: shell.remote_session,
            revision: shell.prompt_revision,
            shell_cwd: cwd.clone(),
            host: shell
                .remote_history_host
                .map(|(_, user, hostname)| format!("{user}@{hostname}")),
            cwd,
            socket,
        })
    }

    /// This connection state, confined to the folder `file` was opened from.
    pub fn rooted_at(mut self, file: &Self) -> Self {
        self.cwd.clone_from(&file.cwd);
        self
    }

    /// The shell's folder as the server resolves it inside a Git work tree.
    pub fn resolved_cwd(&self, stop: &AtomicBool) -> Result<String, String> {
        let text = self.git_read(
            None,
            &["rev-parse", "--show-toplevel", "--show-prefix"],
            stop,
        )?;
        let mut lines = text.split('\n');
        let root = lines.next().filter(|root| Path::new(root).is_absolute());
        let prefix = lines.next().unwrap_or_default().trim_end_matches('/');
        let root = root.ok_or("Working directory is unavailable.")?;
        Ok(if prefix.is_empty() {
            root.to_owned()
        } else {
            format!("{}/{prefix}", root.trim_end_matches('/'))
        })
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn same_directory(&self, other: &Self) -> bool {
        self.same_connection(other) && self.cwd == other.cwd
    }

    pub fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.terminal.shared, &other.terminal.shared) && self.session == other.session
    }

    pub fn draft_key(&self, path: &str) -> String {
        match &self.host {
            Some(host) => format!("{host}:{path}"),
            None => format!("{}:{}:{path}", self.terminal.shared.id, self.session),
        }
    }

    pub fn idle(&self) -> bool {
        self.is_current() && !self.terminal.shell_context().busy
    }

    pub fn is_current(&self) -> bool {
        let context = self.terminal.shell_context();
        !self.terminal.input.is_closed()
            && context.remote_session == self.session
            && context.prompt_revision == self.revision
            && context.remote_cwd.as_deref() == Some(&self.shell_cwd)
    }

    fn invoke(
        &self,
        interpreter: &str,
        script: &str,
        args: &[&str],
        input: &[u8],
        write: bool,
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        let timeout = if write || input.len() > 140000 { 60 } else { 6 };
        self.invoke_within(
            interpreter,
            script,
            args,
            input,
            write,
            stop,
            (256 * 1024, Duration::from_secs(timeout)),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn invoke_within(
        &self,
        interpreter: &str,
        script: &str,
        args: &[&str],
        input: &[u8],
        write: bool,
        stop: &AtomicBool,
        (limit, timeout): (usize, Duration),
    ) -> Result<Vec<u8>, String> {
        let invalid = || "The SSH session or prompt changed.".to_owned();
        if stop.load(Ordering::Acquire) || !self.is_current() {
            return Err(invalid());
        }
        if write && self.terminal.shell_context().busy {
            return Err("Wait for the SSH shell to return to its prompt.".into());
        }
        if !fs::symlink_metadata(&self.socket).is_ok_and(|meta| meta.file_type().is_socket()) {
            return Err("The SSH tools channel is unavailable.".into());
        }
        let stdin = if input.is_empty() {
            Stdio::null()
        } else {
            // An anonymous file keeps the bounded request out of process arguments.
            let mut file =
                tempfile::tempfile().map_err(|_| "Unable to prepare the SSH request.")?;
            file.write_all(input)
                .and_then(|_| file.rewind())
                .map_err(|_| "Unable to prepare the SSH request.")?;
            Stdio::from(file)
        };
        let remote = std::iter::once(format!("{interpreter} -c"))
            .chain([quote(script), "rakit".to_owned()])
            .chain(args.iter().map(|arg| quote(arg)))
            .collect::<Vec<_>>()
            .join(" ");
        if stop.load(Ordering::Acquire)
            || !self.is_current()
            || write && self.terminal.shell_context().busy
        {
            return Err(invalid());
        }
        let child = self
            .server_command(remote)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "Unable to open the SSH tools channel.")?;
        let output = collect_child(child, stop, timeout, [limit, 16 * 1024]).map_err(|err| {
            if write {
                "SSH action was interrupted. Check its result before trying again.".to_owned()
            } else {
                String::from(err)
            }
        })?;
        if !output.status.success() {
            return Err(if write {
                "SSH action failed. Refresh before trying again."
            } else {
                "The SSH server could not complete this read."
            }
            .into());
        }
        if !write && !self.is_current() {
            return Err(invalid());
        }
        Ok(output.stdout)
    }

    #[cfg(not(test))]
    fn server_command(&self, remote: String) -> Command {
        let mut command = mux_command(&self.socket, false);
        command.arg(remote);
        command
    }

    /// Tests may stand a local shell in for the server, with its own home folder.
    #[cfg(test)]
    fn server_command(&self, remote: String) -> Command {
        match tests::SERVER_HOME.with_borrow(Clone::clone) {
            Some(home) => {
                let mut command = Command::new("/bin/sh");
                command
                    .args(["-c", &remote])
                    .env_clear()
                    .env("HOME", home)
                    .env("PATH", "/usr/bin:/bin")
                    .env("GIT_CONFIG_NOSYSTEM", "1");
                command
            }
            None => {
                let mut command = mux_command(&self.socket, false);
                command.arg(remote);
                command
            }
        }
    }

    fn read(&self, operation: &str, args: &[&str], stop: &AtomicBool) -> Result<Vec<u8>, String> {
        let mut params = vec![operation, &self.cwd];
        params.extend_from_slice(args);
        self.invoke(
            "sh",
            include_str!("ssh-read-only.sh"),
            &params,
            &[],
            false,
            stop,
        )
    }

    pub(crate) fn git_read(
        &self,
        cwd: Option<&str>,
        args: &[&str],
        stop: &AtomicBool,
    ) -> Result<String, String> {
        let cwd = cwd.unwrap_or(&self.cwd);
        if !Path::new(cwd).is_absolute() || cwd.len() > 8192 || cwd.chars().any(char::is_control) {
            return Err("Invalid remote Git working directory.".into());
        }
        let mut params = vec![cwd];
        params.extend_from_slice(args);
        String::from_utf8(self.invoke(
            "sh",
            r#"cd -- "$1" || exit 1
shift
LC_ALL=C git --no-pager --no-optional-locks --literal-pathspecs -c core.fsmonitor=false "$@""#,
            &params,
            &[],
            false,
            stop,
        )?)
        .map_err(|_| "The SSH Git response is not UTF-8.".into())
    }

    fn git_write(
        &self,
        script: &str,
        args: &[&str],
        input: &[u8],
        stop: &AtomicBool,
    ) -> Result<String, String> {
        let mut params = vec![&*self.cwd];
        params.extend_from_slice(args);
        String::from_utf8(self.invoke("bash", script, &params, input, true, stop)?)
            .map_err(|_| "The SSH Git response is not UTF-8.".into())
    }

    pub fn change_index(
        &self,
        action: &str,
        files: &[git::DiscardFile],
        message: &str,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        let request = git::changes::payload(action, files, message)?;
        let _write = self
            .terminal
            .shared
            .remote_git_write
            .try_lock()
            .map_err(|_| "Another SSH Git action is running.")?;
        let text = self.git_write(
            concat!(
                include_str!("git/changes.sh"),
                "
",
                r#"
cd -- "$1" || exit 1
export LC_ALL=C
umask 077
work=$(mktemp -d "${TMPDIR:-/tmp}/rakit-git.XXXXXXXX") || exit 1
trap 'rm -rf -- "$work"' EXIT
git_path=$(type -P git) || exit 1
_rakit_git_changes "$git_path" "$work"
"#
            ),
            &[],
            &request,
            stop,
        )?;
        git::changes::result(&text, action)
    }

    pub fn branch_action(
        &self,
        request: serde_json::Value,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        let request: git::branch_actions::Request =
            serde_json::from_value(request).map_err(|_| "Invalid Git branch action.")?;
        let action = request.fragment()?;
        let _write = self
            .terminal
            .shared
            .remote_git_write
            .try_lock()
            .map_err(|_| "Another SSH Git action is running.")?;
        let result = self.git_write(
            concat!(
                include_str!("git/branch_actions.sh"),
                "
",
                r#"
cd -- "$1" || exit 1
export LC_ALL=C
git_path=$(type -P git) || exit 1
_rakit_git_branch_action "$2"
"#
            ),
            &[&action],
            &[],
            stop,
        );
        if result.is_err()
            && request.action == "merge"
            && self
                .git_changes(stop)
                .is_ok_and(|changes| changes.iter().any(|file| file.group == "conflicts"))
        {
            return Err(git::branch_actions::MERGE_CONFLICT.into());
        }
        git::branch_actions::remote_result(&result?)
    }

    pub fn commit_action(
        &self,
        action: &str,
        hash: &str,
        name: &str,
        mode: &str,
        message: &str,
        stop: &AtomicBool,
    ) -> Result<String, String> {
        let _write = self
            .terminal
            .shared
            .remote_git_write
            .try_lock()
            .map_err(|_| "Another SSH Git action is running.")?;
        git::commit_action_with(action, hash, name, mode, message, |payload, message| {
            self.git_write(
                concat!(
                    include_str!("git/commit_actions.sh"),
                    "
",
                    r#"
cd -- "$1" || exit 1
export LC_ALL=C GIT_TERMINAL_PROMPT=0 RAKIT_COMMIT_MESSAGE_HEX="$3"
umask 077
work=$(mktemp -d "${TMPDIR:-/tmp}/rakit-git.XXXXXXXX") || exit 1
trap 'rm -rf -- "$work"' EXIT
git_path=$(type -P git) || exit 1
_rakit_commit_action "$2" "$git_path" "$work"
"#
                ),
                &[payload, &git::commit_actions::hex_message(message)],
                &[],
                stop,
            )
        })
    }

    pub fn list(&self, path: &str, stop: &AtomicBool) -> Result<explorer::Directory, String> {
        explorer::validate(&self.cwd, path)?;
        parse_directory(path, &self.read("list", &[path], stop)?)
    }

    /// Names in any absolute folder of the server, following links.
    pub fn completion_files(
        &self,
        path: &str,
        stop: &AtomicBool,
    ) -> Result<explorer::Directory, String> {
        if !Path::new(path).is_absolute() || path.len() > 8192 || path.chars().any(char::is_control)
        {
            return Err("Invalid SSH completion path.".into());
        }
        parse_directory(path, &self.read("names", &[path], stop)?)
    }

    /// The first of `paths` that is a Makefile under the current folder.
    pub(crate) fn completion_makefile(
        &self,
        paths: &[String],
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        let paths: Vec<_> = paths.iter().map(String::as_str).collect();
        self.read("makefile", &paths, stop)
    }

    /// The server user's `~/.ssh/config`, empty when there is none.
    pub(crate) fn completion_ssh_config(&self, stop: &AtomicBool) -> Result<String, String> {
        self.text("ssh-config", &[], stop)
    }

    /// Git's `alias.*` settings as NUL-separated records.
    pub(crate) fn completion_aliases(&self, stop: &AtomicBool) -> Result<String, String> {
        self.text("aliases", &[], stop)
    }

    pub(crate) fn completion_refs(
        &self,
        revisions: bool,
        stop: &AtomicBool,
    ) -> Result<String, String> {
        self.text("refs", &[if revisions { "all" } else { "branches" }], stop)
    }

    pub fn preview(&self, path: &str, stop: &AtomicBool) -> Result<explorer::Preview, String> {
        explorer::validate(&self.cwd, path)?;
        explorer::decode_preview(self.read("preview", &[path], stop)?)
    }

    /// Commands from the server's history file, oldest first. Nothing is written.
    pub fn history(&self, stop: &AtomicBool) -> Result<Vec<String>, String> {
        let Some((zsh, file)) = self.terminal.shell_context().remote_history else {
            return Ok(Vec::new());
        };
        let bytes = self.read("history", &[&file], stop)?;
        let trimmed = bytes.len() >= remote_history::TAIL_BYTES;
        let format = if zsh {
            remote_history::Format::Zsh
        } else {
            remote_history::Format::Bash
        };
        Ok(remote_history::parse_tail(bytes, format, trimmed))
    }

    /// The bytes of a picture under the current folder.
    pub fn image(&self, path: &str, stop: &AtomicBool) -> Result<Vec<u8>, String> {
        const LIMIT: usize = 8 * 1024 * 1024;
        explorer::validate(&self.cwd, path)?;
        let params = ["image", &self.cwd, path];
        let bytes = self.invoke_within(
            "sh",
            include_str!("ssh-read-only.sh"),
            &params,
            &[],
            false,
            stop,
            (LIMIT + 1, Duration::from_secs(60)),
        )?;
        if bytes.len() > LIMIT {
            return Err("Pictures over SSH are limited to 8 MB.".into());
        }
        Ok(bytes)
    }

    pub fn search_files(
        &self,
        query: &str,
        hidden: bool,
        stop: &AtomicBool,
    ) -> Result<explorer::Directory, String> {
        explorer::search_query(query)?;
        self.require_idle()?;
        let data = self.invoke(
            "bash",
            concat!(
                include_str!("ssh-explorer-search.sh"),
                "
",
                r#"cd -- "$1" || exit 1
export LC_ALL=C
_rakit_explorer_search "$2" "$3""#
            ),
            &[&self.cwd, query, if hidden { "" } else { "visible" }],
            &[],
            false,
            stop,
        )?;
        let text = std::str::from_utf8(&data).map_err(|_| "Invalid SSH search results.")?;
        let mut entries = Vec::new();
        let mut status = None;
        for record in text.split_terminator('\x1e') {
            let (kind, value) = record
                .split_once('\x1f')
                .ok_or("Invalid SSH search result.")?;
            match kind {
                "f" if status.is_none() && entries.len() < 500 && git::valid_path(value) => {
                    entries.push(explorer::Entry {
                        name: value.to_owned(),
                        path: format!("{}/{value}", self.cwd.trim_end_matches('/')),
                        is_dir: false,
                        symlink: false,
                    });
                }
                "status" if status.is_none() && matches!(value, "0" | "1") => {
                    status = Some(value == "1");
                }
                _ => return Err("Invalid SSH search results.".into()),
            }
        }
        entries.sort_by_cached_key(|entry| (entry.name.len(), entry.name.to_ascii_lowercase()));
        Ok(explorer::Directory {
            entries,
            limited: status.ok_or("Incomplete SSH search results.")?,
        })
    }

    pub fn content_search(
        &self,
        query: &str,
        case: bool,
        regex: bool,
        hidden: bool,
        stop: &AtomicBool,
    ) -> Result<explorer::Matches, String> {
        explorer::search_query(query)?;
        if regex {
            regex::RegexBuilder::new(query)
                .size_limit(256 * 1024)
                .build()
                .map_err(|_| "Invalid or unsupported search expression.")?;
        }
        self.require_idle()?;
        let mut args = vec![
            &*self.cwd,
            query,
            if case {
                "--case-sensitive"
            } else {
                "--ignore-case"
            },
        ];
        if !regex {
            args.push("--fixed-strings");
        }
        if hidden {
            args.push("--hidden");
        }
        let data = self.invoke(
            "sh", r#"
cd -- "$1" || exit 1
query=$2
shift 2
command -v rg >/dev/null || { printf 'missing-rg'; exit 0; }
rg --json --line-buffered --no-config --no-ignore --threads 4 --max-depth 33 --max-filesize 32M --regex-size-limit 262144 --crlf --glob '!.git' --glob '!.git/**' "$@" -e "$query" -- . | head -c 250000
"#,
            &args, &[], false, stop,
        )?;
        if data == b"missing-rg" {
            return Err("Install ripgrep on the SSH host to search file contents.".into());
        }
        let mut matches = Vec::new();
        let mut limited = true;
        for line in data.split_inclusive(|byte| *byte == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            let event: serde_json::Value =
                serde_json::from_slice(line).map_err(|_| "Invalid SSH search results.")?;
            match event["type"].as_str() {
                Some("summary") => limited = false,
                Some("match") => {
                    let detail = &event["data"];
                    let Some(path) = detail["path"]["text"]
                        .as_str()
                        .and_then(|p| p.strip_prefix("./"))
                        .filter(|p| git::valid_path(p))
                    else {
                        continue;
                    };
                    let Some(line) = detail["line_number"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .filter(|n| *n != 0)
                    else {
                        continue;
                    };
                    let Some(text) = detail["lines"]["text"].as_str() else {
                        continue;
                    };
                    let hit = detail["submatches"][0]["start"]
                        .as_u64()
                        .and_then(|at| usize::try_from(at).ok())
                        .unwrap_or(0);
                    let start = text
                        .get(..hit)
                        .and_then(|prefix| prefix.char_indices().rev().nth(40))
                        .map_or(0, |(at, _)| at);
                    matches.push(explorer::ContentMatch {
                        path: format!("{}/{path}", self.cwd.trim_end_matches('/')),
                        line,
                        text: text[start..]
                            .trim_end_matches(['\r', '\n'])
                            .chars()
                            .take(160)
                            .collect(),
                    });
                    if matches.len() >= 500 {
                        break;
                    }
                }
                _ => {}
            }
        }
        Ok(explorer::Matches { matches, limited })
    }

    fn require_idle(&self) -> Result<(), String> {
        self.idle()
            .then_some(())
            .ok_or_else(|| "Wait for the SSH shell to return to its prompt.".into())
    }

    fn explorer_action(
        &self,
        action: &str,
        path: &str,
        expected: &str,
        value: &str,
        write: bool,
        stop: &AtomicBool,
    ) -> Result<String, String> {
        explorer::validate(&self.cwd, path)?;
        self.require_idle()?;
        let relative = Path::new(path)
            .strip_prefix(&self.cwd)
            .ok()
            .and_then(Path::to_str)
            .ok_or("Invalid Explorer path.")?;
        let request = [action, relative, expected, value, ""].join("\0");
        let command = r#"cd -- "$1" || exit 1
command -v python3 >/dev/null || { printf unsupported; exit 0; }
exec python3 -I -c "$2"
"#;
        let data = self.invoke(
            "sh",
            command,
            &[&self.cwd, include_str!("ssh-explorer-action.py")],
            request.as_bytes(),
            write,
            stop,
        )?;
        let result = std::str::from_utf8(&data).map_err(|_| "Invalid SSH file response.")?;
        let error = match result {
            "conflict" => "File changed on disk. Reopen the preview before saving.",
            "stale" => "File or folder changed. Refresh Explorer and try again.",
            "exists" => "An entry with this name already exists.",
            "not-empty" => "Only empty remote folders can be deleted.",
            "unsupported" => {
                "This SSH file action requires Python 3 and filesystem support on the server."
            }
            "preserved" => {
                "The source was preserved in a .rakit-action directory. Inspect the folder before trying again."
            }
            "readonly" => "This remote file is read-only.",
            "invalid" | "failed" => "The SSH file action failed.",
            _ => return Ok(result.into()),
        };
        Err(error.into())
    }

    pub fn size(&self, path: &str, stop: &AtomicBool) -> Result<(u64, bool), String> {
        let text = self.explorer_action("size", path, "", "", false, stop)?;
        let (size, limited) = text
            .strip_prefix('+')
            .map_or((text.as_str(), false), |size| (size, true));
        Ok((size.parse().map_err(|_| "Invalid SSH file size.")?, limited))
    }

    /// The entry's identity, and whether it is a folder.
    pub fn prepare_file_action(
        &self,
        path: &str,
        stop: &AtomicBool,
    ) -> Result<(String, bool), String> {
        let result = self.explorer_action("prepare", path, "", "", false, stop)?;
        let stamp = result
            .strip_prefix(['d', 'f'])
            .filter(|stamp| {
                stamp.len() <= 256
                    && stamp.split(':').count() == 3
                    && stamp
                        .bytes()
                        .all(|c| c.is_ascii_digit() || c == b':' || c == b'-')
            })
            .ok_or("Invalid SSH file identity.")?;
        Ok((stamp.into(), result.starts_with('d')))
    }

    pub fn mutate_file(
        &self,
        action: &str,
        path: &str,
        stamp: &str,
        name: &str,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        if !matches!(action, "create" | "mkdir" | "rename" | "delete")
            || name.len() > 255
            || name.chars().any(char::is_control)
            || name.contains('/')
            || stamp.len() > 256
        {
            return Err("Invalid SSH file action.".into());
        }
        self.finish_file_action(action, path, stamp, name, stop)
    }

    pub fn save_file(
        &self,
        path: &str,
        expected: &str,
        text: &str,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        if [expected, text]
            .iter()
            .any(|value| value.len() > 65536 || value.contains('\0'))
        {
            return Err("Only complete UTF-8 text files up to 64 KiB can be saved.".into());
        }
        self.finish_file_action("save", path, expected, text, stop)
    }

    fn finish_file_action(
        &self,
        action: &str,
        path: &str,
        expected: &str,
        value: &str,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        if self.explorer_action(action, path, expected, value, true, stop)? != "ok" {
            return Err("Invalid SSH file action response.".into());
        }
        Ok(())
    }

    pub fn prepare_attachment_images(
        &self,
        images: Vec<(u8, Vec<u8>)>,
    ) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
        const LIMIT: usize = 16 * 1024 * 1024;
        if !self.is_current() {
            return Err("The SSH session or prompt changed.".into());
        }
        if !(1..=16).contains(&images.len())
            || images
                .iter()
                .any(|(format, bytes)| *format > 6 || bytes.is_empty() || bytes.len() > LIMIT)
        {
            return Err("Select up to 16 supported images.".into());
        }
        let images = images
            .into_iter()
            .map(|(_, bytes)| crate::attachment_image::image_bytes(bytes))
            .collect::<Result<Vec<_>, _>>()?;
        let total: usize = images.iter().map(|(_, bytes)| bytes.len()).sum();
        if total > LIMIT {
            return Err("SSH image attachments are limited to 16 MiB per batch.".into());
        }
        Ok(images)
    }

    /// Open the subsystem only on this pane's existing connection. Cleanup may
    /// still use it after a prompt change, while that connection is alive.
    pub fn sftp_command(&self) -> Result<Command, String> {
        if self.terminal.input.is_closed()
            || self.terminal.shell_context().remote_session != self.session
            || !fs::symlink_metadata(&self.socket).is_ok_and(|meta| meta.file_type().is_socket())
        {
            return Err("The SSH tools channel is unavailable.".into());
        }
        let mut command = mux_command(&self.socket, true);
        command.arg("sftp");
        Ok(command)
    }

    pub fn send_attachment(&self, frames: &[u8]) -> bool {
        let context = self.terminal.shared.shell_context.lock().unwrap();
        if context.remote_session != self.session
            || context.prompt_revision != self.revision
            || context.remote_cwd.as_deref() != Some(&self.shell_cwd)
            || !context.busy
            || frames.is_empty()
            || frames.len() > 64 * 1024
            || self.terminal.input.try_send(frames.to_vec()).is_err()
        {
            return false;
        }
        drop(context);
        let _ = self.terminal.shared.poller.notify();
        true
    }

    pub fn git_changes(&self, stop: &AtomicBool) -> Result<Vec<Change>, String> {
        let text = self.text("changes", &[], stop)?;
        Ok(git::status::parse(&text)?.changes)
    }

    pub fn git_summary(&self, stop: &AtomicBool) -> Result<git::Summary, String> {
        let mut summary = git::summary::remote(&self.text("summary", &[], stop)?)?;
        summary.lines = self
            .git_read(
                None,
                &[
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-relative",
                    "--no-renames",
                    "--ignore-submodules=all",
                    "--numstat",
                    "-z",
                    "HEAD",
                    "--",
                ],
                stop,
            )
            .and_then(|text| git::summary::line_counts(&text))
            .ok();
        if !self.is_current() {
            return Err("The SSH session or prompt changed.".into());
        }
        Ok(summary)
    }

    pub fn git_branch(&self, stop: &AtomicBool) -> Result<String, String> {
        let text = self.text("branch", &[], stop)?;
        let branch = text.trim_end_matches('\n');
        if branch.is_empty() || branch.len() > 256 || branch.chars().any(char::is_control) {
            return Err("Unsupported Git reference.".into());
        }
        Ok(branch.to_owned())
    }

    pub fn git_diff(&self, path: &str, group: &str, stop: &AtomicBool) -> Result<String, String> {
        if !git::valid_path(path) || !matches!(group, "staged" | "modified") {
            return Err("Diff preview is unavailable for this file.".into());
        }
        let changes = self.git_changes(stop)?;
        let change = changes
            .iter()
            .find(|change| change.path == path && change.group == group)
            .ok_or("Git changes have changed. Refresh the list.")?;
        self.text(
            "diff",
            &[group, path, change.original.as_deref().unwrap_or("")],
            stop,
        )
    }

    /// [`git::file::contents`] on the server.
    pub fn git_contents(
        &self,
        path: &str,
        group: &str,
        stop: &AtomicBool,
    ) -> Result<String, String> {
        if !git::valid_path(path) || !matches!(group, "staged" | "modified") {
            return Err("File preview is unavailable for this file.".into());
        }
        // The script reads the working file under the name it uses for new files.
        let source = if group == "staged" {
            "staged"
        } else {
            "untracked"
        };
        let text = self.text("git-file", &[source, path], stop)?;
        if text.len() > 256 * 1024 {
            return Err("File preview is limited to 256 KiB.".into());
        }
        Ok(text)
    }

    /// [`git::staging::hunk`] on the server.
    pub fn stage_hunk(
        &self,
        path: &str,
        group: &str,
        hunk: &str,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        let patch = git::staging::hunk_patch(&self.git_diff(path, group, stop)?, hunk)?;
        let _write = self
            .terminal
            .shared
            .remote_git_write
            .try_lock()
            .map_err(|_| "Another SSH Git action is running.")?;
        self.git_write(
            r#"cd -- "$1" || exit 1
export LC_ALL=C
root=$(git rev-parse --show-toplevel) && cd -- "$root" || exit 1
if [ "$2" = staged ]; then set -- --reverse; else set --; fi
git --no-pager -c core.fsmonitor=false apply --cached --whitespace=nowarn "$@" -"#,
            &[group],
            patch.as_bytes(),
            stop,
        )?;
        Ok(())
    }

    pub fn git_file(&self, path: &str, group: &str, stop: &AtomicBool) -> Result<String, String> {
        if !git::valid_path(path) || !matches!(group, "untracked" | "staged") {
            return Err("File preview is unavailable for this file.".into());
        }
        if !self.git_changes(stop)?.iter().any(|change| {
            change.path == path
                && change.group == group
                && (group == "untracked" || change.status == "Added")
        }) {
            return Err("Git changes have changed. Refresh the list.".into());
        }
        git::file::validate_preview(self.text("git-file", &[group, path], stop)?)
    }

    fn text(&self, operation: &str, args: &[&str], stop: &AtomicBool) -> Result<String, String> {
        String::from_utf8(self.read(operation, args, stop)?)
            .map_err(|_| "The SSH response is not UTF-8.".into())
    }
}

fn mux_command(socket: &Path, subsystem: bool) -> Command {
    // A disappearing socket must fail instead of dialing another connection.
    let mut command = Command::new("/usr/bin/ssh");
    if subsystem {
        command.arg("-s");
    }
    command
        .args(["-F", "/dev/null", "-T", "-S"])
        .arg(socket)
        .args([
            "-oControlMaster=no",
            "-oBatchMode=yes",
            "-oProxyCommand=/usr/bin/false",
            "--",
            "rakit-mux.invalid",
        ]);
    command
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn parse_directory(path: &str, bytes: &[u8]) -> Result<explorer::Directory, String> {
    let mut entries = Vec::new();
    let mut limited = false;
    for record in bytes.split_inclusive(|byte| *byte == 0) {
        let Some(record) = record.strip_suffix(&[0]) else {
            return Err("Incomplete SSH directory listing.".into());
        };
        if record == b"!" || entries.len() == 500 {
            limited = true;
            break;
        }
        let Some((&kind, name)) = record.split_first() else {
            return Err("Invalid SSH directory listing.".into());
        };
        let Ok(name) = std::str::from_utf8(name) else {
            limited = true;
            continue;
        };
        if name.is_empty()
            || name.len() > 1024
            || name.contains('/')
            || matches!(name, "." | "..")
            || name.chars().any(char::is_control)
            || !matches!(kind, b'd' | b'l' | b'f')
        {
            limited = true;
            continue;
        }
        entries.push(explorer::Entry {
            name: name.to_owned(),
            path: format!("{}/{name}", path.trim_end_matches('/')),
            is_dir: kind == b'd',
            symlink: kind == b'l',
        });
    }
    Ok(explorer::sorted(explorer::Directory { entries, limited }))
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        pub(super) static SERVER_HOME: std::cell::RefCell<Option<PathBuf>> = Default::default();
    }

    #[path = "git.rs"]
    mod git_helpers;

    #[test]
    fn saved_connections_use_their_own_socket_regardless_of_session_id() {
        let (mut terminal, _, _worker) =
            Terminal::disconnected_ssh(crate::Size { cols: 80, rows: 24 }).unwrap();
        let (input, _commands) = async_channel::bounded(1);
        terminal.input = input;
        let temp = tempfile::tempdir_in("/tmp").unwrap();
        let sockets = temp.path().to_owned();
        *terminal.shared.remote_sockets.lock().unwrap() = Some(sockets.clone());
        {
            let mut shell = terminal.shared.shell_context.lock().unwrap();
            shell.remote_cwd = Some("/workspace".into());
            shell.remote_session = 42;
            shell.ssh_generation = 3;
        }
        let saved = terminal.remote_target().unwrap();
        assert_eq!(saved.session, 42);
        assert_eq!(saved.socket, sockets.join("m-1"));
        let _socket = std::os::unix::net::UnixListener::bind(&saved.socket).unwrap();
        let mux = saved.sftp_command().unwrap();
        assert_eq!(mux.get_args().last().unwrap(), "sftp");

        terminal.ssh = false;
        let manual = terminal.remote_target().unwrap();
        assert_eq!(manual.socket, sockets.join("m-3"));
        assert!(manual.sftp_command().is_err());
        let _socket = std::os::unix::net::UnixListener::bind(&manual.socket).unwrap();
        terminal
            .shared
            .shell_context
            .lock()
            .unwrap()
            .prompt_revision += 1;
        assert!(!manual.is_current());
        assert!(manual.sftp_command().is_ok());
        terminal.stop();
        assert!(terminal.remote_target().is_none());
        assert!(manual.sftp_command().is_err());
    }

    #[test]
    fn mux_has_no_network_fallback_and_directory_entries_stay_inside_root() {
        for subsystem in [false, true] {
            let command = mux_command(Path::new("/tmp/rakit/control"), subsystem);
            assert!(
                command
                    .get_args()
                    .any(|arg| arg == "-oProxyCommand=/usr/bin/false")
            );
            assert_eq!(command.get_args().any(|arg| arg == "-s"), subsystem);
        }
        let directory =
            parse_directory("/remote", b"dsrc\0fREADME\0lref\0f../outside\0!\0").unwrap();
        assert!(directory.limited);
        assert_eq!(directory.entries.len(), 3);
        assert_eq!(directory.entries[0].path, "/remote/src");
        assert!(directory.entries.iter().any(|entry| entry.symlink));
        assert!(parse_directory("/remote", b"dunfinished").is_err());
    }

    #[test]
    fn remote_completion_lists_server_hosts_and_cdpath_folders() {
        let (mut terminal, _, _worker) =
            Terminal::disconnected_ssh(crate::Size { cols: 80, rows: 24 }).unwrap();
        let (input, _commands) = async_channel::bounded(1);
        terminal.input = input;
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let home_path = home.path().canonicalize().unwrap();
        std::fs::create_dir_all(home_path.join(".ssh")).unwrap();
        std::fs::create_dir_all(home_path.join("work/project")).unwrap();
        std::fs::write(home_path.join(".ssh/config"), "Host jump *.internal\n").unwrap();
        *terminal.shared.remote_sockets.lock().unwrap() = Some(home_path.clone());
        {
            let mut shell = terminal.shared.shell_context.lock().unwrap();
            shell.remote_cwd = Some(home_path.display().to_string());
            shell.remote_session = 7;
        }
        let target = terminal.remote_target().unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(&target.socket).unwrap();
        SERVER_HOME.with_borrow_mut(|server| *server = Some(home_path.clone()));
        let catalog = crate::completion::ShellCatalog {
            cwd: home_path.display().to_string(),
            home: home_path.display().to_string(),
            cdpath: "~/work".into(),
            ..Default::default()
        };
        let values = |draft: &str| -> Vec<String> {
            let stop = AtomicBool::new(false);
            crate::completion::complete_remote_on(draft, draft.len(), &catalog, &target, &stop)
                .unwrap()
                .items
                .into_iter()
                .map(|item| item.value)
                .collect()
        };
        assert_eq!(values("ssh "), ["jump"]);
        assert_eq!(values("cd pro"), ["project/"]);
        SERVER_HOME.with_borrow_mut(|server| *server = None);
    }

    #[test]
    fn helper_reads_literal_paths_and_rejects_escape() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let literal = root.join("file '$(false)'.txt");
        let outside = fixture.path().join("outside");
        std::fs::write(&literal, "fixture").unwrap();
        std::fs::write(&outside, "outside").unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        let run = |operation, path: &Path| {
            Command::new("/bin/sh")
                .args(["-c", include_str!("ssh-read-only.sh"), "rakit", operation])
                .arg(&root)
                .arg(path)
                .output()
                .unwrap()
        };
        let listing = run("list", &root);
        assert!(listing.status.success());
        let entries = parse_directory(root.to_str().unwrap(), &listing.stdout)
            .unwrap()
            .entries;
        assert_eq!(entries.len(), 2);
        assert_eq!(run("preview", &literal).stdout, b"fixture");
        assert!(!run("preview", &outside).status.success());
        assert!(!run("preview", &root.join("link")).status.success());
    }
}
