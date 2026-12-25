//! Install and remove the status hooks in the user's CLI agent configuration. Only ever on
//! request. Event names follow each agent's own hook documentation.

use serde_json::{Map, Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

const INVALID: &str = "The hook configuration is not valid. Nothing was changed.";
const WRITE: &str = "Unable to save the hook configuration.";
const MAX_CONFIG: usize = 1024 * 1024;
/// Every installed command carries this, which is how removal recognizes it.
const MARK: &str = "rakit-notify;agent;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
    Gemini,
    Antigravity,
    Copilot,
    Droid,
    Amp,
}

/// Hook event, matcher and the event kind it reports.
type Hook = (&'static str, Option<&'static str>, &'static str);

const CLAUDE: &[Hook] = &[
    ("SessionStart", Some("startup|resume|clear"), "start"),
    ("UserPromptSubmit", None, "prompt"),
    (
        "PreToolUse",
        Some("AskUserQuestion|ExitPlanMode"),
        "blocked",
    ),
    ("PermissionRequest", None, "blocked"),
    (
        "Notification",
        Some("permission_prompt|elicitation_dialog"),
        "blocked",
    ),
    ("PostToolUse", None, "resume"),
    ("PostToolUseFailure", None, "resume"),
    ("PermissionDenied", None, "resume"),
    ("Stop", None, "done"),
    ("StopFailure", None, "failed"),
    ("SessionEnd", None, "end"),
];

const CODEX: &[Hook] = &[
    ("SessionStart", Some("startup|resume|clear"), "start"),
    ("UserPromptSubmit", None, "prompt"),
    ("PermissionRequest", None, "blocked"),
    ("PostToolUse", None, "resume"),
    ("Stop", None, "done"),
    ("Interrupt", None, "cancelled"),
    ("SessionEnd", None, "end"),
];

const GEMINI: &[Hook] = &[
    ("SessionStart", None, "start"),
    ("BeforeAgent", None, "prompt"),
    ("Notification", Some("ToolPermission"), "blocked"),
    ("AfterTool", None, "resume"),
    ("AfterAgent", None, "done"),
    ("SessionEnd", None, "end"),
];

/// Antigravity has no permission event. `PreInvocation` runs before every model call.
const ANTIGRAVITY: &[Hook] = &[
    ("PreInvocation", None, "prompt"),
    ("PostToolUse", Some("*"), "resume"),
    ("Stop", None, "done"),
];

/// No `sessionStart`: nothing documents that it runs before the first prompt's hook.
const COPILOT: &[Hook] = &[
    ("userPromptSubmitted", None, "prompt"),
    (
        "notification",
        Some("permission_prompt|elicitation_dialog"),
        "blocked",
    ),
    ("postToolUse", None, "resume"),
    ("postToolUseFailure", None, "resume"),
    ("agentStop", None, "done"),
    ("sessionEnd", None, "end"),
];

const DROID: &[Hook] = &[
    ("SessionStart", Some("startup|resume|clear"), "start"),
    ("UserPromptSubmit", None, "prompt"),
    (
        "Notification",
        Some("permission_prompt|elicitation_dialog"),
        "blocked",
    ),
    ("PostToolUse", None, "resume"),
    ("Stop", None, "done"),
    ("SessionEnd", None, "end"),
];

/// The named entry RaKit owns in Antigravity's `hooks.json`.
const ENTRY: &str = "rakit-status";

/// Amp runs plugins, not hook commands.
const AMP: &str = include_str!("amp.ts");

impl Agent {
    pub const ALL: [Self; 7] = [
        Self::Claude,
        Self::Codex,
        Self::Gemini,
        Self::Antigravity,
        Self::Copilot,
        Self::Droid,
        Self::Amp,
    ];

    fn hooks(self) -> &'static [Hook] {
        match self {
            Self::Claude => CLAUDE,
            Self::Codex => CODEX,
            Self::Gemini => GEMINI,
            Self::Antigravity => ANTIGRAVITY,
            Self::Copilot => COPILOT,
            Self::Droid => DROID,
            Self::Amp => &[],
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::Antigravity => "antigravity",
            Self::Copilot => "copilot",
            Self::Droid => "droid",
            Self::Amp => "amp",
        }
    }

    /// The variable that moves the configuration directory, that directory under the home
    /// directory, and the file in it.
    fn location(self) -> (Option<&'static str>, &'static str, &'static str) {
        match self {
            Self::Claude => (Some("CLAUDE_CONFIG_DIR"), ".claude", "settings.json"),
            Self::Codex => (Some("CODEX_HOME"), ".codex", "hooks.json"),
            Self::Gemini => (None, ".gemini", "settings.json"),
            Self::Antigravity => (None, ".gemini/config", "hooks.json"),
            Self::Copilot => (Some("COPILOT_HOME"), ".copilot", "hooks/rakit.json"),
            Self::Droid => (None, ".factory", "settings.json"),
            Self::Amp => (None, ".config/amp", "plugins/rakit.ts"),
        }
    }

    /// The file holding this agent's user-level hooks.
    fn path(self) -> Option<PathBuf> {
        let (variable, directory, file) = self.location();
        let home = match variable
            .and_then(std::env::var_os)
            .filter(|value| !value.is_empty())
        {
            Some(value) => PathBuf::from(value),
            None => PathBuf::from(std::env::var_os("HOME")?).join(directory),
        };
        home.is_absolute().then(|| preferred(self, home.join(file)))
    }
}

/// Droid reads `hooks.json` over `settings.json`, so an existing one is the file to edit.
fn preferred(agent: Agent, path: PathBuf) -> PathBuf {
    let hooks = path.with_file_name("hooks.json");
    if agent == Agent::Droid && hooks.exists() {
        hooks
    } else {
        path
    }
}

/// The text to add to a remote host and where it goes, for copying. Merging into a file
/// that already has content is left to the user.
pub fn remote_config(agent: Agent) -> Option<(String, String)> {
    let (_, directory, file) = agent.location();
    let path = format!("~/{directory}/{file}");
    let text = match owned(agent) {
        Some(text) => text,
        None => merge(agent, Path::new(file), "", true).ok()??,
    };
    Some((path, text))
}

/// The shell command for one event. It reads and drops the hook's input, stays silent, and
/// does nothing outside a RaKit pane. Hooks have no controlling terminal, hence the TTY path.
fn command(agent: Agent, event: &str) -> String {
    format!(
        r#"command cat >/dev/null{reply}
marker=${{RAKIT_AGENT_TOKEN-}}
tty_path=${{RAKIT_AGENT_TTY-}}
[ "${{#marker}}" -eq 32 ] || exit 0
case "$marker" in *[!0-9a-f]*) exit 0 ;; esac
case "$tty_path" in
  /dev/ttys*) tty_number=${{tty_path#/dev/ttys}} ;;
  /dev/pts/*) tty_number=${{tty_path#/dev/pts/}} ;;
  *) exit 0 ;;
esac
case "$tty_number" in ''|*[!0-9]*) exit 0 ;; esac
[ -c "$tty_path" ] && [ -O "$tty_path" ] && [ ! -L "$tty_path" ] || exit 0
{{ printf '\033]777;{MARK}%s;{agent};{event}\007' "$marker" > "$tty_path"; }} 2>/dev/null
exit 0"#,
        // These two read their hook's standard output as JSON.
        reply = if matches!(agent, Agent::Gemini | Agent::Antigravity) {
            "\nprintf '{}'"
        } else {
            ""
        },
        agent = agent.name(),
    )
}

fn handler(agent: Agent, event: &str) -> Value {
    let command = command(agent, event);
    match agent {
        // Gemini CLI counts in milliseconds.
        Agent::Gemini => json!({ "type": "command", "command": command, "timeout": 2000 }),
        Agent::Copilot => json!({ "type": "command", "bash": command, "timeoutSec": 2 }),
        _ => json!({ "type": "command", "command": command, "timeout": 2 }),
    }
}

fn group(agent: Agent, matcher: Option<&str>, event: &str) -> Value {
    let mut group = Map::new();
    if let Some(matcher) = matcher {
        group.insert("matcher".into(), matcher.into());
    }
    group.insert("hooks".into(), json!([handler(agent, event)]));
    group.into()
}

/// A file RaKit alone owns: Copilot reads every file in its hooks directory, and Amp every
/// plugin.
fn owned(agent: Agent) -> Option<String> {
    match agent {
        Agent::Amp => Some(AMP.to_owned()),
        Agent::Copilot => {
            let mut hooks = Map::new();
            for &(name, matcher, event) in agent.hooks() {
                let mut entry = handler(agent, event);
                if let Some(matcher) = matcher {
                    entry["matcher"] = matcher.into();
                }
                hooks.insert(name.into(), json!([entry]));
            }
            let config = json!({ "version": 1, "hooks": hooks });
            serde_json::to_string_pretty(&config)
                .ok()
                .map(|text| text + "\n")
        }
        _ => None,
    }
}

fn antigravity_entry() -> Value {
    let mut entry = Map::new();
    for &(name, matcher, event) in Agent::Antigravity.hooks() {
        // Only tool events take matcher groups.
        let value = match matcher {
            Some(matcher) => group(Agent::Antigravity, Some(matcher), event),
            None => handler(Agent::Antigravity, event),
        };
        entry.insert(name.into(), json!([value]));
    }
    entry.into()
}

fn is_ours(hook: &Value) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|command| command.contains(MARK))
}

/// Drop our hooks from one event, leaving everything the user wrote.
fn strip(groups: &mut Vec<Value>) {
    groups.retain_mut(|group| {
        let Some(hooks) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = hooks.len();
        hooks.retain(|hook| !is_ours(hook));
        before == hooks.len() || !hooks.is_empty()
    });
}

/// `nested` configurations keep their events under `hooks`; Droid's `hooks.json` and
/// Antigravity's do not.
fn parse(text: &str, nested: bool) -> Result<Value, &'static str> {
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    let config: Value = serde_json::from_str(text).map_err(|_| INVALID)?;
    let valid = config.as_object().is_some_and(|root| {
        root.get("hooks").filter(|_| nested).is_none_or(|hooks| {
            hooks
                .as_object()
                .is_some_and(|hooks| hooks.values().all(Value::is_array))
        })
    });
    valid.then_some(config).ok_or(INVALID)
}

/// The configuration with our hooks installed or removed; `None` when nothing changes.
fn merge(
    agent: Agent,
    path: &Path,
    original: &str,
    install: bool,
) -> Result<Option<String>, &'static str> {
    let flat = agent == Agent::Droid && path.file_name().is_some_and(|name| name == "hooks.json");
    let before = parse(original, !flat && agent != Agent::Antigravity)?;
    let mut config = before.clone();
    let root = config.as_object_mut().ok_or(INVALID)?;
    if agent == Agent::Antigravity {
        if install {
            root.insert(ENTRY.into(), antigravity_entry());
        } else {
            root.shift_remove(ENTRY);
        }
    } else if install {
        let hooks = if flat {
            root
        } else {
            root.entry("hooks")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or(INVALID)?
        };
        for &(name, matcher, event) in agent.hooks() {
            let wanted = group(agent, matcher, event);
            let groups = hooks
                .entry(name)
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or(INVALID)?;
            if !groups.contains(&wanted) {
                strip(groups);
                groups.push(wanted);
            }
        }
    } else if let Some(hooks) = if flat {
        Some(&mut *root)
    } else {
        root.get_mut("hooks").and_then(Value::as_object_mut)
    } {
        let mut emptied = Vec::new();
        for (name, groups) in hooks.iter_mut() {
            let Some(groups) = groups.as_array_mut() else {
                continue;
            };
            let before = groups.len();
            strip(groups);
            if groups.is_empty() && before > 0 {
                emptied.push(name.clone());
            }
        }
        for name in &emptied {
            hooks.shift_remove(name);
        }
        if !flat && hooks.is_empty() && !emptied.is_empty() {
            root.shift_remove("hooks");
        }
    }
    if config == before {
        return Ok(None);
    }
    let mut text = serde_json::to_string_pretty(&config).map_err(|_| INVALID)?;
    if original.is_empty() || original.ends_with('\n') {
        text.push('\n');
    }
    if text.len() > MAX_CONFIG {
        return Err(INVALID);
    }
    Ok(Some(text))
}

fn read(path: &Path) -> Result<Option<String>, &'static str> {
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(INVALID),
    };
    if !file.metadata().map_err(|_| INVALID)?.is_file() {
        return Err(INVALID);
    }
    let mut text = String::new();
    (&mut file)
        .take(MAX_CONFIG as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|_| INVALID)?;
    if text.len() > MAX_CONFIG {
        return Err(INVALID);
    }
    Ok(Some(text))
}

/// Write through a temporary file beside `path`, so readers never see a partial file.
fn replace(path: &Path, text: &str, mode: u32) -> Result<PathBuf, &'static str> {
    let temp = path.with_file_name(format!(".rakit-hooks-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.write_all(text.as_bytes())?;
        file.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        return Err(WRITE);
    }
    Ok(temp)
}

fn rename(temp: PathBuf, path: &Path) -> Result<(), &'static str> {
    fs::rename(&temp, path).map_err(|_| {
        let _ = fs::remove_file(temp);
        WRITE
    })
}

fn edit(agent: Agent, path: &Path, install: bool) -> Result<(), &'static str> {
    // A linked dotfile is edited where it lives, so the link survives.
    let path = match fs::canonicalize(path) {
        Ok(path) => path,
        Err(_) if path.symlink_metadata().is_err() => path.to_path_buf(),
        Err(_) => return Err(INVALID),
    };
    let parent = path.parent().ok_or(WRITE)?;
    if !install && !path.exists() {
        return Ok(());
    }
    fs::create_dir_all(parent).map_err(|_| WRITE)?;
    let directory = File::open(parent).map_err(|_| WRITE)?;
    if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(WRITE);
    }
    let original = read(&path)?;
    let merged = match owned(agent) {
        Some(wanted) => {
            let ours = original.as_ref().is_none_or(|text| text.contains(MARK));
            if !ours {
                return Err(INVALID);
            }
            if !install {
                return fs::remove_file(&path).map_err(|_| WRITE);
            }
            if original.as_ref() == Some(&wanted) {
                return Ok(());
            }
            wanted
        }
        None => match merge(
            agent,
            &path,
            original.as_deref().unwrap_or_default(),
            install,
        )? {
            Some(merged) => merged,
            None => return Ok(()),
        },
    };
    let mode = fs::metadata(&path).map_or(0o600, |data| data.permissions().mode() & 0o777);
    if let Some(original) = original.as_ref().filter(|_| owned(agent).is_none()) {
        let mut backup = path.clone().into_os_string();
        backup.push(".rakit-backup");
        let backup = PathBuf::from(backup);
        rename(replace(&backup, original, mode)?, &backup)?;
    }
    let temp = replace(&path, &merged, mode)?;
    if read(&path)? != original {
        let _ = fs::remove_file(temp);
        return Err("The hook configuration changed. Try again.");
    }
    rename(temp, &path)
}

fn configured(agent: Agent, path: &Path) -> Result<bool, &'static str> {
    let Some(text) = read(path)? else {
        return Ok(false);
    };
    match owned(agent) {
        Some(wanted) => Ok(text == wanted),
        None => Ok(merge(agent, path, &text, true)?.is_none()),
    }
}

/// Whether every status hook is in place. Blocking.
pub fn is_installed(agent: Agent) -> bool {
    agent
        .path()
        .is_some_and(|path| configured(agent, &path).unwrap_or(false))
}

/// Add the status hooks to the user's configuration. Blocking; only on request.
pub fn install(agent: Agent) -> Result<(), &'static str> {
    edit(agent, &agent.path().ok_or(WRITE)?, true)
}

/// Take the status hooks out again. Blocking; only on request.
pub fn remove(agent: Agent) -> Result<(), &'static str> {
    edit(agent, &agent.path().ok_or(WRITE)?, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = r#"{
  "theme": "auto",
  "hooks": {
    "PreToolUse": [
      {
        "matcher": "Bash",
        "hooks": [
          {
            "type": "command",
            "command": "rtk hook claude"
          }
        ]
      }
    ]
  },
  "zed": true
}
"#;

    #[test]
    fn installs_beside_user_hooks_once_and_removes_cleanly() {
        for agent in [Agent::Claude, Agent::Codex, Agent::Gemini] {
            let home = tempfile::tempdir().unwrap();
            let path = home.path().join("settings.json");
            fs::write(&path, USER).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(!configured(agent, &path).unwrap());

            edit(agent, &path, true).unwrap();
            let installed = fs::read_to_string(&path).unwrap();
            assert!(configured(agent, &path).unwrap());
            assert!(installed.contains("rtk hook claude"));
            assert!(installed.find("\"theme\"") < installed.find("\"zed\""));
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o644
            );
            let backup = home.path().join("settings.json.rakit-backup");
            assert_eq!(fs::read_to_string(&backup).unwrap(), USER);

            edit(agent, &path, true).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), installed);
            assert_eq!(fs::read_to_string(&backup).unwrap(), USER);

            edit(agent, &path, false).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), USER);
            assert_eq!(fs::read_dir(home.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn creates_a_missing_file_and_keeps_a_link() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("new/hooks.json");
        edit(Agent::Codex, &path, false).unwrap();
        assert!(!path.exists());
        edit(Agent::Codex, &path, true).unwrap();
        assert!(configured(Agent::Codex, &path).unwrap());

        let link = home.path().join("linked.json");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        edit(Agent::Codex, &link, false).unwrap();
        assert!(link.symlink_metadata().unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}\n");
    }

    #[test]
    fn rejects_malformed_and_oversized_files_untouched() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("settings.json");
        let large = format!("{{\"a\":\"{}\"}}", "x".repeat(MAX_CONFIG));
        for text in [
            "{",
            "[]",
            r#"{"hooks":[]}"#,
            r#"{"hooks":{"Stop":{}}}"#,
            &large,
        ] {
            fs::write(&path, text).unwrap();
            assert!(edit(Agent::Claude, &path, true).is_err());
            assert!(edit(Agent::Claude, &path, false).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            assert_eq!(fs::read_dir(home.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn a_hook_is_silent_and_only_writes_inside_a_pane() {
        for agent in Agent::ALL.into_iter().filter(|&agent| agent != Agent::Amp) {
            let output = std::process::Command::new("/bin/sh")
                .args(["-c", &command(agent, "done")])
                .env_remove("RAKIT_AGENT_TOKEN")
                .env_remove("RAKIT_AGENT_TTY")
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            assert!(output.status.success());
            let reply: &[u8] = match agent {
                Agent::Gemini | Agent::Antigravity => b"{}",
                _ => b"",
            };
            assert_eq!(output.stdout, reply);
            assert!(output.stderr.is_empty());
        }
    }

    #[test]
    fn a_hook_in_a_pane_writes_only_its_event_to_the_terminal() {
        let pair = portable_pty::native_pty_system()
            .openpty(Default::default())
            .unwrap();
        let token = "0123456789abcdef0123456789abcdef";
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", &command(Agent::Claude, "blocked")])
            .env("RAKIT_AGENT_TOKEN", token)
            .env("RAKIT_AGENT_TTY", pair.master.tty_name().unwrap())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(br#"{"prompt":"private"}"#)
            .unwrap();
        let expected = format!("\x1b]777;{MARK}{token};claude;blocked\x07");
        let mut frame = vec![0; expected.len()];
        pair.master
            .try_clone_reader()
            .unwrap()
            .read_exact(&mut frame)
            .unwrap();
        assert_eq!(frame, expected.as_bytes());
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success() && output.stdout.is_empty());
    }

    #[test]
    fn files_rakit_owns_are_created_and_deleted_but_never_overwritten() {
        for agent in [Agent::Copilot, Agent::Amp] {
            let home = tempfile::tempdir().unwrap();
            let path = home.path().join("rakit");
            edit(agent, &path, true).unwrap();
            assert!(configured(agent, &path).unwrap());
            edit(agent, &path, false).unwrap();
            assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);
            fs::write(&path, "the user's own").unwrap();
            assert!(edit(agent, &path, true).is_err());
            assert!(edit(agent, &path, false).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), "the user's own");
        }
    }

    #[test]
    fn named_and_flat_configurations_keep_the_users_entries() {
        for (agent, file, user) in [
            (
                Agent::Antigravity,
                "hooks.json",
                "{\n  \"mine\": {\n    \"Stop\": []\n  }\n}\n",
            ),
            (
                Agent::Droid,
                "hooks.json",
                "{\n  \"Stop\": [\n    {\n      \"hooks\": []\n    }\n  ]\n}\n",
            ),
        ] {
            let home = tempfile::tempdir().unwrap();
            let path = home.path().join(file);
            fs::write(&path, user).unwrap();
            edit(agent, &path, true).unwrap();
            assert!(configured(agent, &path).unwrap());
            edit(agent, &path, false).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), user);
        }
    }

    #[test]
    fn every_agent_has_text_to_copy_to_a_server() {
        for agent in Agent::ALL {
            let (path, text) = remote_config(agent).unwrap();
            assert!(path.starts_with("~/."));
            assert!(text.contains(MARK));
        }
    }
}
