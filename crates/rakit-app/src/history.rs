//! In-memory command history shared by every pane.

use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use gpui::{App, EntityId, Global};
use rakit_core::history::{Entry, HistoryHost, LIMIT, storable};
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
    pub fn load(cx: &mut App, mut stored: Vec<Entry>) {
        let agents = &crate::prefs::Prefs::get(cx).settings.agent_commands;
        if !agents.is_empty() {
            stored.retain(|entry| !rakit_core::agent::invokes(&entry.command, agents));
        }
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    /// Match quality with recency, session and failure priors.
    #[default]
    Match,
    Recent,
    MostUsed,
    Duration,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Outcome {
    #[default]
    Any,
    Succeeded,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    #[default]
    Any,
    Hour,
    Day,
    Week,
    Month,
}

impl Period {
    fn millis(self) -> Option<i64> {
        const HOUR: i64 = 3_600_000;
        match self {
            Self::Any => None,
            Self::Hour => Some(HOUR),
            Self::Day => Some(24 * HOUR),
            Self::Week => Some(7 * 24 * HOUR),
            Self::Month => Some(30 * 24 * HOUR),
        }
    }
}

/// Narrowing that combines: an execution has to pass every part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filters {
    /// Only executions in exactly this folder.
    pub directory: Option<String>,
    /// Only executions in this folder or below it.
    pub project: Option<String>,
    pub outcome: Outcome,
    pub period: Period,
    pub sort: Sort,
}

impl Filters {
    /// Executions without the metadata a filter asks for do not pass it.
    fn admits(&self, entry: &Entry, now: i64) -> bool {
        let cwd = entry.cwd.as_deref();
        self.directory
            .as_deref()
            .is_none_or(|directory| cwd == Some(directory))
            && self.project.as_deref().is_none_or(|root| {
                cwd.and_then(|cwd| cwd.strip_prefix(root.trim_end_matches('/')))
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
            && match self.outcome {
                Outcome::Any => true,
                Outcome::Succeeded => entry.exit_code == Some(0),
                Outcome::Failed => entry.exit_code.is_some_and(|code| code != 0),
            }
            && self.period.millis().is_none_or(|length| {
                entry
                    .started_at
                    .is_some_and(|started| started >= now.saturating_sub(length))
            })
    }
}

/// One command of a search, with what its matching executions add up to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub command: String,
    /// The newest matching execution.
    pub latest: Entry,
    /// The server of `latest`; `None` for this computer.
    pub host: Option<HistoryHost>,
    pub uses: usize,
    pub longest_ms: Option<f64>,
}

fn epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// Search all query words over `entries`, newest first.
pub fn query<'a>(
    entries: impl Iterator<Item = (Option<&'a HistoryHost>, &'a Entry)>,
    query: &str,
    filters: &Filters,
    limit: usize,
    session: &HashSet<String>,
) -> Vec<Found> {
    if query.chars().take(257).count() > 256 {
        return Vec::new();
    }
    let terms: Vec<_> = query.split_whitespace().collect();
    let normalized = terms.join(" ");
    let letters: usize = terms.iter().map(|term| term.chars().count()).sum();
    let now = epoch_ms();
    struct Group<'a> {
        host: Option<&'a HistoryHost>,
        latest: &'a Entry,
        quality: Option<i64>,
        /// Executions RaKit recorded, and lines only a shell history file has.
        recorded: usize,
        imported: usize,
        longest: Option<f64>,
    }
    let mut order = Vec::new();
    let mut groups: HashMap<&str, Group> = HashMap::new();
    for (host, entry) in entries {
        if !filters.admits(entry, now) {
            continue;
        }
        let group = groups.entry(&entry.command).or_insert_with(|| {
            order.push(entry.command.as_str());
            let quality = fuzzy(&entry.command, &terms).map(|(mut quality, _)| {
                if entry.command.eq_ignore_ascii_case(&normalized) {
                    quality += 12;
                }
                quality
            });
            Group {
                host,
                latest: entry,
                quality: quality.filter(|quality| letters == 0 || *quality >= 8 * letters as i64),
                recorded: 0,
                imported: 0,
                longest: None,
            }
        });
        if entry.started_at.is_some() || entry.exit_code.is_some() {
            group.recorded += 1;
        } else {
            group.imported += 1;
        }
        if let Some(duration) = entry.duration_ms {
            group.longest = Some(group.longest.map_or(duration, |max| max.max(duration)));
        }
    }
    // The newest first, which every order keeps for its ties.
    let mut ranked: Vec<(f64, &str)> = order
        .into_iter()
        .filter_map(|command| {
            let group = &groups[command];
            let quality = group.quality?;
            // The same run can be in both lists, so they are not added up.
            let uses = group.recorded.max(group.imported);
            let score = match filters.sort {
                Sort::Match => {
                    let entry = group.latest;
                    let recency = entry.started_at.map_or(0.5, |start| {
                        let age_days = (now - start).max(0) as f64 / 86_400_000.;
                        (-std::f64::consts::LN_2 * age_days / 3.).exp()
                    });
                    let failed = f64::from(entry.exit_code.is_some_and(|code| code != 0));
                    let current = f64::from(session.contains(command));
                    let prior = ((0.10 * recency + 0.05 * current - 0.03 * failed + 0.03) / 0.18)
                        .clamp(0., 1.);
                    quality as f64 * (0.8 + 0.4 * prior)
                }
                Sort::Recent => 0.,
                Sort::MostUsed => uses as f64,
                Sort::Duration => group.longest.unwrap_or(-1.),
            };
            Some((score, command))
        })
        .collect();
    // Without a query, Best match means the newest.
    if !(terms.is_empty() && filters.sort == Sort::Match) {
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    }
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, command)| {
            let group = &groups[command];
            Found {
                command: command.to_owned(),
                latest: group.latest.clone(),
                host: group.host.cloned(),
                uses: group.recorded.max(group.imported),
                longest_ms: group.longest,
            }
        })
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
        found(entries, query, &Filters::default(), &current)
    }

    fn found(
        entries: &[Entry],
        query: &str,
        filters: &Filters,
        session: &HashSet<String>,
    ) -> Vec<String> {
        let entries = entries.iter().map(|entry| (None, entry));
        super::query(entries, query, filters, 100, session)
            .into_iter()
            .map(|found| found.command)
            .collect()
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

    fn run(command: &str, cwd: &str, days: i64, code: i64, ms: f64) -> Entry {
        Entry {
            cwd: Some(cwd.into()),
            duration_ms: Some(ms),
            ..entry(command, Some(days), code)
        }
    }

    #[test]
    fn filters_combine_and_skip_executions_without_the_metadata() {
        // Newest first, as the panel supplies them.
        let entries = [
            run("make test", "/work/app", 0, 0, 10.),
            run("make test", "/work/app/sub", 2, 1, 20.),
            run("make deploy", "/work/application", 2, 1, 30.),
            run("ls", "/tmp", 40, 0, 1.),
            Entry {
                command: "from histfile".into(),
                ..Entry::default()
            },
        ];
        let none = HashSet::new();
        let with = |filters: Filters| found(&entries, "", &filters, &none);
        assert_eq!(with(Filters::default()).len(), 4);
        let directory = Filters {
            directory: Some("/work/app".into()),
            ..Filters::default()
        };
        assert_eq!(with(directory), ["make test"]);
        // A sibling that shares a prefix is another project.
        let project = Filters {
            project: Some("/work/app".into()),
            ..Filters::default()
        };
        assert_eq!(with(project.clone()), ["make test"]);
        let failed = Filters {
            outcome: Outcome::Failed,
            ..project
        };
        assert_eq!(with(failed), ["make test"]);
        let succeeded = Filters {
            outcome: Outcome::Succeeded,
            ..Filters::default()
        };
        assert_eq!(with(succeeded), ["make test", "ls"]);
        let week = Filters {
            period: Period::Week,
            outcome: Outcome::Failed,
            ..Filters::default()
        };
        assert_eq!(with(week), ["make test", "make deploy"]);
        let hour = Filters {
            period: Period::Hour,
            ..Filters::default()
        };
        assert_eq!(with(hour), ["make test"]);
    }

    #[test]
    fn sorts_by_recency_use_and_longest_duration_with_frequency() {
        let entries = [
            run("new", "/a", 0, 0, 5.),
            run("twice", "/a", 1, 0, 1.),
            run("slow", "/a", 2, 0, 900.),
            run("twice", "/a", 3, 0, 7.),
            // The shell's history file repeats what RaKit already recorded.
            Entry {
                command: "twice".into(),
                ..Entry::default()
            },
        ];
        let none = HashSet::new();
        let sorted = |sort| {
            let filters = Filters {
                sort,
                ..Filters::default()
            };
            found(&entries, "", &filters, &none)
        };
        assert_eq!(sorted(Sort::Recent), ["new", "twice", "slow"]);
        assert_eq!(sorted(Sort::MostUsed), ["twice", "new", "slow"]);
        assert_eq!(sorted(Sort::Duration), ["slow", "twice", "new"]);
        let all = super::query(
            entries.iter().map(|entry| (None, entry)),
            "twice",
            &Filters::default(),
            100,
            &none,
        );
        assert_eq!(all[0].uses, 2);
        assert_eq!(all[0].longest_ms, Some(7.));
    }

    #[test]
    fn a_full_history_is_searched_quickly() {
        let entries: Vec<_> = (0..LIMIT)
            .map(|at| {
                run(
                    &format!("git commit -m 'change {}'", at % 4000),
                    "/work/app",
                    1,
                    0,
                    1.,
                )
            })
            .collect();
        let filters = Filters {
            project: Some("/work".into()),
            sort: Sort::MostUsed,
            ..Filters::default()
        };
        let results = super::query(
            entries.iter().map(|entry| (None, entry)),
            "git commit",
            &filters,
            100,
            &HashSet::new(),
        );
        assert_eq!(results.len(), 100);
        assert_eq!(results[0].uses, 3);
    }
}
