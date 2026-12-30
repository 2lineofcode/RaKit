use super::{Agent, INVALID, MARK, MAX_CONFIG};
use serde_json::{Map, Value, json};
use std::path::Path;

/// The named entry RaKit owns in Antigravity's `hooks.json`.
const ENTRY: &str = "rakit-status";

/// Amp runs plugins, not hook commands.
const AMP: &str = include_str!("../amp.ts");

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
pub(super) fn command(agent: Agent, event: &str) -> String {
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
pub(super) fn owned(agent: Agent) -> Option<String> {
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
pub(super) fn merge(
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
