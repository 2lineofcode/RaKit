//! Git Tools for the active pane's working tree.

mod actions;
mod commit;
mod conflict_view;
pub(crate) mod date;
mod diff_rows;
mod diff_view;
mod graph;
mod history_view;
mod queries;
mod requests;
mod selection;
mod send;
mod view;

use crate::agent_send::Host;
use crate::dropdown::{self, Dropdown};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use rakit_core::i18n::t;
use rakit_terminal::{
    RemoteTarget,
    git::{self, branches::Branch, history, pulls},
};
use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

actions!(git_tools, [CommitChanges]);

pub const COMMIT_KEY_CONTEXT: &str = "GitCommitMessage";
const PULL_STATES: [(&str, &str); 4] = [
    ("open", "Open"),
    ("closed", "Closed"),
    ("merged", "Merged"),
    ("all", "All"),
];

pub use send::SharedReview;

pub enum Event {
    Worktree(std::path::PathBuf, Option<String>),
    RemoveWorktree(git::branches::Worktree),
    Close,
    Updated,
    /// Text for the CLI agent's input; `review` marks the pending comments.
    SendToAgent {
        host: Host,
        text: String,
        review: bool,
    },
}

impl EventEmitter<Event> for GitPanel {}

/// Directory and prompt revision; a finished command triggers a refresh.
pub type Target = Option<(String, u64)>;

#[derive(Clone, PartialEq)]
enum SessionTarget {
    Local(Target),
    Remote(Option<RemoteTarget>),
}

impl SessionTarget {
    fn cwd(&self) -> Option<&str> {
        match self {
            Self::Local(target) => target.as_ref().map(|(cwd, _)| cwd.as_str()),
            Self::Remote(target) => target.as_ref().map(RemoteTarget::cwd),
        }
    }

    fn repository(&self) -> Option<git::Repository<'_>> {
        match self {
            Self::Local(Some((cwd, _))) => Some(git::Repository::Local(cwd)),
            Self::Remote(Some(target)) => Some(git::Repository::Remote(target)),
            _ => None,
        }
    }

    fn is_remote(&self) -> bool {
        matches!(self, Self::Remote(_))
    }

    fn same_worktree(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Local(_), Self::Local(_)) => self.cwd() == other.cwd(),
            (Self::Remote(Some(before)), Self::Remote(Some(after))) => before.same_directory(after),
            _ => self == other,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Changes,
    History,
    Branches,
    Stashes,
    Pulls,
}

impl Tab {
    const ALL: [(Self, &'static str); 5] = [
        (Self::Changes, "Changes"),
        (Self::History, "History"),
        (Self::Branches, "Branches"),
        (Self::Stashes, "Stashes"),
        (Self::Pulls, "Pull Requests"),
    ];

    fn index(self) -> usize {
        self as usize
    }
}

/// What the file list under a commit, stash, or pull request belongs to.
#[derive(Clone, PartialEq)]
enum Source {
    Change { path: String, group: String },
    Commit(String),
    Stash(String),
    Pull(u32),
}

enum Loaded {
    Changes(Vec<git::Change>),
    History(history::Page),
    Branches(Vec<Branch>),
    Stashes(history::Page),
    Pulls(String, Vec<pulls::Pull>),
}

/// A commit as the list and its menu need it.
#[derive(Clone)]
struct Picked {
    hash: String,
    subject: String,
    author: String,
    timestamp: i64,
    refs: Vec<String>,
    stash: bool,
}

/// A menu opened at a pointer position.
enum Menu {
    Files(Point<Pixels>),
    Commit(Point<Pixels>, Picked),
    Branch(Point<Pixels>, Branch),
}

/// What a typed name or message is for.
#[derive(Clone)]
enum Ask {
    Worktrees(Vec<git::branches::Worktree>),
    Worktree,
    LaunchAgent(String),
    Commit(&'static str, String, &'static str),
    Branch(&'static str, Branch),
    Comment(send::Place),
}

struct Opened {
    source: Source,
    /// File paths, or nothing while only a diff is shown.
    files: Vec<(String, String)>,
}

pub struct GitPanel {
    target: SessionTarget,
    branch: String,
    tab: Tab,
    data: Option<Loaded>,
    opened: Option<Opened>,
    /// Pull request patches, keyed by file.
    patches: Vec<Option<String>>,
    lines: Arc<Vec<SharedString>>,
    error: Option<String>,
    loading: bool,
    busy: bool,
    stop: Arc<AtomicBool>,
    write_stop: Arc<AtomicBool>,
    message: Entity<TextareaState>,
    commit_ai: Option<tokio::task::AbortHandle>,
    _message: Subscription,
    search: Entity<InputState>,
    _search: Subscription,
    pull_filter: Entity<Dropdown>,
    _filters: [Subscription; 1],
    /// The diff on show, side by side; none for a plain file.
    diff: Arc<diff_view::Doc>,
    diff_y: Pixels,
    diff_height: std::rc::Rc<std::cell::Cell<Pixels>>,
    /// The change chosen with the arrows, until the diff is scrolled.
    diff_change: Option<usize>,
    syntax: Arc<diff_view::Syntax>,
    /// Dropping it cancels the coloring of an older diff.
    syntax_job: Option<gpui::Task<()>>,
    /// The diff text on show, for staging one of its hunks.
    patch: Arc<str>,
    /// The rows reach the end of the file.
    whole: bool,
    reveal_job: Option<gpui::Task<()>>,
    /// Where to scroll back to once this change is read again: path, group, offset.
    keep_scroll: Option<(String, String, Pixels)>,
    /// When the dialog appeared, and when it began to leave.
    opened_at: std::time::Instant,
    closing_at: Option<std::time::Instant>,
    close_job: Option<gpui::Task<()>>,
    tab_slide: crate::ui::Slide,
    /// A scroll of the diff under way: from, to and since when.
    diff_glide: Option<(Pixels, Pixels, std::time::Instant)>,
    diff_x: Pixels,
    diff_width: std::rc::Rc<std::cell::Cell<Pixels>>,
    rows: Arc<Option<Vec<diff_rows::Row>>>,
    focus: FocusHandle,
    commits_focus: FocusHandle,
    catalog_focus: FocusHandle,
    commit_selection: selection::Selection,
    branch_selection: selection::Selection,
    comparison: Option<(String, String)>,
    tree: bool,
    /// Collapsed groups and `group/folder` rows of the changes list.
    collapsed: HashSet<String>,
    widths: [Option<Pixels>; Tab::ALL.len()],
    branch_commits_width: Option<Pixels>,
    /// Divider, pointer offset and the width to restore on Escape.
    resizing: Option<(bool, Pixels, Option<Pixels>)>,
    list_scroll: ScrollHandle,
    branch_scroll: ScrollHandle,
    /// Chosen rows of the changes list, as `(path, group)`.
    marked: Vec<(String, String)>,
    hovered_change: Option<(String, String)>,
    /// The row a Shift+click ranges from.
    anchor: Option<(String, String)>,
    menu: Option<Menu>,
    ask: Option<(Ask, &'static str)>,
    answer: Entity<InputState>,
    rewrite_message: Entity<TextareaState>,
    _rewrite_message: Subscription,
    action_focus: FocusHandle,
    window: AnyWindowHandle,
    _answer: Subscription,
    searching: Option<Task<()>>,
    /// The commit whose message and files are on the right.
    picked: Option<Picked>,
    message_text: String,
    /// The branch whose history is shown, and that history.
    tip: Option<Branch>,
    tip_history: Option<history::Page>,
    pull_state: &'static str,
    pull: Option<pulls::Pull>,
    /// The file of a commit whose diff is open.
    file: Option<usize>,
    /// The last commit action, to offer stashing when local changes refused it.
    stash_retry: Option<(&'static str, String, &'static str, String)>,
    stash_message: Entity<InputState>,
    stash_reapply: bool,
    _stash_message: Subscription,
    /// Where the CLI agent that would take context runs, when there is one.
    pub agent: Option<Host>,
    pub review: SharedReview,
    /// Conflicted files that were opened, with their drafts.
    resolvers: Vec<conflict_view::Resolver>,
    /// What the last resolution did.
    notice: Option<String>,
    /// Pointer offset while the resolver's divider is dragged.
    conflict_resizing: Option<Pixels>,
    /// The question about leaving unsaved drafts is open.
    leaving: bool,
}

impl Drop for GitPanel {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.write_stop.store(true, Ordering::Release);
        self.cancel_commit_ai();
    }
}

fn commit_message_valid(message: &str) -> bool {
    message.len() <= 8192
        && !message
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
}

fn commit_ai_context(files: &[git::Change]) -> String {
    let staged = files.iter().any(|file| file.group == "staged");
    let changes = files
        .iter()
        .filter(|file| !staged || file.group == "staged")
        .take(32)
        .map(|file| {
            let path: String = file.path.chars().take(240).collect();
            (file.status.as_str(), path)
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "scope": if staged { "staged" } else { "working tree" },
        "changes": changes,
    })
    .to_string()
}

fn commit_ai_subject(answer: rakit_terminal::ai::Answer) -> Result<String, &'static str> {
    let subject = answer.text.trim();
    if answer.truncated
        || subject.chars().count() > 160
        || subject.contains(['\n', '\r', '\t', '`'])
        || git::commit::validate_message(subject).is_err()
    {
        return Err("AI did not return a valid commit message.");
    }
    Ok(subject.to_owned())
}

fn diff_lines(text: &str) -> Arc<Vec<SharedString>> {
    Arc::new(
        text.lines()
            .take(20_000)
            .map(|line| SharedString::from(line.replace('\t', "    ")))
            .collect(),
    )
}

/// `status NUL path NUL …`, as Git prints it with `--name-status -z`.
fn file_list(text: &str) -> Result<Vec<(String, String)>, String> {
    Ok(git::history::parse_files(text)?
        .into_iter()
        .map(|file| (file.status, file.path))
        .collect())
}

impl GitPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder(t("Commit message"))
        });
        let message_events = cx.subscribe(&message, |panel, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                panel.cancel_commit_ai();
                cx.notify();
            }
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Search Git history…")));
        let events = cx.subscribe(&search, |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter {
                secondary: false,
                shift: false,
            } => this.search_now(cx),
            InputEvent::Change => this.search_later(cx),
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
            _ => {}
        });
        let pull_filter = cx.new(|cx| {
            let options = PULL_STATES.map(|(_, label)| label).to_vec();
            Dropdown::new(options, "Pull request status", 96., cx)
        });
        let filters = [
            cx.subscribe(&pull_filter, |panel, _, picked: &dropdown::Picked, cx| {
                panel.set_pull_state(PULL_STATES[picked.0].0, cx);
            }),
        ];
        let answer = cx.new(|cx| InputState::new(window, cx));
        let answered = cx.subscribe_in(
            &answer,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. }
                    if !matches!(this.ask, Some((Ask::Commit("rebase", ..), _))) =>
                {
                    this.answer(window, cx)
                }
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        let stash_message =
            cx.new(|cx| InputState::new(window, cx).placeholder(t("Optional stash message")));
        let stash_message_changed = cx.subscribe(&stash_message, |_, _, _: &InputEvent, cx| {
            cx.notify();
        });
        let rewrite_message = cx.new(|cx| TextareaState::new(window, cx));
        let rewrite_message_changed = cx.subscribe(&rewrite_message, |_, _, _: &InputEvent, cx| {
            cx.notify();
        });
        Self {
            target: SessionTarget::Local(None),
            branch: String::new(),
            tab: Tab::Changes,
            data: None,
            opened: None,
            patches: Vec::new(),
            lines: Arc::default(),
            error: None,
            loading: false,
            busy: false,
            stop: Arc::default(),
            write_stop: Arc::default(),
            message,
            _message: message_events,
            commit_ai: None,
            search,
            _search: events,
            pull_filter,
            _filters: filters,
            diff: Arc::default(),
            diff_y: px(0.),
            diff_height: Default::default(),
            diff_change: None,
            syntax: Arc::default(),
            syntax_job: None,
            patch: "".into(),
            whole: false,
            reveal_job: None,
            keep_scroll: None,
            opened_at: cx.background_executor().now(),
            closing_at: None,
            close_job: None,
            tab_slide: Default::default(),
            diff_glide: None,
            diff_x: px(0.),
            diff_width: Default::default(),
            rows: Arc::default(),
            focus: {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                focus
            },
            commits_focus: cx.focus_handle().tab_stop(true),
            catalog_focus: cx.focus_handle().tab_stop(true),
            commit_selection: Default::default(),
            branch_selection: Default::default(),
            comparison: None,
            tree: true,
            collapsed: HashSet::from(["staged".to_owned()]),
            widths: [None; Tab::ALL.len()],
            branch_commits_width: None,
            resizing: None,
            list_scroll: ScrollHandle::new(),
            branch_scroll: ScrollHandle::new(),
            marked: Vec::new(),
            hovered_change: None,
            anchor: None,
            menu: None,
            ask: None,
            answer,
            rewrite_message,
            _rewrite_message: rewrite_message_changed,
            action_focus: cx.focus_handle(),
            window: window.window_handle(),
            _answer: answered,
            searching: None,
            picked: None,
            message_text: String::new(),
            tip: None,
            tip_history: None,
            stash_retry: None,
            stash_message,
            stash_reapply: true,
            _stash_message: stash_message_changed,
            pull_state: "open",
            pull: None,
            file: None,
            agent: None,
            review: Default::default(),
            resolvers: Vec::new(),
            notice: None,
            conflict_resizing: None,
            leaving: false,
        }
    }

    pub(crate) fn saved_view(&self) -> crate::workspace::state::Git {
        crate::workspace::state::Git {
            open: true,
            tab: self.tab.index(),
            tree: self.tree,
            widths: self.widths.map(|width| width.map(f32::from)),
        }
    }

    pub(crate) fn restore_view(&mut self, saved: &crate::workspace::state::Git) {
        self.tab = Tab::ALL
            .get(saved.tab)
            .map_or(Tab::Changes, |(tab, _)| *tab);
        self.tree = saved.tree;
        self.widths = saved
            .widths
            .map(|width| width.map(|width| px(width.clamp(160., 1000.))));
    }

    pub fn set_target(&mut self, target: Target, cx: &mut Context<Self>) {
        self.set_session_target(SessionTarget::Local(target), cx);
    }

    pub fn set_remote_target(&mut self, target: Option<RemoteTarget>, cx: &mut Context<Self>) {
        self.set_session_target(SessionTarget::Remote(target), cx);
    }

    fn set_session_target(&mut self, target: SessionTarget, cx: &mut Context<Self>) {
        if self.target == target {
            return;
        }
        if !self.target.same_worktree(&target) {
            self.write_stop.store(true, Ordering::Release);
            self.write_stop = Arc::default();
            self.busy = false;
            self.branch.clear();
            self.data = None;
            self.close_detail();
            self.searching = None;
            self.resizing = None;
            self.tip = None;
            self.tip_history = None;
            self.marked.clear();
            self.anchor = None;
            self.commit_selection = Default::default();
            self.branch_selection = Default::default();
            self.menu = None;
            self.ask = None;
            self.stash_retry = None;
            self.notice = None;
            self.list_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.target = target;
        self.refresh(cx);
    }

    fn select_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        let placeholder = match tab {
            Tab::Stashes => "Search stashes…",
            Tab::Branches => t("Search branches…"),
            Tab::Pulls => t("Search pull requests…"),
            _ => t("Search Git history…"),
        };
        self.search.update(cx, |search, cx| {
            search.set_value("", window, cx);
            search.set_placeholder(placeholder, window, cx);
        });
        self.searching = None;
        self.resizing = None;
        self.menu = None;
        self.ask = None;
        self.stash_retry = None;
        self.tip = None;
        self.tip_history = None;
        self.marked.clear();
        self.anchor = None;
        self.commit_selection = Default::default();
        self.branch_selection = Default::default();
        self.tab = tab;
        self.data = None;
        self.list_scroll.set_offset(point(px(0.), px(0.)));
        self.close_detail();
        self.refresh(cx);
    }

    pub(crate) fn is_closing(&self) -> bool {
        self.closing_at.is_some()
    }

    /// Fade the dialog out, then ask the workspace to drop it.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        if self.is_closing() || self.leaving {
            return;
        }
        if self.has_unsaved_resolution() {
            self.ask_to_leave(cx);
            return;
        }
        self.leave(cx);
    }

    /// Closing would drop resolutions that were never written.
    fn ask_to_leave(&mut self, cx: &mut Context<Self>) {
        self.leaving = true;
        let window = self.window;
        // The window is busy while this update runs.
        cx.spawn(async move |this, cx| {
            let answer = window.update(cx, |_, window, cx| {
                crate::ui::confirm_destructive(
                    window,
                    t("Discard unsaved conflict resolutions?"),
                    t("Results that were not saved will be lost."),
                    t("Discard changes"),
                    cx,
                )
            });
            let discard = match answer {
                Ok(answer) => answer.await,
                Err(_) => false,
            };
            let _ = this.update(cx, |panel, cx| {
                panel.leaving = false;
                if discard {
                    panel.leave(cx);
                }
            });
        })
        .detach();
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        if cx.reduce_motion() {
            cx.emit(Event::Close);
            return;
        }
        self.closing_at = Some(cx.background_executor().now());
        let wait = cx.background_executor().timer(view::LEAVE);
        self.close_job = Some(cx.spawn(async move |this, cx| {
            wait.await;
            let _ = this.update(cx, |_, cx| cx.emit(Event::Close));
        }));
        cx.notify();
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((branch_divider, _, before)) = self.resizing.take() {
            if branch_divider {
                self.branch_commits_width = before;
            } else {
                self.widths[self.tab.index()] = before;
            }
        } else if self.leave_editor(window, cx) {
            return;
        } else if self.menu.take().is_some() {
            // The list still has focus.
        } else if self.ask.is_some() {
            self.dismiss_action(window, cx);
        } else {
            let collapsed = if self.catalog_focus.is_focused(window) {
                self.branch_selection.collapse()
            } else {
                self.commit_selection.collapse()
            };
            if !collapsed {
                self.close(cx);
                return;
            }
        }
        cx.notify();
    }

    fn dismiss_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some((ask, _)) = self.ask.take() {
            if matches!(ask, Ask::Worktrees(_)) {
                self.stop.store(true, Ordering::Release);
                self.loading = false;
                self.error = None;
                if self.data.is_none() {
                    self.refresh(cx);
                }
            }
            if matches!(ask, Ask::Commit(..)) {
                self.stash_retry = None;
                self.error = None;
            }
            self.focus_after_ask(&ask, window, cx);
            cx.notify();
        }
    }

    fn offers_stash(&self) -> bool {
        self.stash_retry.is_some()
            && self.error.as_deref() == Some("Commit or stash changes before changing revisions.")
    }

    fn focus_after_ask(&self, ask: &Ask, window: &mut Window, cx: &mut Context<Self>) {
        match ask {
            Ask::Branch(..) => &self.catalog_focus,
            Ask::Commit(..) => &self.commits_focus,
            Ask::Comment(..) | Ask::Worktrees(_) | Ask::Worktree | Ask::LaunchAgent(_) => {
                &self.focus
            }
        }
        .focus(window, cx);
    }

    fn close_detail(&mut self) {
        self.comparison = None;
        self.opened = None;
        self.patches = Vec::new();
        self.lines = Arc::default();
        self.rows = Arc::default();
        self.syntax = Arc::default();
        self.syntax_job = None;
        self.reveal_job = None;
        self.patch = "".into();
        self.picked = None;
        self.message_text = String::new();
        self.pull = None;
        self.file = None;
    }

    fn show_diff(&mut self, text: &str, cx: &mut Context<Self>) {
        self.lines = diff_lines(text);
        let rows = diff_rows::rows(text);
        self.diff_x = px(0.);
        self.diff_y = match (self.keep_scroll.take(), &self.opened) {
            (
                Some((path, group, y)),
                Some(Opened {
                    source:
                        Source::Change {
                            path: open,
                            group: shown,
                        },
                    ..
                }),
            ) if path == *open && group == *shown => y,
            _ => px(0.),
        };
        self.diff_glide = None;
        self.patch = text.into();
        self.whole = false;
        self.reveal_job = None;
        self.diff_change = None;
        self.diff_width = Default::default();
        self.diff = Arc::new(diff_view::Doc::new(
            rows.as_deref().unwrap_or_default(),
            false,
        ));
        self.rows = Arc::new(rows);
        self.color_diff(cx);
    }

    /// Color the lines on show off the main thread.
    fn color_diff(&mut self, cx: &mut Context<Self>) {
        self.syntax = Arc::default();
        self.syntax_job = None;
        let path = match &self.opened {
            Some(Opened {
                source: Source::Change { path, .. },
                ..
            }) => Some(path),
            Some(opened) => self
                .file
                .and_then(|index| opened.files.get(index))
                .map(|(_, path)| path),
            None => None,
        };
        let Some(path) = path else {
            return;
        };
        let language = crate::preview::language(path.rsplit('/').next().unwrap_or(path));
        let (rows, lines) = (self.rows.clone(), self.lines.clone());
        let job = cx.background_spawn(async move {
            match rows.as_ref() {
                Some(rows) => diff_view::highlight(rows, language),
                None => diff_view::highlight_plain(&lines, language),
            }
        });
        self.syntax_job = Some(cx.spawn(async move |this, cx| {
            let syntax = job.await;
            let _ = this.update(cx, |panel, cx| {
                panel.syntax = Arc::new(syntax);
                cx.notify();
            });
        }));
    }

    pub fn remove_worktree(
        &mut self,
        row: git::branches::Worktree,
        panes: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if !matches!(&self.ask, Some((Ask::Worktrees(rows), _)) if rows.contains(&row)) {
            return;
        }
        self.write(cx, move |repo, stop| {
            let git::Repository::Local(cwd) = repo else {
                return Err("Select a local repository.".into());
            };
            if panes.iter().any(|path| {
                let path = std::path::Path::new(path);
                path.starts_with(&row.path)
                    || path.canonicalize().is_ok_and(|p| p.starts_with(&row.path))
            }) {
                return Err("A terminal pane is using this worktree.".into());
            }
            row.remove(cwd, stop)
        });
    }

    /// Show why text could not reach the agent.
    pub fn send_failed(&mut self, error: &str, cx: &mut Context<Self>) {
        self.error = Some(error.into());
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{SessionTarget, commit_ai_context, commit_ai_subject, git};
    use rakit_terminal::ai::Answer;

    #[test]
    fn commit_ai_prefers_staged_changes_and_accepts_only_a_short_subject() {
        let change = |path: &str, group: &str| git::Change {
            path: path.into(),
            group: group.into(),
            status: "M".into(),
            original: None,
        };
        let staged = change("src/editor.rs", "staged");
        let context = commit_ai_context(&[change("other.md", "modified"), staged]);
        assert!(context.contains("src/editor.rs"));
        assert!(!context.contains("other.md"));
        assert!(commit_ai_context(&[change("other.md", "modified")]).contains("other.md"));
        let answer = |text: &str| Answer {
            text: text.into(),
            truncated: false,
        };
        assert_eq!(
            commit_ai_subject(answer(" fix: update editor ")).unwrap(),
            "fix: update editor"
        );
        assert!(commit_ai_subject(answer("fix: update editor\nExtra line")).is_err());
        assert!(commit_ai_subject(answer(&"x".repeat(161))).is_err());
    }

    #[test]
    fn prompt_revision_refreshes_without_changing_the_worktree() {
        let first = SessionTarget::Local(Some(("/worktree".into(), 1)));
        let next = SessionTarget::Local(Some(("/worktree".into(), 2)));
        assert!(first != next);
        assert!(first.same_worktree(&next));
    }

    #[test]
    fn waiting_for_ssh_is_a_distinct_scope() {
        let local = SessionTarget::Local(None);
        let remote = SessionTarget::Remote(None);
        assert_eq!(local.cwd(), remote.cwd());
        assert!(!local.same_worktree(&remote));
        assert!(remote.is_remote());
    }
}
