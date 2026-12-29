//! In-memory command history shared by every pane.

use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use gpui::{App, EntityId, Global};
use rakit_core::history::{Entry, LIMIT, storable};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Default)]
pub struct History(VecDeque<Execution>);

struct Execution {
    entry: Entry,
    /// Only the originating pane sees commands begun after its snapshot opened.
    session: Option<(EntityId, Instant)>,
}

impl Global for History {}

impl History {
    /// Put stored entries before anything run while they were loading.
    pub fn load(cx: &mut App, stored: Vec<Entry>) {
        let list = &mut cx.default_global::<Self>().0;
        for entry in stored.into_iter().rev() {
            list.push_front(Execution {
                entry,
                session: None,
            });
        }
        Self::trim(list);
    }

    pub fn push(cx: &mut App, entry: Entry, pane: EntityId, started: Instant) {
        if !storable(&entry.command) {
            return;
        }
        let list = &mut cx.default_global::<Self>().0;
        list.push_back(Execution {
            entry,
            session: Some((pane, started)),
        });
        Self::trim(list);
    }

    pub fn remove(cx: &mut App, command: &str) {
        cx.default_global::<Self>()
            .0
            .retain(|execution| execution.entry.command != command);
    }

    /// Metadata from the latest execution of each command.
    pub fn details<'a>(
        entries: impl Iterator<Item = &'a Entry>,
        commands: &[String],
    ) -> Vec<Entry> {
        let mut found: HashMap<&str, &Entry> = HashMap::new();
        let wanted: HashSet<&str> = commands.iter().map(String::as_str).collect();
        for entry in entries {
            if wanted.contains(entry.command.as_str()) {
                found.entry(&entry.command).or_insert(entry);
            }
        }
        commands
            .iter()
            .map(|command| {
                found
                    .get(command.as_str())
                    .copied()
                    .cloned()
                    .unwrap_or_default()
            })
            .collect()
    }

    fn trim(list: &mut VecDeque<Execution>) {
        while list.len() > LIMIT {
            list.pop_front();
        }
    }

    /// Commands run by this pane, which Warp ranks above other sessions'.
    pub fn session_commands(cx: &App, pane: EntityId) -> HashSet<String> {
        cx.try_global::<Self>()
            .into_iter()
            .flat_map(|history| &history.0)
            .filter(|execution| execution.session.is_some_and(|(owner, _)| owner == pane))
            .map(|execution| execution.entry.command.clone())
            .collect()
    }

    /// Keep live panes separate when learning command sequences.
    pub fn for_hints(cx: &App, pane: EntityId) -> impl Iterator<Item = &Entry> {
        cx.try_global::<Self>()
            .into_iter()
            .flat_map(|history| history.0.iter().rev())
            .filter(move |execution| execution.session.is_none_or(|(owner, _)| owner == pane))
            .map(|execution| &execution.entry)
    }

    pub fn newest(cx: &App, pane: EntityId, opened: Instant) -> impl Iterator<Item = &Entry> {
        cx.try_global::<Self>()
            .into_iter()
            .flat_map(|history| history.0.iter().rev())
            .filter(move |execution| {
                execution
                    .session
                    .is_none_or(|(owner, started)| owner == pane || started <= opened)
            })
            .map(|execution| &execution.entry)
    }
}

/// Search all query words, with newest executions winning ties.
pub fn search<'a>(
    entries: impl Iterator<Item = &'a Entry>,
    query: &str,
    limit: usize,
    session: &HashSet<String>,
) -> Vec<String> {
    if query.chars().take(257).count() > 256 {
        return Vec::new();
    }
    let terms: Vec<_> = query.split_whitespace().collect();
    let normalized = terms.join(" ");
    let letters: usize = terms.iter().map(|term| term.chars().count()).sum();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0., |elapsed| elapsed.as_secs_f64() * 1000.);
    let mut seen = HashSet::new();
    let mut ranked = Vec::new();
    for entry in entries.filter(|entry| seen.insert(entry.command.as_str())) {
        let Some((mut quality, _)) = fuzzy(&entry.command, &terms) else {
            continue;
        };
        if entry.command.eq_ignore_ascii_case(&normalized) {
            quality += 12;
        }
        if letters != 0 && quality < 8 * letters as i64 {
            continue;
        }
        let recency = entry.started_at.map_or(0.5, |start| {
            let age_days = (now - start as f64).max(0.) / 86_400_000.;
            (-std::f64::consts::LN_2 * age_days / 3.).exp()
        });
        let failed = f64::from(entry.exit_code.is_some_and(|code| code != 0));
        let current = f64::from(session.contains(&entry.command));
        let prior = ((0.10 * recency + 0.05 * current - 0.03 * failed + 0.03) / 0.18).clamp(0., 1.);
        ranked.push((quality as f64 * (0.8 + 0.4 * prior), entry.command.as_str()));
        if terms.is_empty() && ranked.len() >= limit {
            break;
        }
    }
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, command)| command.to_owned())
        .collect()
}

pub fn fuzzy(command: &str, terms: &[&str]) -> Option<(i64, Vec<usize>)> {
    let mut score = 0;
    let mut indices = Vec::new();
    for term in terms {
        let (quality, positions) = SkimMatcherV2::default()
            .ignore_case()
            .element_limit(65536)
            .fuzzy_indices(command, term)?;
        let mut previous = None;
        let mut run = 0;
        let mut longest = 0;
        for &index in &positions {
            run = if previous == index.checked_sub(1) {
                run + 1
            } else {
                1
            };
            longest = longest.max(run);
            previous = Some(index);
        }
        score += quality + 4 * (longest - 1);
        indices.extend(positions);
    }
    indices.sort_unstable();
    indices.dedup();
    Some((score, indices))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Cases from RaKit `src-tauri/src/terminal/history/search_tests.rs`.
    fn entry(command: &str, days: Option<i64>, code: i64) -> Entry {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        Entry {
            command: command.into(),
            started_at: days.map(|days| now - days * 86_400_000),
            exit_code: Some(code),
            ..Entry::default()
        }
    }

    fn values(entries: &[Entry], query: &str, current: &[&str]) -> Vec<String> {
        let current = current.iter().map(|command| command.to_string()).collect();
        search(entries.iter(), query, 100, &current)
    }

    #[test]
    fn match_quality_dominates_recency_and_rewards_contiguous_text() {
        let entries = [
            entry("id", Some(30), 0),
            entry("list docker containers", Some(0), 0),
        ];
        assert_eq!(values(&entries, "id", &["list docker containers"])[0], "id");
        let entries = [
            entry("adb tcpip 5000", None, 0),
            entry("txjs-cli push", None, 0),
        ];
        assert_eq!(values(&entries, "tcp", &[])[0], "adb tcpip 5000");
    }

    #[test]
    fn terms_match_anywhere_in_any_order() {
        let entries = [
            entry("cd ~/projects/history_orm", None, 0),
            entry("cd ~/projects/other", None, 0),
        ];
        assert_eq!(
            values(&entries, " orm  cd\thi ", &[]),
            ["cd ~/projects/history_orm"]
        );
    }

    #[test]
    fn recency_session_and_failure_priors_break_equal_quality_matches() {
        let entries = [
            entry("npm test --one", Some(0), 0),
            entry("npm test --two", Some(30), 0),
        ];
        assert_eq!(values(&entries, "npm test", &[])[0], "npm test --one");
        let entries = [
            entry("npm test --two", Some(1), 0),
            entry("npm test --one", Some(1), 0),
        ];
        assert_eq!(
            values(&entries, "npm test", &["npm test --one"])[0],
            "npm test --one"
        );
        let entries = [
            entry("deploy prod --two", Some(1), 7),
            entry("deploy prod --one", Some(1), 0),
        ];
        assert_eq!(values(&entries, "deploy prod", &[])[0], "deploy prod --one");
        let entries = [
            entry("ls --aaa", Some(3650), 0),
            entry("ls --bbb", None, 0),
            entry("ls --ccc", Some(0), 0),
        ];
        assert_eq!(
            values(&entries, "ls", &[]),
            ["ls --ccc", "ls --bbb", "ls --aaa"]
        );
    }

    #[test]
    fn blank_query_keeps_latest_order_and_long_queries_are_refused() {
        let entries = [
            entry("old", Some(0), 0),
            entry("new", None, 7),
            entry("old", Some(3650), 7),
        ];
        assert_eq!(values(&entries, "  ", &["new"]), ["old", "new"]);
        assert!(values(&entries, &"x".repeat(257), &[]).is_empty());
    }

    #[test]
    fn history_terms_can_match_out_of_order_and_deduplicate() {
        let entries = ["git log", "git commit", "git commit"].map(|command| Entry {
            command: command.into(),
            ..Entry::default()
        });
        assert_eq!(values(&entries, "cmt gt", &[]), ["git commit"]);
        assert_eq!(values(&entries, "", &[]), ["git log", "git commit"]);
    }
}
