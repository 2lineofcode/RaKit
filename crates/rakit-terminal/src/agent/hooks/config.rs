use super::{Agent, INVALID, MARK, MAX_CONFIG};
use serde_json::{Map, Value, json};
use std::path::Path;

/// The named entry RaKit owns in Antigravity's `hooks.json`.
const ENTRY: &str = "rakit-status";

/// Amp runs plugins, not hook commands.
const AMP: &str = include_str!("../amp.ts");

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Scope {
    Local,
    Development,
    Remote,
}

/// The text to add to a remote host and where it goes, for copying. Merging into a file
/// that already has content is left to the user.
pub fn remote_config(agent: Agent) -> Option<(String, String)> {
    let (_, directory, file) = agent.location();
    let path = format!("~/{directory}/{file}");
    let text = match owned(agent, Scope::Remote) {
        Some(text) => text,
        None => merge(agent, Path::new(file), "", Some(Scope::Remote)).ok()??,
    };
    Some((path, text))
}

/// Never fall back to the socket for a malformed pane token or TTY.
pub(super) fn command(agent: Agent, event: &str, scope: Scope) -> String {
    let reply = if matches!(agent, Agent::Gemini | Agent::Antigravity) {
        "\nprintf '{}'"
    } else {
        ""
    };
    let agent = agent.name();
    let external = if scope != Scope::Remote {
        let (base, path) = if scope == Scope::Development {
            ("${RAKIT_DEV_AGENT_DIR-}", "agent.sock")
        } else if cfg!(target_os = "macos") {
            (
                "${HOME-}",
                "Library/Application Support/RaKit Native/agent.sock",
            )
        } else {
            ("${XDG_RUNTIME_DIR-}", "rakit/agent.sock")
        };
        format!(
            r#"if [ -z "${{RAKIT_AGENT_TOKEN+x}}" ]; then
  case "{base}" in /*) sock="{base}/{path}" ;; *) exit 0 ;; esac
  [ -S "$sock" ] && [ -O "$sock" ] && [ ! -L "$sock" ] || exit 0
  printf 'v1;{agent};{event};%s\n' "$PPID" | /usr/bin/nc -U -w1 "$sock" >/dev/null 2>&1
  exit 0
fi
"#
        )
    } else {
        String::new()
    };
    format!(
        r#"command cat >/dev/null{reply}
{external}marker=${{RAKIT_AGENT_TOKEN-}}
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
    )
}

fn handler(agent: Agent, event: &str, scope: Scope) -> Value {
    let command = command(agent, event, scope);
    match agent {
        // Gemini CLI counts in milliseconds.
        Agent::Gemini => json!({ "type": "command", "command": command, "timeout": 2000 }),
        Agent::Copilot => json!({ "type": "command", "bash": command, "timeoutSec": 2 }),
        _ => json!({ "type": "command", "command": command, "timeout": 2 }),
    }
}

fn group(agent: Agent, matcher: Option<&str>, event: &str, scope: Scope) -> Value {
    let mut group = Map::new();
    if let Some(matcher) = matcher {
        group.insert("matcher".into(), matcher.into());
    }
    group.insert("hooks".into(), json!([handler(agent, event, scope)]));
    group.into()
}

/// A file RaKit alone owns: Copilot reads every file in its hooks directory, and Amp every
/// plugin.
pub(super) fn owned(agent: Agent, scope: Scope) -> Option<String> {
    match agent {
        Agent::Amp if scope == Scope::Remote => {
            Some(AMP.replace("const local = true", "const local = false"))
        }
        Agent::Amp => Some(AMP.to_owned()),
        Agent::Copilot => {
            let mut hooks = Map::new();
            for &(name, matcher, event) in agent.hooks() {
                let mut entry = handler(agent, event, scope);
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

fn antigravity_entry(scope: Scope) -> Value {
    let mut entry = Map::new();
    for &(name, matcher, event) in Agent::Antigravity.hooks() {
        // Only tool events take matcher groups.
        let value = match matcher {
            Some(matcher) => group(Agent::Antigravity, Some(matcher), event, scope),
            None => handler(Agent::Antigravity, event, scope),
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
pub(super) fn merge(
    agent: Agent,
    path: &Path,
    original: &str,
    install: Option<Scope>,
) -> Result<Option<String>, &'static str> {
    let flat = agent == Agent::Droid && path.file_name().is_some_and(|name| name == "hooks.json");
    let before = parse(original, !flat && agent != Agent::Antigravity)?;
    let mut config = before.clone();
    let root = config.as_object_mut().ok_or(INVALID)?;
    if agent == Agent::Antigravity {
        if let Some(scope) = install {
            root.insert(ENTRY.into(), antigravity_entry(scope));
        } else {
            root.shift_remove(ENTRY);
        }
    } else if let Some(scope) = install {
        let hooks = if flat {
            root
        } else {
            root.entry("hooks")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or(INVALID)?
        };
        for &(name, matcher, event) in agent.hooks() {
            let wanted = group(agent, matcher, event, scope);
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
