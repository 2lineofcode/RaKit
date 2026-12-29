//! Composer history: ↑/↓ by prefix, Ctrl+R search, and the inline suggestion.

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
    history::{self as stored_history, Entry, HistoryHost, LIMIT, Record, storable},
    theme::Theme,
};
use rakit_terminal::ShellContext;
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scope {
    Local,
    Remote(u64),
}

impl Scope {
    fn at(shell: &ShellContext, dedicated_ssh: bool) -> Option<Self> {
        if shell.remote {
            return (shell.remote_session != 0 && shell.remote_cwd.is_some())
                .then_some(Self::Remote(shell.remote_session));
        }
        (!dedicated_ssh).then_some(Self::Local)
    }
}

/// Remote commands run in this app, shared live by every pane on the same host.
#[derive(Default)]
struct HostHistory(VecDeque<(HistoryHost, EntityId, Entry)>);

impl Global for HostHistory {}

impl HostHistory {
    fn push(&mut self, host: HistoryHost, pane: EntityId, entry: Entry) {
        if self.0.len() == LIMIT {
            self.0.pop_front();
        }
        self.0.push_back((host, pane, entry));
    }

    fn newest<'a>(&'a self, host: &'a HistoryHost) -> impl Iterator<Item = &'a Entry> {
        self.0
            .iter()
            .rev()
            .filter(move |(found, ..)| found == host)
            .map(|(.., entry)| entry)
    }

    /// Commands this pane ran, which search ranks above other sessions'.
    fn session_commands(&self, host: &HistoryHost, pane: EntityId) -> HashSet<String> {
        self.0
            .iter()
            .filter(|(found, owner, _)| found == host && *owner == pane)
            .map(|(.., entry)| entry.command.clone())
            .collect()
    }

    fn remove(&mut self, host: &HistoryHost, command: &str) {
        self.0
            .retain(|(found, _, entry)| found != host || entry.command != command);
    }
}

/// A prompt that turned a local command into a remote shell: a hand-typed `ssh`.
fn entered_ssh(run: Option<Scope>, now: Option<Scope>) -> bool {
    run == Some(Scope::Local) && matches!(now, Some(Scope::Remote(_)))
}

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

fn imported_entries(commands: Vec<String>, forgotten: &HashSet<String>) -> Vec<Entry> {
    commands
        .into_iter()
        .filter(|command| storable(command) && !forgotten.contains(command))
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

fn prefix_hint<'a>(
    entries: impl Iterator<Item = &'a Entry>,
    draft: &str,
    cwd: Option<&str>,
) -> Option<&'a str> {
    let mut anywhere = None;
    let mut failed = HashSet::new();
    for entry in entries.filter(|entry| entry.command.starts_with(draft)) {
        let command = entry.command.as_str();
        // Imported shell history can contain the same typo without its exit status.
        if entry.exit_code.is_some_and(|code| code != 0) {
            failed.insert(command);
            continue;
        }
        if entry.exit_code.is_none() && failed.contains(command) {
            continue;
        }
        if command == draft {
            return None;
        }
        if entry.cwd.as_deref() == cwd {
            return Some(command);
        }
        anywhere.get_or_insert(command);
    }
    anywhere
}

fn history_host(shell: &ShellContext) -> Option<HistoryHost> {
    let (shell, user, hostname) = shell.remote_history_host.clone()?;
    Some(HistoryHost {
        shell,
        user,
        hostname,
    })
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

fn last_argument(command: &str) -> Option<&str> {
    use rakit_terminal::completion::{TokenKind, tokens};

    let tokens = tokens(command);
    let mut words = tokens
        .iter()
        .rev()
        .skip_while(|token| matches!(token.kind, TokenKind::Comment | TokenKind::Operator));
    let mut word = words.next()?.range.clone();
    // The lexer splits expansions and quotes inside one shell word into styled spans.
    for token in words.take_while(|token| !matches!(token.kind, TokenKind::Operator)) {
        if token.range.end != word.start {
            break;
        }
        word.start = token.range.start;
    }
    command.get(word)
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
    fn history_scope(&self) -> Option<Scope> {
        Scope::at(&self.terminal.shell_context(), self.terminal.is_ssh())
    }

    fn sync_history_scope(&mut self, scope: Option<Scope>) {
        if self.command_history.sync(scope)
            && let Some(nav) = &mut self.nav
        {
            nav.scope = None;
        }
    }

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

    /// Put a command in the composer without running it.
    pub fn insert_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.nav = None;
        self.composer.update(cx, |editor, cx| {
            editor.replace(command.to_owned(), window, cx)
        });
        self.composer.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Insert a saved command at the selection. A filled template is a whole
    /// command line, so it needs an empty draft or one that is fully selected.
    pub fn insert_saved(
        &mut self,
        command: &str,
        standalone: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.composer_ready() || command.len() > 64 * 1024 {
            return Err("Select an idle terminal pane and reopen the palette.");
        }
        let editor = self.composer.read(cx);
        let draft = editor.value().len();
        if standalone && draft > 0 && editor.selected_range() != (0..draft) {
            return Err("Select the whole terminal draft or clear it before inserting a template.");
        }
        self.insert_command(command, window, cx);
        Ok(())
    }

    pub(crate) fn composer_empty(&self, cx: &App) -> bool {
        self.composer.read(cx).value().is_empty()
    }

    pub(crate) fn composer_draft(&self, cx: &App) -> Option<String> {
        // Raw PTY input, agent prompts and SSH answers have separate owners.
        if self.terminal.shell_context().busy
            || self.ssh_prompt.is_some()
            || self.terminal.ssh_prompt().is_some()
            || self.terminal.alternate_screen()
        {
            return None;
        }
        let draft = self.composer.read(cx).value();
        (!draft.is_empty() && draft.len() <= 64 * 1024).then(|| draft.to_string())
    }

    /// Replace the whole draft, keeping it undoable and the caret at its end.
    pub(crate) fn set_draft(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.quiet = Some(text.to_owned());
        self.composer.update(cx, |editor, cx| {
            editor.begin_undo_group();
            editor.set_selected_range(0..editor.value().len(), cx);
            editor.replace(text.to_owned(), window, cx);
            editor.end_undo_group();
        });
        cx.notify();
    }

    /// Editing a previewed command keeps it as the new draft.
    pub(super) fn draft_changed(&mut self, cx: &mut Context<Self>) {
        if self
            .nav
            .as_ref()
            .is_some_and(|nav| *self.composer.read(cx).value() != nav.matches[nav.index])
        {
            self.nav = None;
        }
        cx.notify();
    }

    pub(super) fn history_up(&mut self, _: &MoveUp, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.history_scope();
        self.sync_history_scope(scope);
        if self.nav.is_some() && self.active_nav(cx).is_none() {
            self.cancel_preview(window, cx);
        }
        let Some(scope) = scope else {
            return;
        };
        if self.composer.read(cx).is_composing() {
            return;
        }
        let next = match &mut self.nav {
            Some(nav) => {
                nav.index = (nav.index + 1).min(nav.matches.len() - 1);
                nav.matches[nav.index].clone()
            }
            None => {
                let editor = self.composer.read(cx);
                let cursor = editor.cursor();
                // Below the first row the arrow still moves the caret.
                let row = |at: usize| editor.range_to_bounds(&(at..at)).map(|bounds| bounds.top());
                if !editor.selected_range().is_empty() || row(cursor) != row(0) {
                    return;
                }
                let draft = editor.value().to_string();
                let mut seen = HashSet::new();
                let matches = self
                    .history_entries(scope, cx)
                    .map(|entry| entry.command.as_str())
                    .filter(|command| command.starts_with(&draft) && *command != draft)
                    .filter(|command| seen.insert(*command))
                    .take(RESULTS)
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                let Some(first) = matches.first().cloned() else {
                    return;
                };
                self.nav = Some(Nav {
                    scope: Some(scope),
                    draft,
                    matches,
                    index: 0,
                    cursor,
                });
                self.history_scroll.scroll_to_bottom();
                first
            }
        };
        cx.stop_propagation();
        self.close_menu(cx);
        self.reveal_preview();
        self.set_draft(&next, window, cx);
    }

    /// Lists show the newest command at the bottom.
    fn reveal_preview(&self) {
        if let Some(nav) = &self.nav {
            self.history_scroll
                .scroll_to_item(nav.matches.len() - 1 - nav.index);
        }
    }

    pub(super) fn history_down(
        &mut self,
        _: &MoveDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_nav(cx).is_none() {
            self.cancel_preview(window, cx);
            return;
        }
        let nav = self.nav.as_mut().unwrap();
        cx.stop_propagation();
        if nav.index == 0 {
            self.cancel_preview(window, cx);
            return;
        }
        nav.index -= 1;
        let next = nav.matches[nav.index].clone();
        self.reveal_preview();
        self.set_draft(&next, window, cx);
    }

    /// Put back the draft that was there before the preview.
    pub(super) fn cancel_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(nav) = self.nav.take()
            && *self.composer.read(cx).value() == nav.matches[nav.index]
        {
            self.set_draft(&nav.draft, window, cx);
            self.composer.update(cx, |editor, cx| {
                editor.set_selected_range(nav.cursor..nav.cursor, cx)
            });
        }
    }

    pub(super) fn history_cancel(
        &mut self,
        _: &Escape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.nav.is_some() {
            cx.stop_propagation();
            self.cancel_preview(window, cx);
        }
    }

    /// Moving the caret inside a previewed command keeps it.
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
                    pane.command_history.local =
                        imported_entries(commands, &pane.command_history.local_forgotten);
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
                        entries.retain(|entry| !history.remote_forgotten.contains(&entry.command));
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
                    this.command_history.remote_file =
                        imported_entries(commands, &this.command_history.remote_forgotten);
                    if !this.command_history.remote_pending {
                        this.command_history.remote_forgotten.clear();
                    }
                    this.refresh_search(cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn keep_preview(&mut self, cx: &mut Context<Self>) {
        let editor = self.composer.read(cx);
        if self.nav.as_ref().is_some_and(|nav| {
            let shown = &nav.matches[nav.index];
            *editor.value() == *shown && editor.cursor() != shown.len()
        }) {
            self.nav = None;
            cx.notify();
        }
    }

    /// The command offered after the caret, when it may be shown and taken.
    pub(super) fn ghost(&self, cx: &App) -> Option<String> {
        let editor = self.composer.read(cx);
        let settings = &Prefs::get(cx).settings;
        if !settings.autosuggestions
            || self.dismissed
            || editor.is_composing()
            || !editor.selected_range().is_empty()
            || editor.cursor() != editor.value().len()
            || self.menu_open() && !settings.completions_while_typing
        {
            return None;
        }
        self.suggestion(cx)
    }

    fn suggestion(&self, cx: &App) -> Option<String> {
        if self.nav.is_some() || self.search_open {
            return None;
        }
        let shell = self.terminal.shell_context();
        if shell.busy {
            return None;
        }
        let draft = self.composer.read(cx).value();
        let scope = Scope::at(&shell, self.terminal.is_ssh())?;
        if draft.is_empty() {
            return self.ai_suggestion();
        }
        if draft.trim().is_empty() {
            return None;
        }
        let cwd = shell.remote_cwd.as_deref().or(shell.cwd.as_deref());
        prefix_hint(self.history_entries(scope, cx), &draft, cwd).map(str::to_owned)
    }

    /// → at the end of the draft takes the suggestion, or keeps a preview.
    pub(super) fn accept_suggestion(
        &mut self,
        _: &MoveRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_nav(cx).is_some() {
            self.nav = None;
            cx.stop_propagation();
            cx.notify();
        } else if self.nav.is_some() {
            self.cancel_preview(window, cx);
        } else if let Some(command) = self.ghost(cx) {
            cx.stop_propagation();
            self.set_draft(&command, window, cx);
        }
    }

    /// ⌘→ and Ctrl+E take it as well.
    pub(super) fn accept_at_end(
        &mut self,
        _: &MoveEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(command) = self.ghost(cx) {
            cx.stop_propagation();
            self.set_draft(&command, window, cx);
        }
    }

    /// ⌥→ takes the suggestion's next word.
    pub(super) fn accept_word(
        &mut self,
        _: &MoveToNextWord,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = self.ghost(cx) else {
            return;
        };
        let typed = self.composer.read(cx).value().len();
        let end = super::composer::word_end(&command, typed);
        cx.stop_propagation();
        self.set_draft(&command[..end], window, cx);
    }

    pub(super) fn end_last_argument(&mut self, cx: &mut Context<Self>) {
        if self.last_argument.take().is_some() {
            self.composer
                .update(cx, |editor, _| editor.end_undo_group());
        }
    }

    pub(super) fn check_last_argument(&mut self, cx: &mut Context<Self>) {
        let editor = self.composer.read(cx);
        if self.last_argument.as_ref().is_some_and(|cycle| {
            editor.selected_range() != cycle.range || *editor.value() != cycle.draft
        }) {
            self.end_last_argument(cx);
        }
    }

    pub(super) fn yank_last_argument(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scope) = self.history_scope() else {
            return;
        };
        self.check_last_argument(cx);
        if self
            .last_argument
            .as_ref()
            .is_some_and(|cycle| cycle.scope != scope)
        {
            self.end_last_argument(cx);
        }
        self.close_menu(cx);
        if self.last_argument.is_none() {
            self.cancel_preview(window, cx);
            let arguments: Vec<_> = self
                .history_entries(scope, cx)
                .filter_map(|entry| last_argument(&entry.command).map(str::to_owned))
                .collect();
            if arguments.is_empty() {
                return;
            }
            // Finish the undo group before an editor action handles the next keystroke.
            let listener = cx.listener(|pane, event: &KeystrokeEvent, window, cx| {
                if pane.composer.focus_handle(cx).is_focused(window)
                    && !super::composer::last_argument_key(&event.keystroke)
                {
                    pane.end_last_argument(cx);
                }
            });
            let keys = cx.intercept_keystrokes(listener);
            let editor = self.composer.read(cx);
            self.last_argument = Some(LastArgument {
                scope,
                arguments,
                next: 0,
                _keys: keys,
                draft: editor.value().to_string(),
                range: editor.selected_range(),
            });
            self.composer
                .update(cx, |editor, _| editor.begin_undo_group());
        }
        let mut cycle = self.last_argument.take().unwrap();
        if let Some(argument) = cycle.arguments.get(cycle.next) {
            let range = cycle.range.start..cycle.range.start + argument.len();
            cycle.draft = self.replace_range(cycle.range, argument, window, cx);
            cycle.range = range.clone();
            cycle.next += 1;
            self.composer
                .update(cx, |editor, cx| editor.set_selected_range(range, cx));
        }
        self.last_argument = Some(cycle);
    }

    pub(super) fn search_shortcut(
        &mut self,
        _: &super::ComposerHistorySearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composer.read(cx).is_composing() || self.search.read(cx).is_composing() {
            return;
        }
        if self.search_open {
            let count = self.results(cx).len();
            self.search_index = (self.search_index + 1).min(count.saturating_sub(1));
            self.history_scroll
                .scroll_to_item(count.saturating_sub(self.search_index + 1));
            cx.notify();
        } else {
            self.end_last_argument(cx);
            self.open_search(window, cx);
        }
        cx.stop_propagation();
    }

    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.history_scope();
        let Some(scope) = scope else {
            return;
        };
        if self.composer.read(cx).is_composing() || !self.composer_ready() {
            return;
        }
        self.sync_history_scope(Some(scope));
        self.cancel_preview(window, cx);
        self.close_menu(cx);
        self.command_history.search_scope = Some(scope);
        self.search_open = true;
        self.search_index = 0;
        self.search.update(cx, |query, cx| {
            query.set_value("", window, cx);
        });
        self.search.focus_handle(cx).focus(window, cx);
        self.history_scroll.scroll_to_bottom();
        self.command_history.filter = SearchFilter::default();
        self.load_catalog(scope, cx);
        self.refresh_search(cx);
    }

    /// The other servers' history and this folder's repository, both read off
    /// the main thread.
    fn load_catalog(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.command_history.everywhere = None;
        self.command_history.project_root = None;
        let cwd = (scope == Scope::Local)
            .then(|| self.terminal.shell_context().cwd)
            .flatten();
        let read = cx.background_spawn(async move {
            let data = DataDir::from_env().ok()?;
            let root = cwd.and_then(|cwd| {
                let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
                rakit_core::projects::root_of(cwd.as_ref(), home.as_deref())?
                    .into_os_string()
                    .into_string()
                    .ok()
            });
            Some((stored_history::load_all(&data).unwrap_or_default(), root))
        });
        self.command_history._catalog = Some(cx.spawn(async move |this, cx| {
            let Some((everywhere, root)) = read.await else {
                return;
            };
            let _ = this.update(cx, |pane, cx| {
                pane.command_history.everywhere = Some(Arc::new(everywhere));
                pane.command_history.project_root = root;
                pane.refresh_search(cx);
            });
        }));
    }

    pub(super) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_search(cx);
        self.composer.focus_handle(cx).focus(window, cx);
    }

    pub(super) fn dismiss_search(&mut self, cx: &mut Context<Self>) {
        self.command_history.search_scope = None;
        self.command_history.search = None;
        self.command_history.everywhere = None;
        self.command_history._catalog = None;
        self.search_open = false;
        cx.notify();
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
                .map(|(host, history)| history.newest(host));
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
            .flat_map(|(host, shared)| {
                shared
                    .0
                    .iter()
                    .rev()
                    .filter(move |(found, owner, _)| found == host && *owner == self.history_owner)
                    .map(|(.., entry)| entry)
            })
            .chain(history.remote.iter().rev())
            .chain(history.remote_saved.iter().rev())
            .take(512)
            .map(compact)
            .collect()
    }

    fn refresh_search(&mut self, cx: &mut Context<Self>) {
        self.command_history.search = None;
        self.update_search(cx);
        cx.notify();
    }

    pub(super) fn update_search(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.active_search(cx) else {
            return;
        };
        let query = self.search.read(cx).value().to_string();
        let filter = self.command_history.filter.clone();
        if self
            .command_history
            .search
            .as_ref()
            .is_some_and(|search| search.query == query && search.filter == filter)
        {
            return;
        }
        let current = self.current_host(scope);
        // Entries of the pane's own scope, unless the filter looks elsewhere.
        let mut own = matches!(filter.hosts, Hosts::Current | Hosts::Every)
            || matches!(&filter.hosts, Hosts::Server(host) if Some(host) == current.as_ref())
            || filter.hosts == Hosts::Local && scope == Scope::Local;
        let entries: Vec<Entry> = if own {
            self.history_entries(scope, cx).cloned().collect()
        } else {
            Vec::new()
        };
        // A remote pane with no known host has only what is in memory.
        own = own && (scope == Scope::Local || current.is_some());
        let everywhere = self.command_history.everywhere.clone();
        let shell = self.terminal.shell_context();
        let filters = Filters {
            directory: filter
                .directory
                .then(|| shell.remote_cwd.clone().or(shell.cwd.clone()))
                .flatten(),
            project: filter
                .project
                .then(|| self.command_history.project_root.clone())
                .flatten(),
            outcome: filter.outcome,
            period: filter.period,
            sort: filter.sort,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let done = stop.clone();
        let session = match scope {
            Scope::Local => History::session_commands(cx, self.history_owner),
            Scope::Remote(_) => {
                let mut session: HashSet<String> = self
                    .command_history
                    .remote
                    .iter()
                    .map(|entry| entry.command.clone())
                    .collect();
                if let Some((host, history)) = self
                    .command_history
                    .remote_host
                    .as_ref()
                    .zip(cx.try_global::<HostHistory>())
                {
                    session.extend(history.session_commands(host, self.history_owner));
                }
                session
            }
        };
        let hosts = filter.hosts.clone();
        let searched = cx.background_spawn({
            let query = query.clone();
            async move {
                // Stored rows the pane's own list does not already hold.
                let other = |host: &Option<HistoryHost>| match &hosts {
                    Hosts::Current => false,
                    Hosts::Every => !(own && *host == current),
                    Hosts::Local => !own && host.is_none(),
                    Hosts::Server(wanted) => !own && host.as_ref() == Some(wanted),
                };
                let stored = everywhere.as_deref().map(Vec::as_slice).unwrap_or_default();
                let mut all: Vec<(Option<&HistoryHost>, &Entry)> = entries
                    .iter()
                    .map(|entry| (current.as_ref(), entry))
                    .collect();
                all.extend(
                    stored
                        .iter()
                        .rev()
                        .filter(|(host, _)| other(host))
                        .map(|(host, entry)| (host.as_ref(), entry)),
                );
                if hosts == Hosts::Every {
                    // Interleave the sources; a stable sort keeps undated lines in order.
                    all.sort_by_key(|(_, entry)| std::cmp::Reverse(entry.started_at));
                }
                let all = all
                    .into_iter()
                    .take_while(|_| !cancelled.load(Ordering::Acquire));
                history::query(all, &query, &filters, RESULTS, &session)
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let results = searched.await;
            if done.load(Ordering::Acquire) {
                return;
            }
            let _ = this.update(cx, |pane, cx| {
                if let Some(search) = pane.command_history.search.as_mut() {
                    search.results = Some(results);
                    cx.notify();
                }
            });
        });
        self.command_history.search = Some(Search {
            query,
            filter,
            results: None,
            _task: task,
            stop,
        });
        cx.notify();
    }

    /// The server of the pane's own history; `None` for this computer.
    fn current_host(&self, scope: Scope) -> Option<HistoryHost> {
        match scope {
            Scope::Local => None,
            Scope::Remote(_) => self.command_history.remote_host.clone(),
        }
    }

    /// Step one filter to its next value and search again.
    pub(super) fn step_filter(&mut self, chip: Chip, cx: &mut Context<Self>) {
        let Some(scope) = self.active_search(cx) else {
            return;
        };
        let current = self.current_host(scope);
        let history = &mut self.command_history;
        let filter = &mut history.filter;
        match chip {
            Chip::Directory => filter.directory = !filter.directory,
            Chip::Project => {
                filter.project = !filter.project && history.project_root.is_some();
            }
            Chip::Hosts => {
                let mut choices = vec![Hosts::Current, Hosts::Every];
                if matches!(scope, Scope::Remote(_)) {
                    choices.push(Hosts::Local);
                }
                let mut servers: Vec<HistoryHost> = Vec::new();
                for host in history
                    .everywhere
                    .iter()
                    .flat_map(|stored| stored.iter())
                    .filter_map(|(host, _)| host.as_ref())
                {
                    if Some(host) != current.as_ref() && !servers.contains(host) {
                        servers.push(host.clone());
                    }
                }
                choices.extend(servers.into_iter().map(Hosts::Server));
                let at = choices.iter().position(|choice| *choice == filter.hosts);
                filter.hosts = choices[at.map_or(0, |at| (at + 1) % choices.len())].clone();
            }
            Chip::Outcome => {
                filter.outcome = match filter.outcome {
                    Outcome::Any => Outcome::Succeeded,
                    Outcome::Succeeded => Outcome::Failed,
                    Outcome::Failed => Outcome::Any,
                }
            }
            Chip::Period => {
                filter.period = match filter.period {
                    Period::Any => Period::Hour,
                    Period::Hour => Period::Day,
                    Period::Day => Period::Week,
                    Period::Week => Period::Month,
                    Period::Month => Period::Any,
                }
            }
            Chip::Sort => {
                filter.sort = match filter.sort {
                    Sort::Match => Sort::Recent,
                    Sort::Recent => Sort::MostUsed,
                    Sort::MostUsed => Sort::Duration,
                    Sort::Duration => Sort::Match,
                }
            }
            Chip::Clear => *filter = SearchFilter::default(),
        }
        self.search_index = 0;
        self.history_scroll.scroll_to_bottom();
        self.update_search(cx);
        cx.notify();
    }

    fn results(&self, cx: &App) -> &[Found] {
        if self.active_search(cx).is_some()
            && let Some(search) = &self.command_history.search
            && search.query == *self.search.read(cx).value()
            && search.filter == self.command_history.filter
        {
            return search.results.as_deref().unwrap_or_default();
        }
        &[]
    }

    fn result_command(&self, index: usize, cx: &App) -> Option<&str> {
        self.results(cx)
            .get(index)
            .map(|found| found.command.as_str())
    }

    /// Whether ⌘Enter may run the highlighted result at once: not one that was
    /// only run on another computer.
    pub(super) fn selection_runs_here(&self, cx: &App) -> bool {
        let Some(scope) = self.active_search(cx) else {
            return false;
        };
        let results = self.results(cx);
        let index = self.search_index.min(results.len().saturating_sub(1));
        results
            .get(index)
            .is_some_and(|found| runs_on(scope, &found.host, &self.current_host(scope)))
    }

    /// The command highlighted in history, which ⌘S saves.
    pub fn search_selection(&self, cx: &App) -> Option<String> {
        if !self.search_open {
            return self
                .active_nav(cx)
                .map(|nav| nav.matches[nav.index].clone());
        }
        let results = self.results(cx);
        let index = self.search_index.min(results.len().checked_sub(1)?);
        self.result_command(index, cx).map(str::to_owned)
    }

    pub(super) fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.read(cx).is_composing() {
            return;
        }
        let last = self.results(cx).len().saturating_sub(1);
        if let Some(command) = self.result_command(index.min(last), cx).map(str::to_owned) {
            self.set_draft(&command, window, cx);
            self.close_search(window, cx);
        }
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
            || !storable(&run.command)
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

    fn history_rows(
        &self,
        commands: Vec<String>,
        found: &[Found],
        selected: usize,
        query: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let scope = self.history_scope();
        let current = scope.and_then(|scope| self.current_host(scope));
        let by_duration = self.search_open && self.command_history.filter.sort == Sort::Duration;
        let details = if found.is_empty() {
            scope
                .map(|scope| History::details(self.history_entries(scope, cx), &commands))
                .unwrap_or_else(|| vec![Entry::default(); commands.len()])
        } else {
            found.iter().map(|found| found.latest.clone()).collect()
        };
        let count = commands.len();
        let now = now_ms();
        let home = self.terminal.shell_context().catalog.home.clone();
        let font = Prefs::get(cx).terminal_font(cx);
        let rows = commands
            .into_iter()
            .zip(details)
            .enumerate()
            .rev()
            .map(|(index, (command, entry))| {
                let chosen = index == selected;
                let line = command.replace('\n', " ⏎ ");
                let marked = matched(&line, query);
                let failed = entry.exit_code.filter(|code| *code != 0);
                let when = entry
                    .started_at
                    .map(|started| ago(now.saturating_sub(started)));
                let folder =
                    entry
                        .cwd
                        .as_deref()
                        .map(|cwd| match cwd.strip_prefix(home.as_str()) {
                            Some(rest)
                                if !home.is_empty()
                                    && (rest.is_empty() || rest.starts_with('/')) =>
                            {
                                format!("~{rest}")
                            }
                            _ => cwd.to_owned(),
                        });
                let stats = found.get(index);
                let uses = stats
                    .filter(|found| found.uses > 1)
                    .map(|found| format!("×{}", found.uses));
                let longest = stats
                    .filter(|_| by_duration)
                    .and_then(|found| found.longest_ms)
                    .map(milliseconds);
                // Another computer's command is named, and can't be forgotten here.
                let elsewhere = stats
                    .filter(|found| {
                        !scope.is_some_and(|scope| runs_on(scope, &found.host, &current))
                    })
                    .map(|found| {
                        found
                            .host
                            .as_ref()
                            .map_or_else(|| t("Local").to_owned(), HistoryHost::label)
                    });
                // The row stays quiet; everything recorded is in its tooltip.
                let details = [
                    elsewhere.clone(),
                    entry.cwd.clone(),
                    entry.exit_code.map(|code| format!("Exit {code}")),
                    entry.duration_ms.map(milliseconds),
                    stats.map(|found| tf("Used {0} times", &[&found.uses.to_string()])),
                    when.clone(),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
                let forgotten = command.clone();
                let saved = command.clone();
                // The newest command sits at the bottom even in a short list.
                let top = index + 1 == count;
                let meta =
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(10.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .group_hover("history-row", |meta| meta.invisible())
                        .children(elsewhere.clone().map(|host| {
                            div().flex_none().text_color(rgb(theme.accent)).child(host)
                        }))
                        .children(uses.map(|uses| div().flex_none().child(uses)))
                        .children(longest.map(|longest| div().flex_none().child(longest)))
                        .children(folder.map(|folder| div().min_w_0().truncate().child(folder)))
                        .children(failed.map(|code| {
                            div()
                                .flex_none()
                                .text_color(rgb(theme.error))
                                .child(format!("Exit {code}"))
                        }))
                        .children(when.map(|when| div().flex_none().child(when)));
                // The actions take the details' place while the row is hovered.
                let actions = div()
                    .absolute()
                    .right_0()
                    .flex()
                    .invisible()
                    .group_hover("history-row", |actions| actions.visible())
                    .child(
                        icon_button(("history-save", index), "save", t("Save command"), theme)
                            .size(px(24.))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if this.search_open {
                                    if this.result_command(index, cx) != Some(saved.as_str()) {
                                        return;
                                    }
                                    this.search_index = index;
                                } else if let Some(nav) = &mut this.nav {
                                    nav.index = index.min(nav.matches.len() - 1);
                                }
                                window.dispatch_action(Box::new(crate::workspace::SaveCommand), cx);
                            })),
                    )
                    .children(elsewhere.is_none().then(|| {
                        icon_button(
                            ("history-forget", index),
                            "x",
                            t("Remove from history"),
                            theme,
                        )
                        .size(px(24.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.forget(forgotten.clone(), cx)
                        }))
                    }));
                crate::ui::list_row(("history-row", index), chosen, theme)
                    .group("history-row")
                    .relative()
                    .h(px(30.))
                    .gap(px(16.))
                    .px(px(10.))
                    .when(top, |row| row.mt_auto())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.search_open {
                            if this.result_command(index, cx) == Some(command.as_str()) {
                                this.choose(index, window, cx);
                            }
                        } else if let Some(mut nav) = this.nav.take() {
                            nav.index = index.min(nav.matches.len() - 1);
                            let command = nav.matches[nav.index].clone();
                            this.set_draft(&command, window, cx);
                        }
                    }))
                    .when(!details.is_empty(), |row| {
                        row.tooltip(move |window, cx| {
                            crate::ui::tooltip(details.clone()).build(window, cx)
                        })
                    })
                    .children(chosen.then(|| {
                        div()
                            .absolute()
                            .left_0()
                            .top(px(8.))
                            .bottom(px(8.))
                            .w(px(2.))
                            .rounded_full()
                            .bg(rgb(theme.accent))
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(font.clone())
                            .when(chosen, |text| text.text_color(rgb(theme.heading)))
                            .child(StyledText::new(line).with_highlights(marked)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .max_w(relative(0.5))
                            .min_w(px(52.))
                            .child(meta),
                    )
                    .child(div().absolute().right(px(6.)).top(px(3.)).child(actions))
            })
            .collect::<Vec<_>>();
        div()
            .id("history-list")
            .flex()
            .flex_col()
            .gap(px(1.))
            .flex_1()
            .min_h_0()
            .p(px(4.))
            .overflow_y_scroll()
            .track_scroll(&self.history_scroll)
            .children(rows)
    }

    /// The filters of the search, each a button that steps to its next value.
    fn filter_row(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let history = &self.command_history;
        let filter = &history.filter;
        let hosts = match &filter.hosts {
            Hosts::Current => t("This host").to_owned(),
            Hosts::Every => t("All hosts").to_owned(),
            Hosts::Local => t("Local").to_owned(),
            Hosts::Server(host) => host.label(),
        };
        let outcome = match filter.outcome {
            Outcome::Any => t("Any status"),
            Outcome::Succeeded => t("Succeeded"),
            Outcome::Failed => t("Failed"),
        };
        let period = match filter.period {
            Period::Any => t("Any time"),
            Period::Hour => t("Last hour"),
            Period::Day => t("Last 24 hours"),
            Period::Week => t("Last 7 days"),
            Period::Month => t("Last 30 days"),
        };
        let sort = match filter.sort {
            Sort::Match => t("Best match"),
            Sort::Recent => t("Recent"),
            Sort::MostUsed => t("Most used"),
            Sort::Duration => t("Longest"),
        };
        let chips = Chip::EVERY
            .into_iter()
            .filter(|chip| *chip != Chip::Clear || filter.active())
            .map(|chip| {
                let (id, label, on, enabled, hint) = match chip {
                    Chip::Directory => (
                        "filter-directory",
                        t("This folder").to_owned(),
                        filter.directory,
                        true,
                        t("Only commands run in the current folder"),
                    ),
                    Chip::Project => (
                        "filter-project",
                        t("This project").to_owned(),
                        filter.project,
                        history.project_root.is_some(),
                        t("Only commands run in the current Git repository"),
                    ),
                    Chip::Hosts => (
                        "filter-hosts",
                        hosts.clone(),
                        filter.hosts != Hosts::Current,
                        true,
                        t("Choose the host"),
                    ),
                    Chip::Outcome => (
                        "filter-outcome",
                        outcome.to_owned(),
                        filter.outcome != Outcome::Any,
                        true,
                        t("Filter by exit status"),
                    ),
                    Chip::Period => (
                        "filter-period",
                        period.to_owned(),
                        filter.period != Period::Any,
                        true,
                        t("Filter by time"),
                    ),
                    Chip::Sort => (
                        "filter-sort",
                        format!("↕ {sort}"),
                        filter.sort != Sort::Match,
                        true,
                        t("Sort order"),
                    ),
                    Chip::Clear => (
                        "filter-clear",
                        t("Clear filters").to_owned(),
                        false,
                        true,
                        t("Show all history again"),
                    ),
                };
                let tooltip = format!("{hint} (Alt+{})", chip.key().to_uppercase());
                crate::ui::chip(id, label, on, enabled, theme)
                    .debug_selector(move || id.into())
                    .tooltip(move |window, cx| {
                        crate::ui::tooltip(tooltip.clone()).build(window, cx)
                    })
                    .when(enabled, |button| {
                        button.on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.step_filter(chip, cx);
                            this.search.focus_handle(cx).focus(window, cx);
                        }))
                    })
            });
        div()
            .flex_none()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .px(px(8.))
            .py(px(5.))
            .border_t_1()
            .border_color(rgb(theme.line))
            .children(chips)
    }

    /// RaKit's history panels: by prefix on ↑, searchable on Ctrl+R.
    pub(super) fn render_history(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let height = window.viewport_size().height;
        let theme = Prefs::get(cx).theme;
        let panel = crate::ui::popup(theme).absolute().bottom_0();
        let footer = || {
            div()
                .flex_none()
                .flex()
                .items_center()
                .px(px(10.))
                .border_t_1()
                .border_color(rgb(theme.line))
        };
        let hint = |key: &'static str, label: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .child(crate::ui::keycap(key, theme).text_size(ui_text(10.)))
                .child(label)
        };
        let panel = if let Some(nav) = self.nav.as_ref() {
            panel
                .left_0()
                .right_0()
                .max_h(px(260.).min(height * 0.35))
                .child(self.history_rows(
                    nav.matches.clone(),
                    &[],
                    nav.index,
                    &nav.draft,
                    theme,
                    cx,
                ))
                .child(
                    footer()
                        .gap(px(12.))
                        .py(px(5.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(div().flex_1().child(t("History")))
                        .child(hint("↑↓", t("Navigate")))
                        .child(hint("Esc", t("Close")))
                        .child(
                            icon_button("history-dismiss", "x", t("Dismiss suggestions"), theme)
                                .size(px(20.))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.history_cancel(&Escape, window, cx)
                                })),
                        ),
                )
        } else if self.search_open {
            let results = self.results(cx).to_vec();
            let filtered = self.command_history.filter.active();
            let chips = self.filter_row(theme, cx);
            let count = results.len();
            let selected = self.search_index.min(count.saturating_sub(1));
            let query = self.search.read(cx).value();
            let step = move |this: &mut Self, index: usize, cx: &mut Context<Self>| {
                this.search_index = index;
                this.history_scroll
                    .scroll_to_item(count.saturating_sub(index + 1));
                cx.stop_propagation();
                cx.notify();
            };
            panel
                .left_0()
                .w(self.history_width)
                .max_w_full()
                .max_h(px(340.).min(height * 0.6))
                // Older results sit higher up.
                .key_context("TerminalComposer HistorySearch")
                .capture_action(cx.listener(Self::search_shortcut))
                .capture_action(cx.listener(move |this, _: &MoveUp, _, cx| {
                    step(this, (selected + 1).min(count.saturating_sub(1)), cx)
                }))
                .capture_action(cx.listener(move |this, _: &MoveDown, _, cx| {
                    step(this, selected.saturating_sub(1), cx)
                }))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.close_search(window, cx);
                }))
                // Tab stays in the field.
                .capture_action(|_: &IndentInline, _, cx| cx.stop_propagation())
                .capture_action(|_: &OutdentInline, _, cx| cx.stop_propagation())
                .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    if key.modifiers.alt
                        && !key.modifiers.control
                        && !key.modifiers.platform
                        && !this.search.read(cx).is_composing()
                        && let Some(chip) =
                            Chip::EVERY.into_iter().find(|chip| chip.key() == key.key)
                    {
                        cx.stop_propagation();
                        this.step_filter(chip, cx);
                        return;
                    }
                    if !key.modifiers.control
                        || key.modifiers.platform
                        || key.modifiers.alt
                        || this.search.read(cx).is_composing()
                    {
                        return;
                    }
                    match key.key.as_str() {
                        "p" => step(this, (selected + 1).min(count.saturating_sub(1)), cx),
                        "n" => step(this, selected.saturating_sub(1), cx),
                        "c" => {
                            cx.stop_propagation();
                            this.close_search(window, cx);
                        }
                        _ => {}
                    }
                }))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.dismiss_search(cx)))
                // Its right edge resizes the panel.
                .child(
                    resize_handle(
                        "history-resize",
                        Axis::Horizontal,
                        HandleLine::End,
                        false,
                        theme,
                    )
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .on_drag(HistoryResize(cx.entity_id()), |_, _, _, cx| {
                        cx.new(|_| gpui::Empty)
                    }),
                )
                .child(if results.is_empty() {
                    div()
                        .p(px(10.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(
                            if self
                                .command_history
                                .search
                                .as_ref()
                                .is_some_and(|search| search.results.is_none())
                            {
                                t("Searching command history…")
                            } else if filtered {
                                t("No command matches these filters.")
                            } else {
                                t("No matching command history.")
                            },
                        )
                        .into_any_element()
                } else {
                    let commands = results.iter().map(|found| found.command.clone()).collect();
                    self.history_rows(commands, &results, selected, &query, theme, cx)
                        .into_any_element()
                })
                .child(chips)
                .child(
                    footer()
                        .gap(px(8.))
                        .py(px(6.))
                        .child(icon("search", 14., theme.muted))
                        .child(
                            div()
                                .flex_1()
                                .mx(px(-10.))
                                .font_family(Prefs::get(cx).terminal_font(cx))
                                .child(
                                    Input::new(&self.search)
                                        .appearance(false)
                                        .aria_label(t("Search command history")),
                                ),
                        )
                        .child(
                            icon_button("history-close", "x", t("Dismiss suggestions"), theme)
                                .size(px(24.))
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.close_search(window, cx)
                                    }),
                                ),
                        ),
                )
        } else {
            return None;
        };
        // A zero-height anchor above the composer; the panel grows upwards over the output.
        // Keep history above a prompt near the bottom, or below one near the top.
        let bottom = if self.shell_mode() && self.caret_cell.0 >= usize::from(self.size.rows) / 2 {
            self.inline_height + super::PAD
        } else {
            px(2.)
        };
        let inset = px(crate::ui::COMPOSER_MARGIN);
        let anchor = div()
            .absolute()
            .bottom(bottom)
            .left(inset)
            .right(inset)
            .h_0()
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<HistoryResize>, _, cx| {
                    if event.drag(cx).0 == cx.entity_id() {
                        this.history_width =
                            (event.event.position.x - event.bounds.left()).max(px(280.));
                        cx.notify();
                    }
                }),
            )
            .child(panel.rise_in("history-panel"));
        Some(
            div()
                .relative()
                .flex_none()
                .h_0()
                .child(anchor)
                .into_any_element(),
        )
    }
}

/// Dragging the search panel's edge, for the pane that owns it.
struct HistoryResize(EntityId);

/// Mark fuzzy hits by character index, then convert to GPUI's byte ranges.
fn matched(line: &str, query: &str) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let terms = query.split_whitespace().collect::<Vec<_>>();
    let Some((_, indices)) = crate::history::fuzzy(line, &terms) else {
        return Vec::new();
    };
    let bold = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    };
    line.char_indices()
        .enumerate()
        .filter(|(index, _)| indices.binary_search(index).is_ok())
        .map(|(_, (byte, c))| (byte..byte + c.len_utf8(), bold))
        .collect()
}

/// Whether a command recorded on `found` belongs to the computer the pane is on.
/// A server whose name is not known yet is not this one.
fn runs_on(scope: Scope, found: &Option<HistoryHost>, current: &Option<HistoryHost>) -> bool {
    found == current && (matches!(scope, Scope::Local) || current.is_some())
}

#[cfg(test)]
mod scope_tests {
    use super::{ComposerHistory, Entry, Scope, ShellContext, last_argument};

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
            super::prefix_hint(entries.iter(), "git st", None),
            Some("git status")
        );
        assert_eq!(super::prefix_hint(entries.iter(), "git stats", None), None);
        assert_eq!(super::prefix_hint(entries.iter(), "git status", None), None);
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
        let commands: Vec<_> = history.newest(&a).map(|entry| &entry.command).collect();
        assert_eq!(commands, ["two", "one"]);
        assert_eq!(history.session_commands(&a, first), ["one".into()].into());
        history.remove(&a, "one");
        assert_eq!(history.newest(&a).count(), 1);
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
