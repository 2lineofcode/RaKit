//! Install and remove the status hooks in the user's Claude Code and Codex configuration.
//! Only ever on request.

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

impl Agent {
    fn hooks(self) -> &'static [Hook] {
        match self {
            Self::Claude => CLAUDE,
            Self::Codex => CODEX,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    /// The file holding this agent's user-level hooks.
    fn path(self) -> Option<PathBuf> {
        let (variable, directory, file) = match self {
            Self::Claude => ("CLAUDE_CONFIG_DIR", ".claude", "settings.json"),
            Self::Codex => ("CODEX_HOME", ".codex", "hooks.json"),
        };
        let home = match std::env::var_os(variable).filter(|value| !value.is_empty()) {
            Some(value) => PathBuf::from(value),
            None => PathBuf::from(std::env::var_os("HOME")?).join(directory),
        };
        home.is_absolute().then(|| home.join(file))
    }
}

/// The shell command for one event. It reads and drops the hook's input, stays silent, and
/// does nothing outside a RaKit pane. Hooks have no controlling terminal, hence the TTY path.
fn command(agent: Agent, event: &str) -> String {
    format!(
        r#"command cat >/dev/null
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
        agent = agent.name(),
    )
}

fn group(agent: Agent, matcher: Option<&str>, event: &str) -> Value {
    let mut group = Map::new();
    if let Some(matcher) = matcher {
        group.insert("matcher".into(), matcher.into());
    }
    group.insert(
        "hooks".into(),
        json!([{ "type": "command", "command": command(agent, event), "timeout": 2 }]),
    );
    group.into()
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

fn parse(text: &str) -> Result<Value, &'static str> {
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    let config: Value = serde_json::from_str(text).map_err(|_| INVALID)?;
    let valid = config.as_object().is_some_and(|root| {
        root.get("hooks").is_none_or(|hooks| {
            hooks
                .as_object()
                .is_some_and(|hooks| hooks.values().all(Value::is_array))
        })
    });
    valid.then_some(config).ok_or(INVALID)
}

/// The configuration with our hooks installed or removed; `None` when nothing changes.
fn merge(agent: Agent, original: &str, install: bool) -> Result<Option<String>, &'static str> {
    let before = parse(original)?;
    let mut config = before.clone();
    let root = config.as_object_mut().ok_or(INVALID)?;
    if install {
        let hooks = root
            .entry("hooks")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or(INVALID)?;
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
    } else if let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) {
        let mut emptied = Vec::new();
        for (name, groups) in hooks.iter_mut() {
            let groups = groups.as_array_mut().ok_or(INVALID)?;
            let before = groups.len();
            strip(groups);
            if groups.is_empty() && before > 0 {
                emptied.push(name.clone());
            }
        }
        for name in &emptied {
            hooks.shift_remove(name);
        }
        if hooks.is_empty() && !emptied.is_empty() {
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
    let Some(merged) = merge(agent, original.as_deref().unwrap_or_default(), install)? else {
        return Ok(());
    };
    let mode = fs::metadata(&path).map_or(0o600, |data| data.permissions().mode() & 0o777);
    if let Some(original) = &original {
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
    Ok(merge(agent, &text, true)?.is_none())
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
        for agent in [Agent::Claude, Agent::Codex] {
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
        for agent in [Agent::Claude, Agent::Codex] {
            let output = std::process::Command::new("/bin/sh")
                .args(["-c", &command(agent, "done")])
                .env_remove("RAKIT_AGENT_TOKEN")
                .env_remove("RAKIT_AGENT_TTY")
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap();
            assert!(output.status.success());
            assert!(output.stdout.is_empty() && output.stderr.is_empty());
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
}
