//! Git Tools for the active pane's working tree.

mod date;
mod diff_rows;
mod graph;
mod history_view;
mod view;

use gpui::{prelude::*, *};
use gpui_kit::component::{
    IndexPath,
    input::{InputEvent, InputState, TextareaState},
    select::{SearchableVec, SelectEvent, SelectState},
};
use rakit_terminal::git::{self, branches::Branch, history, pulls};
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
const SEARCH_FIELDS: [(history::SearchField, &str); 4] = [
    (history::SearchField::Message, "Message"),
    (history::SearchField::Author, "Author"),
    (history::SearchField::Hash, "Hash"),
    (history::SearchField::Path, "Path"),
];
const PULL_STATES: [(&str, &str); 4] = [
    ("open", "Open"),
    ("closed", "Closed"),
    ("merged", "Merged"),
    ("all", "All"),
];
type ChoiceState = SelectState<SearchableVec<SharedString>>;
type ChoiceEvent = SelectEvent<SearchableVec<SharedString>>;

pub enum Event {
    Close,
}

impl EventEmitter<Event> for GitPanel {}

/// Directory and prompt revision; a finished command triggers a refresh.
pub type Target = Option<(String, u64)>;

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
enum Ask {
    Commit(&'static str, String),
    Branch(&'static str, Branch),
}

struct Opened {
    source: Source,
    /// File paths, or nothing while only a diff is shown.
    files: Vec<(String, String)>,
}

pub struct GitPanel {
    target: Target,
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
    _message: Subscription,
    search: Entity<InputState>,
    _search: Subscription,
    search_field: Entity<ChoiceState>,
    pull_filter: Entity<ChoiceState>,
    _filters: [Subscription; 2],
    /// The diff on show, side by side; none for a plain file.
    rows: Arc<Option<Vec<diff_rows::Row>>>,
    focus: FocusHandle,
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
    /// The row a Shift+click ranges from.
    anchor: Option<(String, String)>,
    menu: Option<Menu>,
    ask: Option<(Ask, &'static str)>,
    answer: Entity<InputState>,
    _answer: Subscription,
    field: history::SearchField,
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
}

impl Drop for GitPanel {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.write_stop.store(true, Ordering::Release);
    }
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
                .placeholder("Message (⌘Enter to commit)")
        });
        let message_events = cx.subscribe(&message, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search Git history…"));
        let events = cx.subscribe(&search, |this, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter {
                secondary: false,
                shift: false,
            } => this.search_now(cx),
            InputEvent::Change => this.search_later(cx),
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
            _ => {}
        });
        let search_field = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(SEARCH_FIELDS.map(|(_, label)| label.into()).to_vec()),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let pull_filter = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(PULL_STATES.map(|(_, label)| label.into()).to_vec()),
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let filters = [
            cx.subscribe_in(
                &search_field,
                window,
                |panel, _, event: &ChoiceEvent, window, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event
                        && let Some(&(field, _)) = SEARCH_FIELDS
                            .iter()
                            .find(|(_, label)| *label == value.as_str())
                    {
                        panel.set_field(field, window, cx);
                    }
                },
            ),
            cx.subscribe(&pull_filter, |panel, _, event: &ChoiceEvent, cx| {
                if let SelectEvent::Confirm(Some(value)) = event
                    && let Some(&(state, _)) = PULL_STATES
                        .iter()
                        .find(|(_, label)| *label == value.as_str())
                {
                    panel.set_pull_state(state, cx);
                }
            }),
        ];
        let answer = cx.new(|cx| InputState::new(window, cx));
        let answered = cx.subscribe_in(&answer, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.answer(cx);
            }
        });
        Self {
            target: None,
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
            search,
            _search: events,
            search_field,
            pull_filter,
            _filters: filters,
            rows: Arc::default(),
            focus: {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                focus
            },
            tree: true,
            collapsed: HashSet::from(["staged".to_owned()]),
            widths: [None; Tab::ALL.len()],
            branch_commits_width: None,
            resizing: None,
            list_scroll: ScrollHandle::new(),
            branch_scroll: ScrollHandle::new(),
            marked: Vec::new(),
            anchor: None,
            menu: None,
            ask: None,
            answer,
            _answer: answered,
            field: history::SearchField::Message,
            searching: None,
            picked: None,
            message_text: String::new(),
            tip: None,
            tip_history: None,
            pull_state: "open",
            pull: None,
            file: None,
        }
    }

    pub fn set_target(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.target == target {
            return;
        }
        if self.target.as_ref().map(|t| &t.0) != target.as_ref().map(|t| &t.0) {
            self.branch.clear();
            self.data = None;
            self.close_detail();
            self.tip = None;
            self.tip_history = None;
            self.marked.clear();
            self.anchor = None;
            self.menu = None;
            self.ask = None;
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
            Tab::Branches => "Search branches…",
            Tab::Pulls => "Search pull requests…",
            _ => self.history_placeholder(),
        };
        self.search.update(cx, |search, cx| {
            search.set_value("", window, cx);
            search.set_placeholder(placeholder, window, cx);
        });
        self.searching = None;
        self.resizing = None;
        self.menu = None;
        self.ask = None;
        self.tip = None;
        self.tip_history = None;
        self.marked.clear();
        self.anchor = None;
        self.tab = tab;
        self.data = None;
        self.list_scroll.set_offset(point(px(0.), px(0.)));
        self.close_detail();
        self.refresh(cx);
    }

    fn escape(&mut self, cx: &mut Context<Self>) {
        if let Some((branch_divider, _, before)) = self.resizing.take() {
            if branch_divider {
                self.branch_commits_width = before;
            } else {
                self.widths[self.tab.index()] = before;
            }
        } else if self.menu.take().is_none() && self.ask.take().is_none() {
            cx.emit(Event::Close);
            return;
        }
        cx.notify();
    }

    fn close_detail(&mut self) {
        self.opened = None;
        self.patches = Vec::new();
        self.lines = Arc::default();
        self.rows = Arc::default();
        self.picked = None;
        self.message_text = String::new();
        self.pull = None;
        self.file = None;
    }

    fn show_diff(&mut self, text: &str) {
        self.lines = diff_lines(text);
        self.rows = Arc::new(diff_rows::rows(text));
    }

    /// Run a read off the main thread; a newer one cancels it.
    fn read<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&str, &AtomicBool) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.stop.store(true, Ordering::Release);
        self.stop = Arc::default();
        let stop = self.stop.clone();
        let Some((cwd, _)) = self.target.clone() else {
            self.loading = false;
            self.error = None;
            cx.notify();
            return;
        };
        self.loading = true;
        self.error = None;
        let flag = stop.clone();
        let job = cx.background_spawn(async move { work(&cwd, &flag) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |panel, cx| {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                panel.loading = false;
                match result {
                    Ok(value) => done(panel, value, cx),
                    Err(error) => panel.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Run one change to the repository at a time, then reload.
    fn write(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&str, &AtomicBool) -> Result<(), String> + Send + 'static,
    ) {
        let Some((cwd, _)) = self.target.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let stop = self.write_stop.clone();
        let job = cx.background_spawn(async move { work(&cwd, &stop) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |panel, cx| {
                panel.busy = false;
                panel.close_detail();
                panel.refresh(cx);
                // After the refresh, which clears the previous error.
                panel.error = result.err();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Ask before an action that loses work.
    fn confirm(
        &mut self,
        title: &str,
        detail: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let target = self.target.clone();
        let answer = window.prompt(
            PromptLevel::Warning,
            title,
            Some(detail),
            &["Cancel", "Continue"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = this.update(cx, |panel, cx| {
                    if panel.target == target {
                        then(panel, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn typed(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_owned()
    }

    fn search_now(&mut self, cx: &mut Context<Self>) {
        self.searching = None;
        if matches!(self.tab, Tab::History | Tab::Stashes) && !self.search.read(cx).is_composing() {
            self.close_detail();
            self.data = None;
            self.list_scroll.set_offset(point(px(0.), px(0.)));
            self.refresh(cx);
        }
    }

    /// Branches and pull requests are filtered in place; the history asks Git again.
    fn search_later(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if !matches!(self.tab, Tab::History | Tab::Stashes) {
            return;
        }
        self.searching = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let _ = panel.update(cx, |panel, cx| panel.search_now(cx));
        }));
    }

    fn history_placeholder(&self) -> &'static str {
        if matches!(self.field, history::SearchField::Path) {
            "Repository-relative file or folder"
        } else {
            "Search Git history…"
        }
    }

    fn set_field(
        &mut self,
        field: history::SearchField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.field = field;
        let placeholder = self.history_placeholder();
        self.search.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
        });
        self.search_now(cx);
    }

    fn set_pull_state(&mut self, state: &'static str, cx: &mut Context<Self>) {
        self.pull_state = state;
        self.data = None;
        self.close_detail();
        self.refresh(cx);
    }

    /// Show one branch's history beside the branch list.
    fn open_branch(&mut self, branch: Branch, cx: &mut Context<Self>) {
        self.close_detail();
        self.tip_history = None;
        self.branch_scroll.set_offset(point(px(0.), px(0.)));
        let query = history::Request {
            tip: branch.hash.clone(),
            ..Default::default()
        };
        self.tip = Some(branch);
        self.read(
            cx,
            move |cwd, stop| git::history::list(cwd, &query, stop),
            |panel, page, _| panel.tip_history = Some(page),
        );
    }

    fn pick_commit(&mut self, picked: Picked, cx: &mut Context<Self>) {
        self.close_detail();
        let source = if picked.stash {
            Source::Stash(picked.hash.clone())
        } else {
            Source::Commit(picked.hash.clone())
        };
        let (hash, stash, subject) = (picked.hash.clone(), picked.stash, picked.subject.clone());
        self.picked = Some(picked);
        self.read(
            cx,
            move |cwd, stop| {
                if stash {
                    let files = file_list(&git::stashes::files(cwd, &hash, stop)?)?;
                    Ok((subject, files))
                } else {
                    let detail = git::history::inspect(cwd, &hash, stop)?;
                    let files = detail
                        .files
                        .into_iter()
                        .map(|file| (file.status, file.path))
                        .collect();
                    Ok((detail.message, files))
                }
            },
            move |panel, (message, files): (String, Vec<(String, String)>), _| {
                panel.message_text = message.trim_end().to_owned();
                panel.opened = Some(Opened { source, files });
            },
        );
    }

    /// Ask for a name or a message before the action.
    fn prompt_for(
        &mut self,
        ask: Ask,
        title: &'static str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = value.to_owned();
        self.answer.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.insert(value, window, cx);
        });
        self.answer.focus_handle(cx).focus(window, cx);
        self.ask = Some((ask, title));
        cx.notify();
    }

    fn answer(&mut self, cx: &mut Context<Self>) {
        let text = self.answer.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let Some((ask, _)) = self.ask.take() else {
            return;
        };
        match ask {
            Ask::Commit(action, hash) => self.commit_action(action, hash, "", text, cx),
            Ask::Branch(action, branch) => self.branch_action(action, branch, text, cx),
        }
    }

    /// Choose rows of the changes list; `order` is what is on screen.
    fn choose(
        &mut self,
        key: (String, String),
        order: &[(String, String)],
        extend: bool,
        toggle: bool,
        cx: &mut Context<Self>,
    ) {
        let at = |wanted: &(String, String)| order.iter().position(|row| row == wanted);
        let from = self.anchor.as_ref().and_then(at);
        if extend && let (Some(from), Some(to)) = (from, at(&key)) {
            self.marked = order[from.min(to)..=from.max(to)].to_vec();
        } else if toggle {
            match self.marked.iter().position(|row| *row == key) {
                Some(index) => {
                    self.marked.remove(index);
                }
                None => self.marked.push(key.clone()),
            }
            self.anchor = Some(key.clone());
        } else {
            self.marked = vec![key.clone()];
            self.anchor = Some(key.clone());
        }
        // One row has a preview; several have none.
        match self.marked.as_slice() {
            [(path, group)] => self.open_change(path.clone(), group.clone(), cx),
            _ => {
                self.stop.store(true, Ordering::Release);
                self.loading = false;
                self.close_detail();
                cx.notify();
            }
        }
    }

    /// Stage, unstage or stash the chosen rows.
    fn update_marked(&mut self, action: &'static str, cx: &mut Context<Self>) {
        let files: Vec<git::DiscardFile> = self
            .marked
            .iter()
            .map(|(path, group)| git::DiscardFile {
                path: path.clone(),
                group: group.clone(),
            })
            .collect();
        self.write(cx, move |cwd, stop| {
            git::staging::selected(cwd, action, &files, stop)
        });
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let tab = self.tab;
        let query = history::Request {
            search: self.typed(cx),
            field: if tab == Tab::History {
                self.field
            } else {
                history::SearchField::Message
            },
            ..Default::default()
        };
        let state = self.pull_state;
        self.read(
            cx,
            move |cwd, stop| {
                let branch = git::branch_name(cwd, stop);
                let loaded = match tab {
                    Tab::Changes => Loaded::Changes(git::status::snapshot(cwd, stop)?.changes),
                    Tab::History => Loaded::History(git::history::list(cwd, &query, stop)?),
                    Tab::Branches => Loaded::Branches(git::branches::list(cwd, stop)?),
                    Tab::Stashes => Loaded::Stashes(git::stashes::list(cwd, &query, stop)?),
                    Tab::Pulls => {
                        let repository = git::github_repository(cwd, stop)?;
                        let pulls = git::pulls::list(&repository, state, stop)?;
                        Loaded::Pulls(repository, pulls)
                    }
                };
                Ok((branch, loaded))
            },
            |panel, (branch, loaded), cx| {
                panel.branch = branch;
                panel.data = Some(loaded);
                if let Some(Loaded::Changes(changes)) = &panel.data {
                    panel.marked.retain(|(path, group)| {
                        changes.iter().any(|c| c.path == *path && c.group == *group)
                    });
                }
                // A change that was open may have moved or vanished.
                if let Some(Opened {
                    source: Source::Change { path, group },
                    ..
                }) = panel.opened.as_ref()
                {
                    let (path, group) = (path.clone(), group.clone());
                    let kept = matches!(&panel.data, Some(Loaded::Changes(changes))
                        if changes.iter().any(|c| c.path == path && c.group == group));
                    if kept {
                        panel.open_change(path, group, cx);
                    } else {
                        panel.close_detail();
                    }
                }
            },
        );
    }

    fn open_change(&mut self, path: String, group: String, cx: &mut Context<Self>) {
        self.close_detail();
        if group == "conflicts" {
            self.stop.store(true, Ordering::Release);
            self.loading = false;
            self.error = None;
            cx.notify();
            return;
        }
        let plain = group == "untracked"
            || group == "staged"
                && matches!(&self.data, Some(Loaded::Changes(changes)) if changes.iter().any(|file|
                    file.path == path && file.group == group && file.status == "Added"));
        self.opened = Some(Opened {
            source: Source::Change {
                path: path.clone(),
                group: group.clone(),
            },
            files: Vec::new(),
        });
        self.read(
            cx,
            move |cwd, stop| {
                if plain {
                    git::file::inspect(cwd, &path, &group, stop)
                } else {
                    git::diff::inspect(cwd, &path, &group, stop)
                }
            },
            move |panel, text: String, _| {
                if plain {
                    panel.lines = diff_lines(&text);
                } else {
                    panel.show_diff(&text);
                }
            },
        );
    }

    fn next_page(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.busy || self.searching.is_some() || self.error.is_some() {
            return;
        }
        let (page, tip) = match (&self.data, self.tab) {
            (Some(Loaded::History(page) | Loaded::Stashes(page)), _) => (page, None),
            (_, Tab::Branches) => {
                let (Some(page), Some(branch)) = (&self.tip_history, &self.tip) else {
                    return;
                };
                (page, Some(branch.hash.clone()))
            }
            _ => return,
        };
        if !page.has_more || page.commits.len() >= 1_000 {
            return;
        }
        let branch_history = tip.is_some();
        let request = history::Request {
            offset: page.commits.len(),
            anchor: page.anchor.clone(),
            search: if branch_history {
                String::new()
            } else {
                self.typed(cx)
            },
            field: if self.tab == Tab::History {
                self.field
            } else {
                history::SearchField::Message
            },
            tip: tip.unwrap_or_default(),
        };
        let stashes = self.tab == Tab::Stashes;
        self.read(
            cx,
            move |cwd, stop| {
                if stashes {
                    git::stashes::list(cwd, &request, stop)
                } else {
                    git::history::list(cwd, &request, stop)
                }
            },
            move |panel, next, _| {
                let page = if branch_history {
                    panel.tip_history.as_mut()
                } else {
                    match panel.data.as_mut() {
                        Some(Loaded::History(page) | Loaded::Stashes(page)) => Some(page),
                        _ => None,
                    }
                };
                if let Some(page) = page {
                    page.commits.extend(next.commits);
                    page.has_more = next.has_more;
                }
            },
        );
    }

    fn scroll_history(
        &mut self,
        branch: bool,
        event: &ScrollEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let scroll = if branch {
            &self.branch_scroll
        } else {
            &self.list_scroll
        };
        let delta = event.delta.pixel_delta(window.line_height()).y;
        if delta < px(0.) && scroll.max_offset().y + scroll.offset().y + delta < px(96.) {
            self.next_page(cx);
        }
    }

    fn open_pull(&mut self, number: u32, cx: &mut Context<Self>) {
        self.close_detail();
        let Some(Loaded::Pulls(repository, _)) = &self.data else {
            return;
        };
        let repository = repository.clone();
        self.read(
            cx,
            move |_, stop| git::pulls::detail(&repository, number, stop),
            move |panel, detail: pulls::Detail, _| {
                panel.pull = Some(detail.pull);
                panel.opened = Some(Opened {
                    source: Source::Pull(number),
                    files: detail
                        .files
                        .iter()
                        .map(|file| (file.status.clone(), file.filename.clone()))
                        .collect(),
                });
                panel.patches = detail.files.into_iter().map(|file| file.patch).collect();
            },
        );
    }

    fn open_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(opened) = &self.opened else {
            return;
        };
        let Some((_, path)) = opened.files.get(index).cloned() else {
            return;
        };
        self.file = Some(index);
        self.lines = Arc::default();
        self.rows = Arc::default();
        match opened.source.clone() {
            Source::Pull(_) => {
                let patch = self.patches.get(index).cloned().flatten();
                self.show_diff(patch.as_deref().unwrap_or("No textual diff for this file."));
                cx.notify();
            }
            Source::Commit(hash) => self.read(
                cx,
                move |cwd, stop| git::history::diff(cwd, &hash, &path, stop),
                |panel, text: String, _| panel.show_diff(&text),
            ),
            Source::Stash(hash) => self.read(
                cx,
                move |cwd, stop| git::stashes::diff(cwd, &hash, &path, stop),
                |panel, text: String, _| panel.show_diff(&text),
            ),
            Source::Change { .. } => {}
        }
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.message.read(cx).value().to_string();
        if let Err(error) = git::commit::validate_message(&message) {
            self.error = Some(error);
            cx.notify();
            return;
        }
        // Keep the message until the commit is known to have worked.
        let Some((cwd, _)) = self.target.clone().filter(|_| !self.busy) else {
            return;
        };
        self.busy = true;
        let stop = self.write_stop.clone();
        let job = cx.background_spawn(async move { git::commit::commit(&cwd, &message, &stop) });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |panel, window, cx| {
                panel.busy = false;
                if result.is_ok() {
                    panel
                        .message
                        .update(cx, |input, cx| input.set_value("", window, cx));
                }
                panel.close_detail();
                panel.refresh(cx);
                panel.error = result.err();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// `action` is one of `commit_actions`; `text` names a new ref or rewrites a message.
    fn commit_action(
        &mut self,
        action: &'static str,
        hash: String,
        mode: &'static str,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let (name, message) = if action == "reword" {
            (String::new(), text)
        } else {
            (text, String::new())
        };
        if action == "patch" {
            self.read(
                cx,
                move |cwd, stop| git::commit_action(cwd, action, &hash, "", "", "", stop),
                |_, patch: String, cx| cx.write_to_clipboard(ClipboardItem::new_string(patch)),
            );
            return;
        }
        self.write(cx, move |cwd, stop| {
            git::commit_action(cwd, action, &hash, &name, mode, &message, stop).map(drop)
        });
    }

    fn branch_action(
        &mut self,
        action: &'static str,
        branch: Branch,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let current = match &self.data {
            Some(Loaded::Branches(branches)) => branches.iter().find(|b| b.current).cloned(),
            _ => None,
        };
        let mut request = serde_json::json!({
            "action": action,
            "reference": branch.reference,
            "hash": branch.hash,
            "name": name,
        });
        match action {
            "create" => request["checkout"] = true.into(),
            "merge" => {
                let Some(current) = current else {
                    return;
                };
                request["targetReference"] = current.reference.into();
                request["targetHash"] = current.hash.into();
            }
            _ => {}
        }
        self.tip = None;
        self.tip_history = None;
        self.write(cx, move |cwd, stop| git::branch_action(cwd, request, stop));
    }
}
