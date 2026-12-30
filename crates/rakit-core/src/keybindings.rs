//! RaKit `keybindings.json` over the bundled action catalog, and the rules the
//! shortcut editor applies. Callers write only for profiles they may change.

use crate::DataDir;
use serde_json::Value;
use std::collections::BTreeMap;

const LIMIT: u64 = 16 * 1024;

/// Returns action name to GPUI chord list, with user overrides applied.
pub fn load(data: &DataDir) -> BTreeMap<String, Vec<String>> {
    parse(data.read_small("keybindings.json", LIMIT).as_deref())
}

/// An invalid file keeps every default, as in RaKit.
pub fn parse(text: Option<&str>) -> BTreeMap<String, Vec<String>> {
    let overrides = parse_overrides(text).unwrap_or_default();
    actions()
        .into_iter()
        .map(|(action, _, defaults)| {
            let mut keys: Vec<String> = chords(&overrides, &action, &defaults)
                .iter()
                .map(|chord| gpui_chord(chord))
                .filter(|chord| !chord.is_empty())
                .collect();
            keys.dedup();
            (action, keys)
        })
        .collect()
}

/// Convert RaKit chords to GPUI syntax. Unknown modifiers drop the chord.
fn gpui_chord(chord: &str) -> String {
    let mut parts: Vec<&str> = chord.split('+').collect();
    let Some(key) = parts.pop() else {
        return String::new();
    };
    if key.is_empty()
        || !parts
            .iter()
            .all(|p| matches!(*p, "cmd" | "ctrl" | "alt" | "shift"))
    {
        return String::new();
    }
    // GPUI on macOS reports Shift+= as "+" with Shift already consumed.
    let key = if matches!(key, "=" | "plus") && parts.contains(&"shift") {
        parts.retain(|part| *part != "shift");
        "+"
    } else if key == "plus" {
        "+"
    } else {
        key
    };
    parts.push(key);
    parts.join("-")
}

/// Actions in RaKit's catalog order: id, label and default chords.
pub fn actions() -> Vec<(String, String, Vec<String>)> {
    // `serde_json` sorts object keys, so read one action per line for the order.
    include_str!("../assets/keybindings-actions.json")
        .lines()
        .filter_map(|line| {
            let (id, rest) = line.trim().trim_end_matches(',').split_once("\": ")?;
            let mut list: Vec<String> = serde_json::from_str(rest).ok()?;
            if list.is_empty() {
                return None;
            }
            let label = list.remove(0);
            Some((id.trim_start_matches('"').to_owned(), label, list))
        })
        .collect()
}

/// User entries of a keybindings file; `None` disables an action.
pub type Overrides = BTreeMap<String, Option<Vec<String>>>;

pub fn parse_overrides(text: Option<&str>) -> Result<Overrides, String> {
    const INVALID: &str = "Invalid keybindings file.";
    let Some(text) = text else {
        return Ok(Overrides::new());
    };
    let user: BTreeMap<String, Value> =
        serde_json::from_str(text).map_err(|_| INVALID.to_owned())?;
    let mut overrides = Overrides::new();
    for (action, value) in user {
        // Older files may still name the retired composer action.
        if action == "terminal:rich-input" {
            continue;
        }
        let chords = match value {
            Value::Null => None,
            Value::String(chord) => Some(vec![chord]),
            Value::Array(list) => Some(
                list.iter()
                    .map(|chord| chord.as_str().map(str::to_owned))
                    .collect::<Option<_>>()
                    .ok_or(INVALID)?,
            ),
            _ => return Err(INVALID.to_owned()),
        };
        overrides.insert(action, chords);
    }
    // Carry custom and disabled shortcuts forward when loading older profiles.
    if let Some(chords) = overrides.remove("workspace:agent-dashboard") {
        overrides
            .entry("workspace:agent-inbox".into())
            .or_insert(chords);
    }
    validate(&overrides)?;
    Ok(overrides)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Workspace,
    Terminal,
    Notes,
    Database,
    Monitor,
    Docker,
    Palette,
}

pub fn scope(action: &str) -> Scope {
    match action.split_once(':').map(|(area, _)| area) {
        Some("terminal") => Scope::Terminal,
        Some("notes") => Scope::Notes,
        Some("database") => Scope::Database,
        Some("monitor") => Scope::Monitor,
        Some("docker") => Scope::Docker,
        _ if action == "workspace:palette-actions" => Scope::Palette,
        _ => Scope::Workspace,
    }
}

fn scopes_overlap(a: Scope, b: Scope) -> bool {
    a == b
        || (a != Scope::Palette
            && b != Scope::Palette
            && (a == Scope::Workspace || b == Scope::Workspace))
}

/// Chords in effect for `action`.
pub fn chords(overrides: &Overrides, action: &str, defaults: &[String]) -> Vec<String> {
    if let Some(chords) = overrides.get(action) {
        return chords.clone().unwrap_or_default();
    }
    // Existing remaps stay usable if they already claim a default added later.
    let new_page_action = matches!(
        action,
        "notes:sidebar"
            | "database:find"
            | "database:sidebar"
            | "monitor:sidebar"
            | "monitor:find"
            | "docker:sidebar"
    );
    let database = scope(action) == Scope::Database;
    let inherited_find = matches!(action, "database:find" | "monitor:find")
        .then(|| overrides.get("terminal:find"))
        .flatten();
    let initial = if let Some(keys) = inherited_find {
        // Preserve the previous shared Find binding unless a page action already uses it.
        let occupied = actions();
        let keys = keys.as_deref().unwrap_or_default();
        if keys.iter().any(|key| {
            occupied.iter().any(|(other, _, defaults)| {
                other != action
                    && scope(other) == scope(action)
                    && overrides.get(other).map_or_else(
                        || defaults.contains(key),
                        |keys| keys.as_ref().is_some_and(|keys| keys.contains(key)),
                    )
            })
        }) {
            defaults
        } else {
            keys
        }
    } else {
        defaults
    };
    let added = matches!(
        action,
        "terminal:reopen-tab"
            | "workspace:menu"
            | "workspace:palette-saved"
            | "workspace:palette-files"
            | "workspace:network"
            | "workspace:notes"
            | "workspace:ssh"
            | "workspace:database"
            | "workspace:system-monitor"
            | "workspace:agent-inbox"
            | "workspace:docker"
    );
    initial
        .iter()
        .filter(|chord| {
            !(new_page_action || database || added)
                || !overrides.iter().any(|(other, keys)| {
                    scope(other) != Scope::Palette
                        && (added
                            || scope(other) == Scope::Workspace
                            || new_page_action && scope(other) == scope(action))
                        && keys.as_ref().is_some_and(|keys| keys.contains(chord))
                })
        })
        .cloned()
        .collect()
}

fn valid_key(key: &str) -> bool {
    matches!(
        key,
        "left"
            | "right"
            | "up"
            | "down"
            | "home"
            | "end"
            | "pageup"
            | "pagedown"
            | "backspace"
            | "delete"
            | "enter"
            | "tab"
            | "space"
            | "plus"
    ) || key.len() == 1
        && key
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"`-=[]\\;',./".contains(&c))
        || key
            .strip_prefix('f')
            .and_then(|number| number.parse::<u8>().ok())
            .is_some_and(|number| (1..=20).contains(&number))
}

const RESERVED: [&str; 24] = [
    "cmd+q",
    "cmd+h",
    "cmd+alt+h",
    "cmd+m",
    "cmd+alt+m",
    "cmd+tab",
    "cmd+shift+tab",
    "cmd+`",
    "cmd+shift+`",
    "cmd+.",
    "cmd+a",
    "cmd+c",
    "cmd+x",
    "cmd+v",
    "cmd+z",
    "cmd+shift+z",
    "cmd+ctrl+f",
    "cmd+alt+escape",
    "cmd+space",
    "cmd+alt+space",
    "ctrl+c",
    "ctrl+d",
    "ctrl+z",
    "shift+f10",
];

/// RaKit's checks: known actions, well formed chords, nothing reserved or shared.
pub fn validate(overrides: &Overrides) -> Result<(), String> {
    let actions = actions();
    let label = |id: &str| {
        actions
            .iter()
            .find(|(action, ..)| action == id)
            .map_or_else(|| id.to_owned(), |(id, label, _)| action_label(id, label))
    };
    for (action, chords) in overrides {
        if !actions.iter().any(|(id, ..)| id == action) {
            return Err(format!("Unknown shortcut action: {action}"));
        }
        let Some(chords) = chords else {
            continue;
        };
        let invalid = || format!("Invalid shortcut for {}.", label(action));
        if chords.is_empty() || chords.len() > 4 {
            return Err(invalid());
        }
        for (at, chord) in chords.iter().enumerate() {
            let mut parts: Vec<&str> = chord.split('+').collect();
            let key = parts.pop().unwrap_or_default();
            let ordered: Vec<&str> = ["cmd", "ctrl", "alt", "shift"]
                .into_iter()
                .filter(|modifier| parts.contains(modifier))
                .collect();
            if chord.len() > 40
                || !valid_key(key)
                || parts != ordered
                || !parts.iter().any(|part| *part != "shift") && !key.starts_with('f')
                || chords[..at].contains(chord)
            {
                return Err(invalid());
            }
            if RESERVED.contains(&chord.as_str())
                || action != "terminal:focus-pane" && chord == "cmd+enter"
                || action != "terminal:save" && !action.starts_with("notes:") && chord == "cmd+s"
                || action != "terminal:completions" && chord == "ctrl+space"
            {
                return Err(format!("Shortcut reserved: {}", format_chord(chord)));
            }
        }
    }
    let mut bound: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (action, _, defaults) in &actions {
        for chord in chords(overrides, action, defaults) {
            let taken = bound.entry(gpui_chord(&chord)).or_default();
            // The palette's menu action only applies inside its own input.
            let conflict = taken
                .iter()
                .find(|other| **other != action && scopes_overlap(scope(action), scope(other)));
            if let Some(&other) = conflict {
                let (mine, theirs) = if overrides.contains_key(action) {
                    (action.as_str(), other)
                } else {
                    (other, action.as_str())
                };
                return Err(format!(
                    "{} is already used by {}.",
                    label(mine),
                    label(theirs)
                ));
            }
            taken.push(action);
        }
    }
    Ok(())
}

/// Tab actions carry their number in the id.
pub fn action_label(id: &str, label: &str) -> String {
    let number = id.strip_prefix("terminal:tab-").unwrap_or_default();
    label.replace("{0}", number)
}

/// `cmd+shift+d` as `⇧⌘D`, the way RaKit writes it.
pub fn format_chord(chord: &str) -> String {
    let mut parts: Vec<&str> = chord.split('+').collect();
    let key = parts.pop().unwrap_or_default();
    let plus = parts.contains(&"shift") && matches!(key, "=" | "plus");
    #[cfg(target_os = "linux")]
    let mut label: String = [
        ("cmd", "Super+"),
        ("ctrl", "Ctrl+"),
        ("alt", "Alt+"),
        ("shift", "Shift+"),
    ]
    .into_iter()
    .filter_map(|(key, label)| parts.contains(&key).then_some(label))
    .collect();
    #[cfg(not(target_os = "linux"))]
    let order = if plus {
        ["cmd", "ctrl", "alt", "shift"]
    } else {
        ["shift", "cmd", "ctrl", "alt"]
    };
    #[cfg(not(target_os = "linux"))]
    let mut label: String = order
        .into_iter()
        .filter(|modifier| parts.contains(modifier))
        .map(|modifier| match modifier {
            "cmd" => '⌘',
            "ctrl" => '⌃',
            "alt" => '⌥',
            _ => '⇧',
        })
        .collect();
    if plus {
        label.push('+');
        return label;
    }
    match key {
        "left" => label.push('←'),
        "right" => label.push('→'),
        "up" => label.push('↑'),
        "down" => label.push('↓'),
        "plus" => label.push('+'),
        _ if key.len() == 1 || key.starts_with('f') => label.push_str(&key.to_uppercase()),
        _ => {
            let mut letters = key.chars();
            label.extend(letters.next().map(|first| first.to_ascii_uppercase()));
            label.push_str(letters.as_str());
        }
    }
    label
}

/// Every chord of one action, formatted; empty when unassigned.
pub fn shortcut_label(overrides: &Overrides, action: &str) -> String {
    let defaults = actions()
        .into_iter()
        .find(|(id, ..)| id == action)
        .map(|(_, _, defaults)| defaults)
        .unwrap_or_default();
    let mut labels: Vec<_> = chords(overrides, action, &defaults)
        .iter()
        .map(|chord| format_chord(chord))
        .collect();
    labels.dedup();
    labels.join(", ")
}

/// The file's text, when it can be read.
pub fn read(data: &DataDir) -> Option<String> {
    data.read_small("keybindings.json", LIMIT)
}

/// Write `overrides` if the file still holds `expected`; returns the new text.
pub fn save(
    data: &DataDir,
    expected: Option<&str>,
    overrides: &Overrides,
) -> Result<String, String> {
    const FAILED: &str = "Unable to save keybindings.";
    validate(overrides)?;
    let path = data.root().join("keybindings.json");
    let current = read(data);
    if current.as_deref() != expected || current.is_none() && path.exists() {
        return Err("Reopen Keyboard Shortcuts before editing.".into());
    }
    let document: serde_json::Map<String, Value> = overrides
        .iter()
        .map(|(action, chords)| {
            let value = match chords.as_deref() {
                None => Value::Null,
                Some([chord]) => chord.clone().into(),
                Some(chords) => chords.into(),
            };
            (action.clone(), value)
        })
        .collect();
    let text = serde_json::to_string_pretty(&document).map_err(|_| FAILED)? + "\n";
    if text.len() as u64 > LIMIT {
        return Err("The keybindings file exceeds 16 KiB.".into());
    }
    std::fs::create_dir_all(data.root()).map_err(|_| FAILED)?;
    let temporary = data.root().join(".keybindings.json.tmp");
    std::fs::write(&temporary, &text).map_err(|_| FAILED)?;
    std::fs::rename(&temporary, path).map_err(|_| FAILED)?;
    Ok(text)
}

#[cfg(test)]
mod shortcut_tests {
    use super::{Overrides, actions, format_chord, parse, parse_overrides, validate};

    #[test]
    fn shifted_plus_opens_git_instead_of_enlarging_font() {
        let bindings = parse(None);
        assert_eq!(bindings["terminal:git"], ["cmd-+"]);
        assert_eq!(bindings["terminal:font-increase"], ["cmd-="]);
        assert!(parse_overrides(Some(r#"{"terminal:font-increase": "cmd+plus"}"#)).is_err());
    }

    #[test]
    fn applies_rakit_rules() {
        assert_eq!(actions()[0].0, "workspace:menu");
        #[cfg(target_os = "linux")]
        {
            assert_eq!(format_chord("cmd+shift+d"), "Super+Shift+D");
            assert_eq!(format_chord("cmd+shift+="), "Super+Shift++");
        }
        #[cfg(not(target_os = "linux"))]
        {
            assert_eq!(format_chord("cmd+shift+d"), "⇧⌘D");
            assert_eq!(format_chord("cmd+shift+="), "⌘⇧+");
        }
        // The bundled defaults are free of conflicts.
        assert_eq!(validate(&Overrides::new()), Ok(()));
        for bad in [
            r#"{"nope": "cmd+y"}"#,
            r#"{"terminal:clear": "cmd+q"}"#,
            r#"{"terminal:clear": "k"}"#,
            r#"{"terminal:clear": "cmd+t"}"#,
        ] {
            assert!(parse_overrides(Some(bad)).is_err(), "{bad}");
        }
        let good = r#"{"terminal:clear": null, "terminal:rich-input": "cmd+y"}"#;
        assert_eq!(parse_overrides(Some(good)).map(|o| o.len()), Ok(1));
    }

    fn invalid(json: &str) -> Option<String> {
        parse_overrides(Some(json)).err()
    }

    #[test]
    fn file_overrides_remap_add_disable_and_keep_omitted_defaults() {
        let file = r#"{"terminal:new-tab":["cmd+alt+n","ctrl+9"],"workspace:notes":null,
            "workspace:palette":"cmd+shift+p","terminal:rich-input":"ctrl+g"}"#;
        let bindings = parse(Some(file));
        assert_eq!(bindings["terminal:new-tab"], ["cmd-alt-n", "ctrl-9"]);
        assert!(bindings["workspace:notes"].is_empty());
        assert_eq!(bindings["workspace:palette"], ["cmd-shift-p"]);
        // A later default yields to the remap that already claims it.
        assert!(bindings["workspace:palette-saved"].is_empty());
        assert_eq!(bindings["terminal:split-right"], ["cmd-d"]);
        assert_eq!(bindings["terminal:reopen-tab"], ["cmd-shift-t"]);
        let remapped = parse(Some(r#"{"terminal:new-tab":"cmd+shift+t"}"#));
        assert!(remapped["terminal:reopen-tab"].is_empty());
    }

    #[test]
    fn defaults_take_part_in_conflicts_and_idle_workspaces_may_share() {
        assert!(invalid("{}").is_none());
        assert!(
            invalid(r#"{"terminal:new-tab":"cmd+p"}"#)
                .unwrap()
                .contains("Command Palette")
        );
        assert!(invalid(r#"{"notes:new":"cmd+shift+f"}"#).is_some());
        assert!(invalid(r#"{"notes:new":"cmd+d"}"#).is_none());
        assert!(
            invalid(r#"{"notes:new":"cmd+z"}"#)
                .unwrap()
                .starts_with("Shortcut reserved")
        );
        for bad in [
            r#"{"workspace:unknown":"cmd+p"}"#,
            r#"{"terminal:new-tab":"t"}"#,
            r#"{"terminal:new-tab":"cmd+cmd+t"}"#,
            r#"{"terminal:new-tab":"cmd+k cmd+t"}"#,
            r#"{"terminal:new-tab":[]}"#,
            r#"{"terminal:new-tab":["cmd+t","cmd+t"]}"#,
            r#"{"terminal:new-tab":[123]}"#,
            r#"{"terminal:new-tab":"ctrl+space"}"#,
            "[]",
            "null",
            "{",
        ] {
            assert!(invalid(bad).is_some(), "{bad}");
        }
        assert!(invalid(r#"{"workspace:palette-actions":"cmd+p"}"#).is_none());
        assert!(invalid(r#"{"terminal:save":"cmd+s","notes:save":"cmd+s"}"#).is_none());
        assert!(invalid(r#"{"workspace:palette-files":"cmd+p"}"#).is_some());
    }

    #[test]
    fn inbox_inherits_the_retired_dashboard_shortcut() {
        let old = r#"{"workspace:agent-dashboard":"ctrl+7"}"#;
        assert_eq!(parse(Some(old))["workspace:agent-inbox"], ["ctrl-7"]);
        let disabled = r#"{"workspace:agent-dashboard":null}"#;
        assert!(parse(Some(disabled))["workspace:agent-inbox"].is_empty());
        let both = r#"{"workspace:agent-dashboard":"ctrl+7","workspace:agent-inbox":"ctrl+8"}"#;
        assert_eq!(parse(Some(both))["workspace:agent-inbox"], ["ctrl-8"]);
    }

    #[test]
    fn page_shortcuts_yield_to_existing_remaps() {
        let defaults = parse(None);
        assert_eq!(defaults["workspace:menu"], ["alt-`"]);
        for (page, key) in [("system-monitor", "s"), ("agent-inbox", "a")] {
            let action = format!("workspace:{page}");
            assert_eq!(defaults[&action], [format!("alt-{key}")]);
            let file = format!(r#"{{"terminal:new-tab":"alt+{key}"}}"#);
            assert!(parse(Some(&file))[&action].is_empty());
        }
        let pages = ["network", "notes", "ssh", "database", "docker"];
        for (index, page) in pages.iter().enumerate() {
            let chord = format!("alt-{}", index + 1);
            let action = format!("workspace:{page}");
            assert_eq!(defaults[&action], [chord.as_str()]);
            let file = format!(r#"{{"terminal:new-tab":"alt+{}"}}"#, index + 1);
            let remapped = parse(Some(&file));
            assert!(remapped[&action].is_empty(), "{action}");
            assert_eq!(remapped["terminal:new-tab"], [chord]);
        }
        let menu = parse(Some(r#"{"terminal:new-tab":"alt+`"}"#));
        assert!(menu["workspace:menu"].is_empty());
        let database = parse(Some(r#"{"workspace:palette":"cmd+r"}"#));
        assert!(database["database:refresh-all"].is_empty());
        assert_eq!(database["database:add-connection"], ["cmd-n"]);
    }

    #[test]
    fn newly_configurable_page_shortcuts_preserve_existing_remaps() {
        let defaults = parse(None);
        for action in [
            "terminal:explorer",
            "notes:sidebar",
            "monitor:sidebar",
            "docker:sidebar",
        ] {
            assert_eq!(defaults[action], ["cmd-b"]);
        }
        for action in ["terminal:find", "database:find", "monitor:find"] {
            assert_eq!(defaults[action], ["cmd-f"]);
        }
        let legacy = parse(Some(r#"{"terminal:find":"cmd+g","notes:new":"cmd+b"}"#));
        assert_eq!(legacy["terminal:find"], ["cmd-g"]);
        assert_eq!(legacy["database:find"], ["cmd-g"]);
        assert_eq!(legacy["monitor:find"], ["cmd-g"]);
        assert_eq!(legacy["notes:new"], ["cmd-b"]);
        assert!(legacy["notes:sidebar"].is_empty());
        assert!(invalid(r#"{"notes:sidebar":"cmd+b","notes:new":"cmd+b"}"#).is_some());
        assert!(invalid(r#"{"notes:sidebar":"cmd+b","monitor:sidebar":"cmd+b"}"#).is_none());
    }

    #[test]
    fn saving_preserves_external_edits_and_oversized_files() {
        use super::{read, save};
        let profile = tempfile::tempdir().unwrap();
        let data = crate::DataDir::new(profile.path(), Some(profile.path())).unwrap();
        let path = profile.path().join("keybindings.json");
        assert_eq!(read(&data), None);
        let overrides = parse_overrides(Some(r#"{"workspace:palette":"cmd+alt+p"}"#)).unwrap();
        let text = save(&data, None, &overrides).unwrap();
        assert_eq!(read(&data), Some(text.clone()));
        assert!(save(&data, None, &Overrides::new()).is_err());
        let unknown = Overrides::from([("unknown".to_owned(), None)]);
        assert!(save(&data, Some(&text), &unknown).is_err());
        assert_eq!(read(&data), Some(text));
        std::fs::write(&path, " ".repeat(16 * 1024 + 1)).unwrap();
        assert!(save(&data, None, &Overrides::new()).is_err());
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 16 * 1024 + 1);
    }
}
