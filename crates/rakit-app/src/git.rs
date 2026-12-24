//! Git Tools for the active pane's working tree.

mod diff_rows;
mod view;

use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use rakit_terminal::git::{self, branches::Branch, history, pulls};
use std::{
    collections::HashSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub enum Event {
    Close,
}

impl EventEmitter<Event> for GitPanel {}

/// Directory and prompt revision; a finished command triggers a refresh.
pub type Target = Option<(String, u64)>;

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Changes,
    History,
    Branches,
    Stashes,
    Pulls,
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

struct Opened {
    source: Source,
    /// File paths, or nothing while only a diff is shown.
    files: Vec<(String, String)>,
    title: String,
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
    search: Entity<InputState>,
    _search: Subscription,
    /// The diff on show, side by side; none for a plain file.
    rows: Arc<Option<Vec<diff_rows::Row>>>,
    focus: FocusHandle,
    tree: bool,
    /// Collapsed groups and `group/folder` rows of the changes list.
    collapsed: HashSet<String>,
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
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search or name"));
        let events = cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. })
                && matches!(this.tab, Tab::History | Tab::Stashes)
            {
                this.refresh(cx);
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
            search,
            _search: events,
            rows: Arc::default(),
            focus: {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                focus
            },
            tree: false,
            collapsed: HashSet::new(),
        }
    }

    pub fn set_target(&mut self, target: Target, cx: &mut Context<Self>) {
        if self.target == target {
            return;
        }
        if self.target.as_ref().map(|t| &t.0) != target.as_ref().map(|t| &t.0) {
            self.data = None;
            self.close_detail();
        }
        self.target = target;
        self.refresh(cx);
    }

    fn select_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        self.data = None;
        self.close_detail();
        self.refresh(cx);
    }

    fn close_detail(&mut self) {
        self.opened = None;
        self.patches = Vec::new();
        self.lines = Arc::default();
        self.rows = Arc::default();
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
        let answer = window.prompt(
            PromptLevel::Warning,
            title,
            Some(detail),
            &["Cancel", "Continue"],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = this.update(cx, then);
            }
        })
        .detach();
    }

    fn typed(&self, cx: &App) -> String {
        self.search.read(cx).value().trim().to_owned()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let tab = self.tab;
        let query = history::Request {
            search: self.typed(cx),
            ..Default::default()
        };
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
                        let pulls = git::pulls::list(&repository, "open", stop)?;
                        Loaded::Pulls(repository, pulls)
                    }
                };
                Ok((branch, loaded))
            },
            |panel, (branch, loaded), cx| {
                panel.branch = branch;
                panel.data = Some(loaded);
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
        self.opened = Some(Opened {
            source: Source::Change {
                path: path.clone(),
                group: group.clone(),
            },
            files: Vec::new(),
            title: path.clone(),
        });
        self.read(
            cx,
            move |cwd, stop| {
                if group == "untracked" {
                    git::file::inspect(cwd, &path, &group, stop)
                } else {
                    git::diff::inspect(cwd, &path, &group, stop)
                }
            },
            |panel, text: String, _| panel.show_diff(&text),
        );
    }

    fn open_commit(&mut self, source: Source, title: String, cx: &mut Context<Self>) {
        self.close_detail();
        let request = source.clone();
        self.read(
            cx,
            move |cwd, stop| match &request {
                Source::Commit(hash) => file_list(&git::history::files(cwd, hash, stop)?),
                Source::Stash(hash) => file_list(&git::stashes::files(cwd, hash, stop)?),
                _ => Err("Nothing to show.".into()),
            },
            move |panel, files, _| {
                panel.opened = Some(Opened {
                    source,
                    files,
                    title,
                });
            },
        );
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
                panel.opened = Some(Opened {
                    source: Source::Pull(number),
                    title: format!("#{} {}", detail.pull.number, detail.pull.title),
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

    /// `action` is one of `commit_actions`; the typed text names new refs or messages.
    fn commit_action(
        &mut self,
        action: &'static str,
        hash: String,
        mode: &'static str,
        cx: &mut Context<Self>,
    ) {
        let name = if matches!(action, "branch" | "tag") {
            self.typed(cx)
        } else {
            String::new()
        };
        let message = if action == "reword" {
            self.message.read(cx).value().to_string()
        } else {
            String::new()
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

    fn branch_action(&mut self, action: &'static str, branch: Branch, cx: &mut Context<Self>) {
        let typed = self.typed(cx);
        let current = match &self.data {
            Some(Loaded::Branches(branches)) => branches.iter().find(|b| b.current).cloned(),
            _ => None,
        };
        let mut request = serde_json::json!({
            "action": action,
            "reference": branch.reference,
            "hash": branch.hash,
            "name": if matches!(action, "create" | "rename") { typed } else { String::new() },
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
        self.write(cx, move |cwd, stop| git::branch_action(cwd, request, stop));
    }
}
