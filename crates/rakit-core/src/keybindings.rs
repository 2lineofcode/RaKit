//! Read-only loader for RaKit `keybindings.json` over the bundled action catalog.

use crate::DataDir;
use serde_json::Value;
use std::collections::BTreeMap;

const LIMIT: u64 = 16 * 1024;

/// Returns action name to GPUI chord list, with user overrides applied.
pub fn load(data: &DataDir) -> BTreeMap<String, Vec<String>> {
    parse(data.read_small("keybindings.json", LIMIT).as_deref())
}

pub fn parse(overrides: Option<&str>) -> BTreeMap<String, Vec<String>> {
    let catalog: BTreeMap<String, Vec<String>> =
        serde_json::from_str(include_str!("../assets/keybindings-actions.json"))
            .unwrap_or_default();
    let mut map: BTreeMap<_, _> = catalog
        .into_iter()
        .map(|(action, mut entry)| {
            // The first item is the label.
            if !entry.is_empty() {
                entry.remove(0);
            }
            (action, entry)
        })
        .collect();
    let user: BTreeMap<String, Value> = overrides
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    for (action, value) in user {
        let Some(chords) = map.get_mut(&action) else {
            continue;
        };
        match value {
            Value::Null => chords.clear(),
            Value::String(chord) => *chords = vec![chord],
            Value::Array(list) => {
                *chords = list
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .take(4)
                    .collect()
            }
            _ => {}
        }
    }
    for chords in map.values_mut() {
        chords.retain(|c| c.len() <= 40 && c.bytes().all(|b| b.is_ascii_graphic()));
        for chord in chords.iter_mut() {
            *chord = gpui_chord(chord);
        }
        chords.retain(|c| !c.is_empty());
    }
    map
}

/// `cmd+shift+plus` becomes `cmd-shift-+`. Unknown modifiers drop the chord.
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
    parts.push(if key == "plus" { "+" } else { key });
    parts.join("-")
}
