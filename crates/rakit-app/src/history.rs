//! In-memory command history shared by every pane.

use gpui::{App, Global};
use rakit_core::history::{Entry, LIMIT, storable};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Default)]
pub struct History(VecDeque<Entry>);

impl Global for History {}

impl History {
    /// Put stored entries before anything run while they were loading.
    pub fn load(cx: &mut App, stored: Vec<Entry>) {
        let list = &mut cx.default_global::<Self>().0;
        for entry in stored.into_iter().rev() {
            list.push_front(entry);
        }
        Self::trim(list);
    }

    pub fn push(cx: &mut App, command: &str, cwd: Option<String>, started_at: i64) {
        if !storable(command) {
            return;
        }
        let list = &mut cx.default_global::<Self>().0;
        list.push_back(Entry {
            command: command.to_owned(),
            cwd,
            started_at: Some(started_at),
        });
        Self::trim(list);
    }

    pub fn remove(cx: &mut App, command: &str) {
        cx.default_global::<Self>()
            .0
            .retain(|entry| entry.command != command);
    }

    /// When each of `commands` last started.
    pub fn times(cx: &App, commands: &[String]) -> Vec<Option<i64>> {
        let mut found: HashMap<&str, Option<i64>> = HashMap::new();
        let wanted: HashSet<&str> = commands.iter().map(String::as_str).collect();
        for entry in Self::newest(cx) {
            if wanted.contains(entry.command.as_str()) {
                found.entry(&entry.command).or_insert(entry.started_at);
            }
        }
        commands
            .iter()
            .map(|command| found.get(command.as_str()).copied().flatten())
            .collect()
    }

    fn trim(list: &mut VecDeque<Entry>) {
        while list.len() > LIMIT {
            list.pop_front();
        }
    }

    fn newest(cx: &App) -> impl Iterator<Item = &Entry> {
        cx.try_global::<Self>()
            .into_iter()
            .flat_map(|history| history.0.iter().rev())
    }

    /// Unique commands starting with `prefix`, newest first.
    pub fn prefixed(cx: &App, prefix: &str) -> Vec<String> {
        let mut seen = HashSet::new();
        Self::newest(cx)
            .map(|entry| entry.command.as_str())
            .filter(|command| command.starts_with(prefix) && *command != prefix)
            .filter(|command| seen.insert(*command))
            .map(str::to_owned)
            .collect()
    }

    /// Unique commands containing `query`, ignoring case, newest first.
    pub fn search(cx: &App, query: &str, limit: usize) -> Vec<String> {
        let query = query.to_lowercase();
        let mut seen = HashSet::new();
        Self::newest(cx)
            .map(|entry| entry.command.as_str())
            .filter(|command| command.to_lowercase().contains(&query))
            .filter(|command| seen.insert(*command))
            .take(limit)
            .map(str::to_owned)
            .collect()
    }

    /// The command to offer while typing, preferring one run in the same directory.
    pub fn suggest(cx: &App, draft: &str, cwd: Option<&str>) -> Option<String> {
        if draft.trim().is_empty() {
            return None;
        }
        let mut anywhere = None;
        for entry in Self::newest(cx) {
            if entry.command == draft {
                return None;
            }
            if entry.command.starts_with(draft) {
                if entry.cwd.as_deref() == cwd {
                    return Some(entry.command.clone());
                }
                anywhere.get_or_insert(&entry.command);
            }
        }
        anywhere.cloned()
    }
}
