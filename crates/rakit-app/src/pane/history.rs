//! Composer history: ↑/↓ by prefix, Ctrl+R search, and the inline suggestion.

mod navigation;
mod render;
mod scope;
mod search;
mod suggestions;

use super::Pane;
use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::recent::ago;
use crate::ui::{HandleLine, resize_handle};
use crate::{
    history::{self, Filters, Found, History, Outcome, Period, Sort},
    icons::{icon, icon_button},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{
    Escape, IndentInline, Input, MoveDown, MoveEnd, MoveRight, MoveToNextWord, MoveUp,
    OutdentInline,
};
use rakit_core::i18n::{t, tf};
use rakit_core::{
    DataDir,
    history::{self as stored_history, Entry, HistoryHost, LIMIT, Record, storable_with_agents},
    theme::Theme,
};
use rakit_terminal::ShellContext;
use scope::{HostHistory, Scope, entered_ssh, history_host, runs_on};
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

// shortcut: the lists are not virtualized; raise this once they are.
const RESULTS: usize = 100;

/// Every scope's history, with where each entry ran.
type Everywhere = Arc<Vec<(Option<HistoryHost>, Entry)>>;

#[derive(Default)]
pub(super) struct ComposerHistory {
    scope: Option<Scope>,
    search_scope: Option<Scope>,
    search: Option<Search>,
    filter: SearchFilter,
    /// The stored executions of every server, read when the search opens.
    everywhere: Option<Everywhere>,
    /// The repository of the folder the search opened in.
    project_root: Option<String>,
    _catalog: Option<Task<()>>,
    remote: VecDeque<Entry>,
    remote_file: Vec<Entry>,
    remote_saved: Vec<Entry>,
    remote_host: Option<HistoryHost>,
    remote_pending: bool,
    remote_forgotten: HashSet<String>,
    local: Vec<Entry>,
    local_requested: bool,
    local_pending: bool,
    local_forgotten: HashSet<String>,
    /// Cancels the read of the server's history file.
    reading: Option<Arc<AtomicBool>>,
    /// The connection whose file is already in `remote`.
    imported: bool,
    /// The prompt of the last attempt, so a failure retries only at the next one.
    tried: u64,
}

/// Which executions the search covers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Hosts {
    /// Where this pane's shell is, as ↑ and suggestions see it.
    #[default]
    Current,
    Every,
    /// This computer, from a remote shell.
    Local,
    Server(HistoryHost),
}

/// The choices of the filter row. They last until the search closes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SearchFilter {
    directory: bool,
    project: bool,
    hosts: Hosts,
    outcome: Outcome,
    period: Period,
    sort: Sort,
}

impl SearchFilter {
    fn active(&self) -> bool {
        *self != Self::default()
    }
}

/// One of the filter row's choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Chip {
    Directory,
    Project,
    Hosts,
    Outcome,
    Period,
    Sort,
    Clear,
}

impl Chip {
    /// Alt with this letter does what clicking the chip does.
    fn key(self) -> &'static str {
        match self {
            Self::Directory => "d",
            Self::Project => "p",
            Self::Hosts => "h",
            Self::Outcome => "s",
            Self::Period => "t",
            Self::Sort => "o",
            Self::Clear => "x",
        }
    }

    const EVERY: [Self; 7] = [
        Self::Directory,
        Self::Project,
        Self::Hosts,
        Self::Outcome,
        Self::Period,
        Self::Sort,
        Self::Clear,
    ];
}

struct Search {
    query: String,
    filter: SearchFilter,
    results: Option<Vec<Found>>,
    _task: Task<()>,
    stop: Arc<AtomicBool>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl ComposerHistory {
    fn sync(&mut self, scope: Option<Scope>) -> bool {
        if self.scope == scope {
            return false;
        }
        self.scope = scope;
        self.search_scope = None;
        self.search = None;
        self.filter = SearchFilter::default();
        self.everywhere = None;
        self.project_root = None;
        self.remote.clear();
        self.remote_file.clear();
        self.remote_saved.clear();
        self.remote_host = None;
        self.remote_pending = false;
        self.remote_forgotten.clear();
        self.cancel_read();
        self.imported = false;
        self.tried = 0;
        true
    }

    fn cancel_read(&mut self) {
        if let Some(stop) = self.reading.take() {
            stop.store(true, Ordering::Release);
        }
    }
}

impl Drop for ComposerHistory {
    fn drop(&mut self) {
        self.cancel_read();
    }
}

fn keep_command(command: &str, agents: &str, shell: &ShellContext) -> bool {
    let aliases = if shell.remote {
        &shell.remote_catalog.aliases
    } else {
        &shell.catalog.aliases
    };
    storable_with_agents(command, agents)
        && command
            .split_whitespace()
            .find(|word| !word.contains('='))
            .and_then(|name| aliases.get(name))
            .is_none_or(|expanded| storable_with_agents(expanded, agents))
}

fn imported_entries(
    commands: Vec<String>,
    forgotten: &HashSet<String>,
    agents: &str,
    shell: &ShellContext,
) -> Vec<Entry> {
    commands
        .into_iter()
        .filter(|command| !forgotten.contains(command) && keep_command(command, agents, shell))
        .filter(|command| {
            !matches!(
                command.split_whitespace().next(),
                Some("_rakit_complete" | "_rakit_input_arm")
            )
        })
        .map(|command| Entry {
            command,
            ..Entry::default()
        })
        .collect()
}

/// A preview of older commands; the draft comes back when it is dismissed.
pub(super) struct Nav {
    scope: Option<Scope>,
    draft: String,
    matches: Vec<String>,
    index: usize,
    /// Where the caret was in `draft`.
    cursor: usize,
}

pub(super) struct LastArgument {
    scope: Scope,
    arguments: Vec<String>,
    next: usize,
    _keys: Subscription,
    draft: String,
    range: std::ops::Range<usize>,
}

/// A command submitted from the composer that has not finished.
pub(super) struct Running {
    command: String,
    cwd: Option<String>,
    scope: Option<Scope>,
    revision: u64,
    pub(super) receipt: Option<u64>,
    started: Instant,
    started_at: i64,
}

impl Running {
    pub(super) fn command(&self) -> &str {
        &self.command
    }
}

fn milliseconds(ms: f64) -> String {
    if ms < 1000. {
        format!("{ms:.0} ms")
    } else {
        format!("{:.2} s", ms / 1000.)
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

impl Pane {
    fn active_nav(&self, cx: &App) -> Option<&Nav> {
        let nav = self.nav.as_ref()?;
        let editor = self.composer.read(cx);
        (nav.scope.is_some()
            && nav.scope == self.history_scope()
            && !editor.is_composing()
            && *editor.value() == nav.matches[nav.index])
            .then_some(nav)
    }

    fn active_search(&self, cx: &App) -> Option<Scope> {
        let scope = self.command_history.search_scope?;
        (self.search_open
            && Some(scope) == self.history_scope()
            && !self.search.read(cx).is_composing())
        .then_some(scope)
    }

    /// Read the server's history file once per connection.
    fn import_history(&mut self, scope: Option<Scope>, cx: &mut Context<Self>) {
        if scope == Some(Scope::Local) {
            let shell = self.terminal.shell_context();
            if shell.cwd.is_none() || self.command_history.local_requested {
                return;
            }
            self.command_history.local_requested = true;
            self.command_history.local_pending = true;
            let job = cx.background_spawn(async move { shell.local_history() });
            cx.spawn(async move |this, cx| {
                let commands = job.await;
                let _ = this.update(cx, |pane, cx| {
                    pane.command_history.local = imported_entries(
                        commands,
                        &pane.command_history.local_forgotten,
                        &Prefs::get(cx).settings.agent_commands,
                        &pane.terminal.shell_context(),
                    );
                    pane.command_history.local_forgotten.clear();
                    pane.command_history.local_pending = false;
                    pane.refresh_search(cx);
                });
            })
            .detach();
            return;
        }
        let Some(Scope::Remote(_)) = scope else {
            return;
        };
        let shell = self.terminal.shell_context();
        if self.command_history.remote_host.is_none()
            && let Some(host) = history_host(&shell)
        {
            self.command_history.remote_host = Some(host.clone());
            self.command_history.remote_pending = true;
            let read = cx.background_spawn(async move {
                let data = DataDir::from_env().ok()?;
                stored_history::load_for(&data, Some(&host)).ok()
            });
            cx.spawn(async move |this, cx| {
                let entries = read.await;
                let _ = this.update(cx, |pane, cx| {
                    if pane.history_scope() != scope {
                        return;
                    }
                    let history = &mut pane.command_history;
                    history.remote_pending = false;
                    if let Some(mut entries) = entries {
                        let agents = &Prefs::get(cx).settings.agent_commands;
                        entries.retain(|entry| {
                            !history.remote_forgotten.contains(&entry.command)
                                && (agents.is_empty()
                                    || !rakit_core::agent::invokes(&entry.command, agents))
                        });
                        history.remote_saved = entries;
                    }
                    if history.imported {
                        history.remote_forgotten.clear();
                    }
                    pane.refresh_search(cx);
                });
            })
            .detach();
        }
        let history = &self.command_history;
        if history.imported || history.reading.is_some() {
            return;
        }
        if shell.busy || history.tried == shell.prompt_revision {
            return;
        }
        let Some(remote) = self.remote_tools() else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        self.command_history.tried = shell.prompt_revision;
        self.command_history.reading = Some(stop.clone());
        let cancelled = stop.clone();
        let job = cx.background_spawn(async move { remote.history(&stop) });
        cx.spawn(async move |this, cx| {
            let read = job.await;
            let _ = this.update(cx, |this, cx| {
                if cancelled.load(Ordering::Acquire) {
                    return;
                }
                this.command_history.reading = None;
                if let Ok(commands) = read {
                    this.command_history.imported = true;
                    this.command_history.remote_file = imported_entries(
                        commands,
                        &this.command_history.remote_forgotten,
                        &Prefs::get(cx).settings.agent_commands,
                        &this.terminal.shell_context(),
                    );
                    if !this.command_history.remote_pending {
                        this.command_history.remote_forgotten.clear();
                    }
                    this.refresh_search(cx);
                }
            });
        })
        .detach();
    }

    fn history_entries<'a>(&'a self, scope: Scope, cx: &'a App) -> impl Iterator<Item = &'a Entry> {
        let local = (scope == Scope::Local).then(|| {
            History::newest(cx, self.history_owner, self.history_opened)
                .chain(self.command_history.local.iter().rev())
        });
        let remote = (matches!(scope, Scope::Remote(_))
            && self.command_history.scope == Some(scope))
        .then(|| {
            let shared = self
                .command_history
                .remote_host
                .as_ref()
                .zip(cx.try_global::<HostHistory>())
                .map(|(host, history)| history.newest(host, None));
            shared
                .into_iter()
                .flatten()
                .chain(self.command_history.remote.iter().rev())
                .chain(self.command_history.remote_saved.iter().rev())
                .chain(self.command_history.remote_file.iter().rev())
        });
        local
            .into_iter()
            .flatten()
            .chain(remote.into_iter().flatten())
    }

    pub(super) fn hint_history(&self, cx: &App) -> Vec<Entry> {
        let Some(scope) = self.history_scope() else {
            return Vec::new();
        };
        let compact = |entry: &Entry| {
            // Preserve gaps so skipped entries cannot create false transitions.
            if entry.exit_code.is_some() && entry.command.len() <= 256 {
                entry.clone()
            } else {
                Entry::default()
            }
        };
        if scope == Scope::Local {
            return History::for_hints(cx, self.history_owner)
                .take(512)
                .map(compact)
                .collect();
        }
        let history = &self.command_history;
        if history.scope != Some(scope) {
            return Vec::new();
        }
        history
            .remote_host
            .as_ref()
            .zip(cx.try_global::<HostHistory>())
            .into_iter()
            .flat_map(|(host, shared)| shared.newest(host, Some(self.history_owner)))
            .chain(history.remote.iter().rev())
            .chain(history.remote_saved.iter().rev())
            .take(512)
            .map(compact)
            .collect()
    }

    pub(super) fn track(&mut self, command: &str) {
        let shell = self.terminal.shell_context();
        let scope = Scope::at(&shell, self.terminal.is_ssh());
        self.running = Some(Running {
            command: command.trim_end_matches('\r').to_owned(),
            cwd: if shell.remote {
                shell.remote_cwd
            } else {
                shell.cwd
            },
            scope,
            revision: shell.prompt_revision,
            receipt: None,
            started: Instant::now(),
            started_at: now_ms(),
        });
    }

    /// Remember the submitted command once its prompt has returned.
    pub fn finish_command(&mut self, cx: &mut Context<Self>) {
        let shell = self.terminal.shell_context();
        let scope = Scope::at(&shell, self.terminal.is_ssh());
        self.sync_history_scope(scope);
        self.import_history(scope, cx);
        if shell.busy
            || self
                .running
                .as_ref()
                .is_none_or(|run| run.revision == shell.prompt_revision)
        {
            return;
        }
        let Some(run) = self.running.take() else {
            return;
        };
        let entered = entered_ssh(run.scope, scope);
        if run
            .receipt
            .is_some_and(|id| shell.ssh_submission != Some((id, true)))
            || scope.is_none()
            || run.scope != scope && !entered
            || !keep_command(
                &run.command,
                &Prefs::get(cx).settings.agent_commands,
                &shell,
            )
        {
            return;
        }
        if entered {
            // The connection is up, so keep `ssh` in the local history; it has
            // no exit status until the remote shell ends.
            let duration = run.started.elapsed().as_secs_f64() * 1000.;
            let entry = Entry {
                command: run.command.clone(),
                cwd: run.cwd.clone(),
                started_at: Some(run.started_at),
                exit_code: None,
                duration_ms: None,
            };
            History::push(cx, entry, self.history_owner, run.started);
            self.record = Some(Record {
                host: None,
                command: run.command,
                cwd: run.cwd,
                started_at: run.started_at,
                completed_at: now_ms(),
                duration_ms: duration,
                exit_code: 0,
            });
            return;
        }
        self.queue_ai_hint(&run.command, run.cwd.as_deref(), &shell, cx);
        let duration = run.started.elapsed().as_secs_f64() * 1000.;
        let entry = Entry {
            command: run.command.clone(),
            cwd: run.cwd.clone(),
            started_at: Some(run.started_at),
            exit_code: shell.exit_status.map(i64::from),
            duration_ms: Some(duration),
        };
        let host = if matches!(scope, Some(Scope::Remote(_))) {
            let Some(host) = history_host(&shell) else {
                let entries = &mut self.command_history.remote;
                if entries.len() == LIMIT {
                    entries.pop_front();
                }
                entries.push_back(entry);
                return;
            };
            cx.default_global::<HostHistory>()
                .push(host.clone(), self.history_owner, entry);
            Some(host)
        } else {
            History::push(cx, entry, self.history_owner, run.started);
            None
        };
        if let Some(exit_code) = shell.exit_status {
            self.record = Some(Record {
                host,
                command: run.command,
                cwd: run.cwd,
                started_at: run.started_at,
                completed_at: now_ms(),
                duration_ms: duration,
                exit_code,
            });
        }
    }

    pub fn take_record(&mut self) -> Option<Record> {
        self.record.take()
    }

    pub fn take_forgotten(&mut self) -> Vec<(String, Option<HistoryHost>)> {
        std::mem::take(&mut self.forgotten)
    }

    fn forget(&mut self, command: String, cx: &mut Context<Self>) {
        match self.history_scope() {
            Some(Scope::Local) => {
                History::remove(cx, &command);
                self.command_history
                    .local
                    .retain(|entry| entry.command != command);
                if self.command_history.local_pending {
                    self.command_history.local_forgotten.insert(command.clone());
                }
                self.forgotten.push((command.clone(), None));
            }
            Some(Scope::Remote(_)) => {
                let history = &mut self.command_history;
                history.remote.retain(|entry| entry.command != command);
                history
                    .remote_saved
                    .retain(|entry| entry.command != command);
                history.remote_file.retain(|entry| entry.command != command);
                if history.remote_pending || !history.imported {
                    history.remote_forgotten.insert(command.clone());
                }
                if let Some(host) = &history.remote_host {
                    cx.default_global::<HostHistory>().remove(host, &command);
                    self.forgotten.push((command.clone(), Some(host.clone())));
                }
            }
            None => return,
        }
        if let Some(mut nav) = self.nav.take() {
            nav.matches.retain(|found| *found != command);
            if !nav.matches.is_empty() {
                nav.index = nav.index.min(nav.matches.len() - 1);
                self.nav = Some(nav);
            }
        }
        self.refresh_search(cx);
    }
}

#[cfg(test)]
mod scope_tests {
    use super::suggestions::{last_argument, prefix_hint};
    use super::{ComposerHistory, Entry, Scope, ShellContext};

    #[test]
    fn imported_commands_exclude_agent_aliases_and_credentials() {
        let mut shell = ShellContext::default();
        std::sync::Arc::make_mut(&mut shell.catalog)
            .aliases
            .insert("cc".into(), "claude -p".into());
        let commands = [
            "cc fixture-marker",
            "helper fixture-marker",
            "env API_TOKEN=fixture-marker cmd",
            "pwd",
        ]
        .map(String::from);
        let entries =
            super::imported_entries(commands.into(), &Default::default(), "helper", &shell);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].command, "pwd");
    }

    #[test]
    fn prefix_skips_failed_subcommands_even_if_imported_again() {
        let entry = |command: &str, exit_code| Entry {
            command: command.into(),
            exit_code,
            ..Default::default()
        };
        let entries = [
            entry("git statsu", Some(1)),
            entry("git statsu", None),
            entry("git status", Some(0)),
        ];
        assert_eq!(
            prefix_hint(entries.iter(), "git st", None),
            Some("git status")
        );
        assert_eq!(prefix_hint(entries.iter(), "git stats", None), None);
        assert_eq!(prefix_hint(entries.iter(), "git status", None), None);
    }

    #[test]
    fn last_argument_keeps_shell_quoting_and_ignores_comments() {
        assert_eq!(last_argument("echo 'a b' # comment"), Some("'a b'"));
        assert_eq!(last_argument(r"ls a\ b"), Some(r"a\ b"));
        assert_eq!(last_argument("pwd"), Some("pwd"));
        assert_eq!(last_argument("# comment"), None);
    }

    #[test]
    fn a_hand_typed_ssh_stays_in_local_history_and_hosts_share_theirs() {
        use super::{HistoryHost, HostHistory, entered_ssh};
        use gpui::EntityId;

        assert!(entered_ssh(Some(Scope::Local), Some(Scope::Remote(1))));
        assert!(!entered_ssh(Some(Scope::Remote(1)), Some(Scope::Remote(2))));
        assert!(!entered_ssh(Some(Scope::Local), Some(Scope::Local)));

        let host = |name: &str| HistoryHost {
            shell: "zsh".into(),
            user: "ops".into(),
            hostname: name.into(),
        };
        let entry = |command: &str| Entry {
            command: command.into(),
            ..Entry::default()
        };
        let (first, second) = (EntityId::from(1), EntityId::from(2));
        let mut history = HostHistory::default();
        history.push(host("a"), first, entry("one"));
        history.push(host("a"), second, entry("two"));
        history.push(host("b"), first, entry("other"));
        let a = host("a");
        let commands: Vec<_> = history
            .newest(&a, None)
            .map(|entry| &entry.command)
            .collect();
        assert_eq!(commands, ["two", "one"]);
        assert_eq!(history.session_commands(&a, first), ["one".into()].into());
        history.remove(&a, "one");
        assert_eq!(history.newest(&a, None).count(), 1);
    }

    #[test]
    fn switching_connections_discards_remote_history_and_search() {
        let mut shell = ShellContext::default();
        assert_eq!(Scope::at(&shell, false), Some(Scope::Local));
        shell.remote = true;
        shell.remote_session = 1;
        assert_eq!(Scope::at(&shell, false), None);
        shell.remote_cwd = Some("/workspace".into());
        let mut history = ComposerHistory::default();
        let first = Scope::at(&shell, false);
        assert!(history.sync(first));
        history.search_scope = first;
        history.remote.push_back(Entry {
            command: "ls fixture".into(),
            cwd: shell.remote_cwd.clone(),
            ..Entry::default()
        });
        assert!(!history.sync(first));
        assert!(
            history
                .remote
                .back()
                .is_some_and(|entry| entry.command == "ls fixture")
        );
        shell.remote_session = 2;
        assert!(history.sync(Scope::at(&shell, false)));
        assert!(history.search_scope.is_none());
        assert!(history.remote.is_empty());
    }
}

#[cfg(test)]
mod filter_tests {
    use super::{Entry, History, Pane, now_ms};
    use crate::{pane::bind_composer, prefs::Prefs};
    use rakit_terminal::{Size, Terminal};
    use std::time::{Duration, Instant};

    #[gpui::test]
    fn search_filters_combine_and_clear_from_the_keyboard(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().canonicalize().unwrap();
        let size = Size { cols: 80, rows: 24 };
        let (terminal, _changes, worker) =
            Terminal::start(size, Some(folder.clone()), || Ok(())).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while terminal.shell_context().prompt_revision == 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        cx.update(|cx| {
            gpui_kit::init(cx);
            bind_composer(cx);
            cx.set_global(Prefs::new(Default::default()));
            cx.set_global(History::default());
            cx.bind_keys(crate::workspace::bindings(
                &rakit_core::keybindings::parse(None),
                cx,
            ));
        });
        cx.executor().allow_parking();
        let (pane, cx) = cx.add_window_view(|window, cx| Pane::new(terminal, size, window, cx));
        pane.update_in(cx, |pane, window, cx| {
            pane.input_focus(cx).focus(window, cx)
        });
        let here = folder.to_str().unwrap().to_owned();
        pane.update(cx, |pane, cx| {
            let owner = pane.history_owner;
            for (command, cwd, code) in [
                ("zzfilter other", "/elsewhere", 0),
                ("zzfilter broken", here.as_str(), 1),
                ("zzfilter fine", here.as_str(), 0),
                ("zzfilter broken", here.as_str(), 2),
            ] {
                let entry = Entry {
                    command: command.into(),
                    cwd: Some(cwd.into()),
                    started_at: Some(now_ms()),
                    exit_code: Some(code),
                    duration_ms: Some(1.),
                };
                History::push(cx, entry, owner, Instant::now());
            }
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-r");
        cx.simulate_input("zzfilter");
        cx.run_until_parked();
        let shown = |cx: &mut gpui::VisualTestContext| {
            pane.read_with(cx, |pane, cx| {
                let mut shown: Vec<_> = pane
                    .results(cx)
                    .iter()
                    .map(|found| (found.command.clone(), found.uses))
                    .collect();
                shown.sort();
                shown
            })
        };
        let of = |commands: &[(&str, usize)]| {
            commands
                .iter()
                .map(|(command, uses)| (format!("zzfilter {command}"), *uses))
                .collect::<Vec<_>>()
        };
        let all = of(&[("broken", 2), ("fine", 1), ("other", 1)]);
        assert_eq!(shown(cx), all);
        let press = |cx: &mut gpui::VisualTestContext, keys: &str| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
        };
        press(cx, "alt-s");
        assert_eq!(shown(cx), of(&[("fine", 1), ("other", 1)]));
        press(cx, "alt-d");
        assert_eq!(shown(cx), of(&[("fine", 1)]));
        press(cx, "alt-s");
        assert_eq!(shown(cx), of(&[("broken", 2)]));
        press(cx, "alt-x");
        assert_eq!(shown(cx), all);
        press(cx, "alt-o");
        press(cx, "alt-o");
        assert_eq!(
            pane.read_with(cx, |pane, cx| pane.results(cx)[0].command.clone()),
            "zzfilter broken"
        );
        // The query and the arrows still work with a filter on, and Enter fills
        // the composer without running anything.
        press(cx, "down");
        press(cx, "enter");
        pane.read_with(cx, |pane, cx| {
            assert!(!pane.search_open);
            assert!(pane.composer.read(cx).value().starts_with("zzfilter "));
            assert!(!pane.session_busy());
        });
        press(cx, "ctrl-r");
        pane.read_with(cx, |pane, _| {
            assert!(!pane.command_history.filter.active());
        });
        worker.stop();
        worker.join();
    }
}
