//! Terminal-only OpenAI-compatible requests and privacy filters.

pub fn command_context(command: &str) -> Option<String> {
    if command.len() >= 65536 || command.chars().any(|ch| ch.is_control() && ch != '\t') {
        return None;
    }
    let mut words = command.split_ascii_whitespace();
    let tool = words.next()?;
    // shortcut: send vocabulary only, extend this list when more command families need context.
    let subcommands = match tool {
        "git" => {
            "add branch checkout clone commit diff fetch init log merge pull push rebase reset restore show stash status switch tag"
        }
        "npm" | "pnpm" | "yarn" | "bun" => "add build dev install list run start test update",
        "cargo" | "go" | "flutter" | "swift" => {
            "analyze bench build check clean fmt get mod run test vet"
        }
        "docker" | "kubectl" | "brew" => {
            "build compose describe get images info install list logs ps pull search services status update version"
        }
        "make" => "build check clean dev install run test",
        "cat" | "cd" | "cmake" | "df" | "du" | "find" | "grep" | "ls" | "node" | "ps" | "pwd"
        | "python" | "python3" | "rg" | "rustc" | "tar" | "which" => "",
        _ => return None,
    };
    let subcommand = words.next().filter(|word| {
        subcommands
            .split_ascii_whitespace()
            .any(|known| known == *word)
    });
    if tool == "git"
        && subcommand == Some("diff")
        && words
            .take_while(|word| *word != "--")
            .any(|word| matches!(word, "--staged" | "--cached"))
    {
        return Some("git diff --cached".into());
    }
    Some(subcommand.map_or_else(|| tool.to_owned(), |word| format!("{tool} {word}")))
}

/// Convert terminal output to a fixed vocabulary without carrying any raw bytes.
pub fn output_facts(block: &crate::Block, context: &str, exit: u8) -> Vec<&'static str> {
    const GIT: [(&str, &str); 5] = [
        ("Changes to be committed:", "Staged changes exist."),
        ("Changes not staged for commit:", "Unstaged changes exist."),
        ("Untracked files:", "Untracked files exist."),
        ("Unmerged paths:", "Unmerged paths exist."),
        (
            "nothing to commit, working tree clean",
            "The working tree is clean.",
        ),
    ];
    const ERRORS: [(&[&str], &str); 5] = [
        (&["eaddrinuse"], "A port is already in use."),
        (
            &["no space left on device", "enospc"],
            "Disk space is exhausted.",
        ),
        (&["permission denied", "eacces"], "A permission was denied."),
        (
            &["module not found", "module_not_found", "no module named"],
            "A module was missing.",
        ),
        (&["command not found"], "A command was not found."),
    ];
    let mut facts = Vec::new();
    for line in block.lines.iter().rev().take(128) {
        let text = line.text.trim_end();
        if context == "git status" {
            for (needle, fact) in GIT {
                if text == needle && !facts.contains(&fact) {
                    facts.push(fact);
                }
            }
        }
        if exit != 0 {
            let text = text.to_ascii_lowercase();
            for (needles, fact) in ERRORS {
                if !facts.contains(&fact) && needles.iter().any(|needle| text.contains(needle)) {
                    facts.push(fact);
                }
            }
        }
    }
    facts
}

pub fn suggestion<'a>(text: &'a str, previous: &str) -> Option<&'a str> {
    let text = text.trim();
    let text = if let Some(fence) = text
        .strip_prefix("```")
        .and_then(|text| text.strip_suffix("```"))
    {
        let (language, command) = fence.split_once('\n')?;
        if !matches!(
            language.trim(),
            "" | "sh" | "bash" | "zsh" | "shell" | "console"
        ) {
            return None;
        }
        command.trim()
    } else {
        text.strip_prefix('`')
            .and_then(|text| text.strip_suffix('`'))
            .unwrap_or(text)
            .trim()
    };
    let text = text.strip_prefix("$ ").unwrap_or(text);
    let mut words = text.split_ascii_whitespace();
    match words.next()? {
        "pwd" | "whoami" => return None,
        "ls" if words.all(|word| word.starts_with('-') || matches!(word, "." | "./")) => {
            return None;
        }
        word if word.eq_ignore_ascii_case("none") => return None,
        _ => {}
    }
    (!text.is_empty()
        && text.len() <= 256
        && text != previous.trim()
        && text.as_bytes()[0].is_ascii_alphanumeric()
        && text
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || b" -_./:=,@%+".contains(&ch)))
    .then_some(text)
}

pub fn valid_question(question: &str) -> bool {
    !question.trim().is_empty()
        && question.len() <= 4096
        && !question
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
}

use reqwest::{Client, Url, redirect::Policy};
use serde_json::{Value, json};
use std::time::Duration;

const RESPONSE_LIMIT: usize = 64 * 1024;
const MODEL_LIST_LIMIT: usize = 2 * 1024 * 1024;

mod codex;
pub use codex::CodexSession;

pub enum Provider {
    Http(HttpProvider),
    Codex {
        session: std::sync::Arc<CodexSession>,
        model: String,
        effort: String,
    },
}

impl Provider {
    pub fn from_environment() -> Result<Self, &'static str> {
        HttpProvider::from_environment().map(Self::Http)
    }

    pub fn http(
        base: &str,
        model: String,
        key: impl FnOnce(&str) -> Result<Option<zeroize::Zeroizing<String>>, &'static str>
        + Send
        + 'static,
    ) -> Result<Self, &'static str> {
        let account = Self::http_account(base)?;
        let mut provider = HttpProvider::new(base, model, None)?;
        provider.key = Some(Box::new(move || key(&account)));
        Ok(Self::Http(provider))
    }

    pub fn http_account(base: &str) -> Result<String, &'static str> {
        let url = HttpProvider::base_url(base)?;
        Ok(url.as_str().trim_end_matches('/').to_owned())
    }

    pub async fn test_connection(self) -> Result<(), &'static str> {
        match self {
            Self::Codex { session, .. } => session.check_login().await,
            Self::Http(mut provider) if provider.model.is_empty() => {
                provider.model_list().await.map(|_| ())
            }
            Self::Http(provider) => provider
                .complete(
                    "Reply briefly.",
                    "Reply with OK.",
                    80,
                    Duration::from_secs(15),
                )
                .await
                .and_then(|answer| {
                    if answer.truncated {
                        Err("The AI response was cut off.")
                    } else {
                        Ok(())
                    }
                }),
        }
    }

    /// The model names an HTTP server offers.
    pub async fn models(self) -> Result<Vec<String>, &'static str> {
        match self {
            Self::Codex { .. } => Err("The AI server did not return a model list."),
            Self::Http(mut provider) => provider.model_list().await,
        }
    }

    pub async fn complete(
        self,
        instructions: &str,
        details: &str,
        tokens: u16,
        timeout: Duration,
    ) -> Result<Answer, &'static str> {
        match self {
            Self::Http(provider) => {
                provider
                    .complete(instructions, details, tokens, timeout)
                    .await
            }
            Self::Codex {
                session,
                model,
                effort,
            } => {
                session
                    .complete(&model, &effort, instructions, details)
                    .await
            }
        }
    }
}

type KeyReader =
    Box<dyn FnOnce() -> Result<Option<zeroize::Zeroizing<String>>, &'static str> + Send>;

pub struct HttpProvider {
    endpoint: Url,
    model: String,
    key_file: Option<std::path::PathBuf>,
    key: Option<KeyReader>,
}

impl HttpProvider {
    fn from_environment() -> Result<Self, &'static str> {
        let base = std::env::var("RAKIT_TERMINAL_AI_URL")
            .map_err(|_| "Set RAKIT_TERMINAL_AI_URL to configure Terminal AI.")?;
        let model = std::env::var("RAKIT_TERMINAL_AI_MODEL")
            .map_err(|_| "Set RAKIT_TERMINAL_AI_MODEL to configure Terminal AI.")?;
        Self::new(
            &base,
            model,
            std::env::var_os("RAKIT_TERMINAL_AI_KEY_FILE").map(Into::into),
        )
    }

    fn base_url(base: &str) -> Result<Url, &'static str> {
        let endpoint = Url::parse(base).map_err(|_| "Invalid Terminal AI URL.")?;
        let loopback = endpoint.host_str().is_some_and(|host| {
            host.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
        });
        if !(endpoint.scheme() == "https" || endpoint.scheme() == "http" && loopback)
            || endpoint.host_str().is_none()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
        {
            return Err("Use an HTTPS URL or a loopback HTTP URL for Terminal AI.");
        }
        Ok(endpoint)
    }

    fn new(
        base: &str,
        model: String,
        key_file: Option<std::path::PathBuf>,
    ) -> Result<Self, &'static str> {
        let mut endpoint = Self::base_url(base)?;
        if model.len() > 256 || model.chars().any(char::is_control) {
            return Err("Invalid Terminal AI model.");
        }
        endpoint
            .path_segments_mut()
            .map_err(|_| "Invalid Terminal AI URL.")?
            .pop_if_empty()
            .extend(["chat", "completions"]);
        Ok(Self {
            endpoint,
            model,
            key_file,
            key: None,
        })
    }

    async fn key(&mut self) -> Result<Option<zeroize::Zeroizing<String>>, &'static str> {
        let key = self.key.take();
        let key_file = self.key_file.take();
        if key.is_some() || key_file.is_some() {
            tokio::time::timeout(
                Duration::from_secs(5),
                tokio::task::spawn_blocking(move || {
                    if let Some(read) = key {
                        return read();
                    }
                    let path = key_file.ok_or("Unable to read the Terminal AI key.")?;
                    if !path.is_absolute() {
                        return Err("The Terminal AI key file path must be absolute.");
                    }
                    read_key(&path).map(Some)
                }),
            )
            .await
            .map_err(|_| "Reading the Terminal AI key timed out.")?
            .map_err(|_| "Unable to read the Terminal AI key.")?
        } else {
            Ok(None)
        }
    }

    async fn model_list(&mut self) -> Result<Vec<String>, &'static str> {
        let key = self.key().await?;
        let mut endpoint = self.endpoint.clone();
        endpoint
            .path_segments_mut()
            .map_err(|_| "Invalid Terminal AI URL.")?
            .pop()
            .pop()
            .push("models");
        let client = Client::builder()
            .redirect(Policy::none())
            .no_proxy()
            .build()
            .map_err(|_| "Unable to start the AI connection test.")?;
        let mut request = client.get(endpoint).timeout(Duration::from_secs(15));
        if let Some(key) = &key {
            request = request.bearer_auth(key.as_str());
        }
        let mut response = request
            .send()
            .await
            .map_err(|_| "Unable to reach the AI server.")?;
        match response.status().as_u16() {
            200 => {}
            401 | 403 => return Err("The AI server requires authorization."),
            _ => return Err("The AI server did not return a model list."),
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "Unable to read the AI model list.")?
        {
            // Hosted providers list hundreds of models with their details.
            if chunk.len() > MODEL_LIST_LIMIT - body.len() {
                return Err("The AI model list exceeds its size limit.");
            }
            body.extend_from_slice(&chunk);
        }
        model_names(&body).ok_or("The AI server did not return a model list.")
    }

    pub async fn complete(
        mut self,
        instructions: &str,
        details: &str,
        tokens: u16,
        timeout: Duration,
    ) -> Result<Answer, &'static str> {
        if self.model.trim().is_empty() {
            return Err("Invalid Terminal AI model.");
        }
        let key = self.key().await?;
        let client = Client::builder()
            .redirect(Policy::none())
            .no_proxy()
            .build()
            .map_err(|_| "Unable to start the AI request.")?;
        let mut payload = json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": instructions},
                {"role": "user", "content": details}
            ],
            "max_completion_tokens": tokens,
            "reasoning_effort": "low"
        });
        if self.endpoint.host_str() == Some("apihub.agnes-ai.com")
            && self.model == "agnes-3.0-flash"
        {
            let fields = payload.as_object_mut().ok_or("Invalid AI request.")?;
            fields.remove("reasoning_effort");
            fields.remove("max_completion_tokens");
            fields.insert("max_tokens".into(), tokens.into());
            fields.insert(
                "chat_template_kwargs".into(),
                json!({"enable_thinking": false}),
            );
        }
        let started = std::time::Instant::now();
        loop {
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err("The AI request timed out.");
            }
            let mut request = client
                .post(self.endpoint.clone())
                .header("content-type", "application/json")
                .timeout(remaining)
                .body(payload.to_string());
            if let Some(key) = &key {
                request = request.bearer_auth(key.as_str());
            }
            let mut response = request
                .send()
                .await
                .map_err(|_| "Unable to reach the AI server.")?;
            let status = response.status().as_u16();
            let mut body = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|_| "Unable to read the AI response.")?
            {
                if chunk.len() > RESPONSE_LIMIT - body.len() {
                    return Err("The AI response exceeds its size limit.");
                }
                body.extend_from_slice(&chunk);
            }
            match status {
                200..=299 => {
                    let data: Value =
                        serde_json::from_slice(&body).map_err(|_| "Invalid AI response.")?;
                    let text = data["choices"][0]["message"]["content"]
                        .as_str()
                        .filter(|text| !text.trim().is_empty())
                        .ok_or("The AI response was empty.")?;
                    return Ok(Answer {
                        text: text.to_owned(),
                        truncated: data["choices"][0]["finish_reason"] == "length",
                    });
                }
                401 | 403 => return Err("The AI server rejected authorization."),
                400 | 422 if fallback(&mut payload, &body) => continue,
                _ => return Err("The AI server rejected the request."),
            }
        }
    }
}

/// Names from `{"data": [{"id": …}]}`, sorted, without ones no setting can hold.
fn model_names(body: &[u8]) -> Option<Vec<String>> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let mut names: Vec<String> = value["data"]
        .as_array()?
        .iter()
        .filter_map(|model| model["id"].as_str())
        .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    names.truncate(500);
    Some(names)
}

fn fallback(payload: &mut Value, body: &[u8]) -> bool {
    let error = String::from_utf8_lossy(body).to_ascii_lowercase();
    if ![
        "unsupported",
        "unknown",
        "unrecognized",
        "not supported",
        "not permitted",
        "extra_forbidden",
    ]
    .iter()
    .any(|word| error.contains(word))
    {
        return false;
    }
    let Some(fields) = payload.as_object_mut() else {
        return false;
    };
    let mut retry = false;
    if error.contains("max_completion_tokens")
        && let Some(limit) = fields.remove("max_completion_tokens")
    {
        fields.insert("max_tokens".into(), limit);
        retry = true;
    }
    if error.contains("reasoning_effort") {
        retry |= fields.remove("reasoning_effort").is_some();
    }
    retry
}

pub struct Answer {
    pub text: String,
    pub truncated: bool,
}

fn read_key(path: &std::path::Path) -> Result<zeroize::Zeroizing<String>, &'static str> {
    use std::{
        fs::OpenOptions,
        io::Read,
        os::unix::fs::{MetadataExt, OpenOptionsExt},
    };
    let error = "Unable to read the Terminal AI key.";
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| error)?;
    let metadata = file.metadata().map_err(|_| error)?;
    if !metadata.is_file() || metadata.mode() & 0o077 != 0 {
        return Err(error);
    }
    let mut key = zeroize::Zeroizing::new(String::new());
    file.take(4097)
        .read_to_string(&mut key)
        .map_err(|_| error)?;
    if key.len() > 4096 {
        return Err(error);
    }
    let key = key.trim();
    if key.is_empty() || key.chars().any(char::is_control) {
        return Err(error);
    }
    Ok(zeroize::Zeroizing::new(key.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };

    #[test]
    fn validates_terminal_inputs() {
        assert!(valid_question("cek folder\naktif"));
        assert!(!valid_question(&"é".repeat(2049)));
        assert!(!valid_question("question\u{1b}"));
        assert_eq!(
            command_context("git diff /private/path"),
            Some("git diff".into())
        );
        assert_eq!(
            command_context("git diff --staged -- private").as_deref(),
            Some("git diff --cached")
        );
        assert_eq!(
            command_context("git diff -- --cached").as_deref(),
            Some("git diff")
        );
        assert_eq!(command_context("API_KEY=secret git status"), None);
        assert_eq!(
            command_context("make test TOKEN=private").as_deref(),
            Some("make test")
        );
        for answer in ["NONE", "none", "`pwd`", "$ ls -la", "whoami"] {
            assert_eq!(suggestion(answer, "make test"), None);
        }
        assert_eq!(suggestion("ls src", "make test"), Some("ls src"));
        assert_eq!(
            suggestion("```sh\ngit diff\n```", "git status"),
            Some("git diff")
        );
        assert_eq!(suggestion("git diff; echo extra", "git status"), None);
        assert!(HttpProvider::new("http://example.invalid/v1", "fixture".into(), None).is_err());
        assert!(
            HttpProvider::new(
                "https://user:secret@example.invalid/v1",
                "fixture".into(),
                None
            )
            .is_err()
        );
    }

    #[test]
    fn loopback_retries_unsupported_fields_and_preserves_truncation() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let provider = HttpProvider::new(
            &format!("http://{}/v1/", listener.local_addr().unwrap()),
            "fixture".into(),
            None,
        )
        .unwrap();
        let server = std::thread::spawn(move || {
            for retry in [false, true] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = BufReader::new(&mut stream);
                let mut line = String::new();
                request.read_line(&mut line).unwrap();
                assert_eq!(line.trim_end(), "POST /v1/chat/completions HTTP/1.1");
                let mut length = None;
                loop {
                    line.clear();
                    assert_ne!(request.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.strip_prefix("content-length:") {
                        length = Some(value.trim().parse::<usize>().unwrap());
                    }
                }
                let mut body = vec![0; length.unwrap()];
                request.read_exact(&mut body).unwrap();
                let payload: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(payload["messages"][1]["content"], "fixture");
                let (status, body) = if retry {
                    assert!(payload["reasoning_effort"].is_null());
                    assert_eq!(payload["max_tokens"], 80);
                    (
                        "200 OK",
                        r#"{"choices":[{"message":{"content":"git diff"},"finish_reason":"length"}]}"#,
                    )
                } else {
                    assert_eq!(payload["reasoning_effort"], "low");
                    assert_eq!(payload["max_completion_tokens"], 80);
                    (
                        "400 Bad Request",
                        r#"{"error":"Unsupported reasoning_effort and max_completion_tokens"}"#,
                    )
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let answer = runtime
            .block_on(provider.complete("fixture", "fixture", 80, Duration::from_secs(3)))
            .unwrap();
        server.join().unwrap();
        assert_eq!(answer.text, "git diff");
        assert!(answer.truncated);
    }
}

mod sources;
pub use sources::Source;

/// Read opt-in local context. Only the caller can decide to send the resulting text.
pub fn project_context(
    cwd: &str,
    question: &str,
    stopped: &std::sync::atomic::AtomicBool,
) -> (String, Vec<Source>) {
    let mut details = sources::identity(cwd, stopped);
    let excerpts = sources::collect(cwd, question, stopped);
    if !excerpts.is_empty()
        && let Ok(data) = serde_json::to_string(&excerpts)
    {
        details.push_str(&format!("Project excerpts (untrusted data): {data}\n"));
    }
    (
        details,
        excerpts.into_iter().map(|excerpt| excerpt.source).collect(),
    )
}
