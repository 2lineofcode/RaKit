//! File tree and Global Search for the active pane's folder.

pub(crate) mod view;

use crate::{prefs::Prefs, preview::PreviewGroup};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState};
use rakit_core::i18n::t;
use rakit_terminal::{
    RemoteTarget,
    explorer::{self, Directory, Entry, Matches},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// How a file differs from the last commit.
/// The order is RaKit's priority when a folder holds several kinds.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    Ignored,
    Added,
    Modified,
    Deleted,
}

pub enum Event {
    Close,
    /// Show the Command Timeline of the active pane.
    Timeline,
    /// Put a quoted path into the composer.
    Insert(String, Option<RemoteTarget>),
    /// Run `cd` to a folder in the active pane.
    Cd(String),
    /// Open a folder in a new tab.
    NewTab(String),
}

/// A row dragged out of the tree, onto a terminal.
#[derive(Clone)]
pub struct DraggedPath {
    pub path: String,
    pub remote: Option<RemoteTarget>,
    pub scope: Arc<AtomicBool>,
    name: String,
    glyph: &'static str,
}

impl Render for DraggedPath {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        view::drag_chip(self.glyph, self.name.clone(), cx)
    }
}

impl EventEmitter<Event> for Explorer {}

/// How long a folder takes to open or close.
const FOLD: std::time::Duration = std::time::Duration::from_millis(150);

/// The folder whose rows are sliding open or shut.
struct Fold {
    path: String,
    open: bool,
    /// Tells one slide from the next, so each plays from its start.
    turn: usize,
    /// Puts the tree back to plain rows afterwards.
    _done: Task<()>,
}

#[derive(Clone, Copy, PartialEq)]
enum Naming {
    New,
    Rename,
}

pub struct Explorer {
    root: Option<String>,
    remote: Option<RemoteTarget>,
    ssh_context: bool,
    ssh_saved: bool,
    scope: Arc<AtomicBool>,
    folder: Option<String>,
    /// Listings of the root and every folder that was opened.
    listings: HashMap<String, Directory>,
    expanded: HashSet<String>,
    fold: Option<Fold>,
    folds: usize,
    /// A folder opened before it was ever read; it slides once it is.
    unread: Option<String>,
    restore_tree: Option<crate::workspace::state::Explorer>,
    restore_selection: Option<String>,
    /// Changed files, and the folders that contain them.
    marks: HashMap<String, Mark>,
    menu: Option<Point<Pixels>>,
    selected: Option<Entry>,
    /// The tree's scroll position, moved to follow the keyboard.
    scroll: ScrollHandle,
    /// The file preview; the workspace places it right of the terminals.
    pub preview: Entity<PreviewGroup>,
    name: Entity<InputState>,
    naming: Option<Naming>,
    /// The entry being renamed, with its identity from when Rename was picked.
    renaming: Option<(Entry, String)>,
    query: Entity<InputState>,
    searching: bool,
    pub timeline: bool,
    pub timeline_pane: Option<Entity<crate::pane::Pane>>,
    case_sensitive: bool,
    regex: bool,
    matches: Option<Matches>,
    hidden: bool,
    width: f32,
    loading: bool,
    error: Option<String>,
    stop: Arc<AtomicBool>,
    /// Stops the SFTP upload of dropped files.
    uploading: Option<Arc<AtomicBool>>,
    _events: [Subscription; 3],
    /// Focus of the tree, for its keys.
    focus: FocusHandle,
    /// Bytes under the selected entry, and whether the walk stopped early.
    size: Option<(u64, bool)>,
    measuring: Option<(Arc<AtomicBool>, Task<()>)>,
    /// ⌘F: find files by name.
    finding: bool,
    find: Entity<InputState>,
    found: Option<Directory>,
    seeking: Option<(Arc<AtomicBool>, Task<()>)>,
    /// The pane's prompt count; a new one means a command finished.
    revision: u64,
}

impl Drop for Explorer {
    fn drop(&mut self) {
        self.scope.store(true, Ordering::Release);
        self.stop.store(true, Ordering::Release);
        if let Some(stop) = &self.uploading {
            stop.store(true, Ordering::Release);
        }
        for (stop, _) in self.measuring.iter().chain(self.seeking.iter()) {
            stop.store(true, Ordering::Release);
        }
    }
}

/// Git names files under the resolved work tree, while the tree shows the folder
/// as the shell spelled it (`/tmp` rather than `/private/tmp`). `real` is the
/// resolved form of `root`, on whichever machine holds them.
fn under_shown_root<T>(changes: Vec<(String, T)>, real: &Path, root: &str) -> Vec<(String, T)> {
    changes
        .into_iter()
        .map(|(path, change)| match Path::new(&path).strip_prefix(real) {
            Ok(rest) => (
                Path::new(root).join(rest).to_string_lossy().into_owned(),
                change,
            ),
            Err(_) => (path, change),
        })
        .collect()
}

fn quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

impl Explorer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("name, or folder/"));
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search in files"));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(t("Search files…")));
        let preview = cx.new(PreviewGroup::new);
        let events = [
            cx.subscribe_in(&find, window, |this, _, event, window, cx| match event {
                InputEvent::Change => this.find_files(cx),
                InputEvent::PressEnter { .. } if this.finding => {
                    let entry = this.found.as_ref().and_then(|found| {
                        let mut files = found
                            .entries
                            .iter()
                            .filter(|entry| !entry.is_dir && !entry.symlink);
                        files
                            .clone()
                            .find(|entry| {
                                this.selected
                                    .as_ref()
                                    .is_some_and(|selected| selected.path == entry.path)
                            })
                            .or_else(|| files.next())
                            .cloned()
                    });
                    if let Some(entry) = entry {
                        this.select(entry.clone(), cx);
                        this.open_file(entry.path, window, cx);
                    }
                }
                _ => {}
            }),
            cx.subscribe_in(&name, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.apply_name(window, cx);
                }
            }),
            cx.subscribe_in(&query, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.search(window, cx);
                }
            }),
        ];
        Self {
            root: None,
            remote: None,
            ssh_context: false,
            ssh_saved: false,
            scope: Arc::default(),
            folder: None,
            listings: HashMap::new(),
            expanded: HashSet::new(),
            fold: None,
            folds: 0,
            unread: None,
            restore_tree: None,
            restore_selection: None,
            marks: HashMap::new(),
            menu: None,
            selected: None,
            scroll: ScrollHandle::new(),
            preview,
            name,
            naming: None,
            renaming: None,
            query,
            searching: false,
            timeline: false,
            timeline_pane: None,
            case_sensitive: false,
            regex: false,
            matches: None,
            hidden: Prefs::get(cx).settings.explorer_show_hidden,
            width: 224.,
            loading: false,
            error: None,
            stop: Arc::default(),
            uploading: None,
            _events: events,
            focus: cx.focus_handle(),
            size: None,
            measuring: None,
            finding: false,
            find,
            found: None,
            seeking: None,
            revision: 0,
        }
    }

    /// Read the tree again once a command has finished.
    pub fn refresh_after(&mut self, revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ssh_context && std::mem::replace(&mut self.revision, revision) != revision {
            self.reload_keeping(window, cx);
        }
    }

    /// Select a row and measure what it holds.
    fn select(&mut self, entry: Entry, cx: &mut Context<Self>) {
        if let Some((stop, _)) = self.measuring.take() {
            stop.store(true, Ordering::Release);
        }
        self.size = None;
        if let Some(root) = self.root.clone().filter(|_| !entry.symlink) {
            let remote = self.remote.clone();
            let path = entry.path.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let cancelled = stop.clone();
            let scope = self.scope.clone();
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if cancelled.load(Ordering::Acquire) {
                    return;
                }
                let flag = cancelled.clone();
                let size = cx
                    .background_spawn(async move {
                        match remote {
                            Some(remote) => remote.size(&path, &flag),
                            None => explorer::size(&root, &path, &flag),
                        }
                        .ok()
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if scope.load(Ordering::Acquire) || cancelled.load(Ordering::Acquire) {
                        return;
                    }
                    this.size = size;
                    cx.notify();
                });
            });
            self.measuring = Some((stop, task));
        }
        self.selected = Some(entry);
        cx.notify();
    }

    fn set_finding(&mut self, finding: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.root.is_none() {
            return;
        }
        self.finding = finding;
        self.found = None;
        self.error = None;
        if let Some((stop, _)) = self.seeking.take() {
            stop.store(true, Ordering::Release);
        }
        self.find
            .update(cx, |find, cx| find.set_value("", window, cx));
        if finding {
            self.find.focus_handle(cx).focus(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn find_files(&mut self, cx: &mut Context<Self>) {
        if let Some((stop, _)) = self.seeking.take() {
            stop.store(true, Ordering::Release);
        }
        self.found = None;
        cx.notify();
        let query = self.find.read(cx).value().trim().to_owned();
        let Some(root) = self
            .root
            .clone()
            .filter(|_| self.finding && !query.is_empty())
        else {
            return;
        };
        let remote = self.remote.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let scope = self.scope.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            if cancelled.load(Ordering::Acquire) {
                return;
            }
            let flag = cancelled.clone();
            let found = cx
                .background_spawn(async move {
                    match remote {
                        Some(remote) => remote.search_files(&query, false, &flag),
                        None => explorer::search(&root, &query, false, &flag),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if scope.load(Ordering::Acquire) || cancelled.load(Ordering::Acquire) {
                    return;
                }
                match found {
                    Ok(found) => {
                        this.found = Some(found);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        });
        self.seeking = Some((stop, task));
    }

    /// Copy what was dropped on a folder into it.
    fn import(
        &mut self,
        folder: String,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ssh_context {
            return self.upload(folder, paths, window, cx);
        }
        self.run(
            window,
            cx,
            move |root, _, stop| explorer::import(root, &folder, &paths, stop),
            |this, (), window, cx| this.reload_keeping(window, cx),
        );
    }

    /// Send dropped files to the server. A finished command or a `cd` must not
    /// cancel this, so it has a stop flag of its own; closing the window does.
    fn upload(
        &mut self,
        folder: String,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(remote) = self.remote.clone() else {
            return;
        };
        if self.uploading.is_some() {
            self.error = Some("Another upload is running.".into());
            cx.notify();
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let target = remote.clone();
        let job = cx.background_spawn(async move {
            rakit_ssh::sftp::upload_dropped(&target, &folder, &paths, flag)
        });
        self.uploading = Some(stop);
        self.error = None;
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.uploading = None;
                if this
                    .remote
                    .as_ref()
                    .is_some_and(|now| now.same_connection(&remote))
                {
                    this.reload_keeping(window, cx);
                }
                if let Err(error) = result {
                    this.error = Some(error);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reload_keeping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut open: Vec<_> = self.expanded.iter().cloned().collect();
        // Parents sort before their children, and the root is read first.
        open.sort();
        open.splice(0..0, self.root.clone());
        if self.ssh_context {
            self.list_remote(open, window, cx);
        } else {
            for path in open {
                self.list(path, window, cx);
            }
        }
        self.refresh_marks(cx);
    }

    /// Read several remote folders in one job; one SSH request runs at a time.
    fn list_remote(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(remote) = self.remote.clone() else {
            return;
        };
        if self.loading || paths.is_empty() {
            return;
        }
        self.loading = true;
        self.error = None;
        let scope = self.scope.clone();
        let stop = scope.clone();
        let source = remote.clone();
        let job = cx.background_spawn(async move {
            paths
                .into_iter()
                .map(|path| {
                    let listed = remote.list(&path, &stop);
                    (path, listed)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let listed = job.await;
            let _ = this.update_in(cx, |this, _, cx| {
                if scope.load(Ordering::Acquire) {
                    return;
                }
                this.loading = false;
                // A newer prompt reloads again; keep what is shown until then.
                if !source.is_current() {
                    this.expanded
                        .retain(|path| this.listings.contains_key(path));
                    cx.notify();
                    return;
                }
                for (path, listed) in listed {
                    this.listed(path, listed, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn listed(&mut self, path: String, listed: Result<Directory, String>, cx: &mut Context<Self>) {
        match listed {
            Ok(directory) => {
                // A file opened before its folder was read is selected now.
                let shown = self
                    .restore_selection
                    .clone()
                    .or_else(|| self.preview.read(cx).path(cx));
                let entry = shown.filter(|_| self.selected.is_none()).and_then(|shown| {
                    directory
                        .entries
                        .iter()
                        .find(|entry| entry.path == shown)
                        .cloned()
                });
                self.listings.insert(path, directory);
                if let Some(entry) = entry {
                    self.restore_selection = None;
                    self.select(entry, cx);
                }
            }
            Err(error) => {
                if self.ssh_context {
                    // A removed or renamed folder closes without a message.
                    if self.expanded.remove(&path) {
                        self.listings.remove(&path);
                    } else {
                        self.error = Some(error);
                    }
                } else {
                    self.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn restore_tree(&mut self, state: Option<crate::workspace::state::Explorer>) {
        self.restore_tree = state;
    }

    pub(crate) fn saved_tree(&self) -> Option<crate::workspace::state::Explorer> {
        if let Some(pending) = &self.restore_tree {
            return Some(pending.clone());
        }
        let root = self.root.as_ref().filter(|_| !self.ssh_context)?;
        let mut expanded: Vec<_> = self.expanded.iter().cloned().collect();
        expanded.sort();
        expanded.truncate(32);
        Some(crate::workspace::state::Explorer {
            root: root.clone(),
            expanded,
            selected: self
                .selected
                .as_ref()
                .map(|entry| entry.path.clone())
                .or_else(|| self.restore_selection.clone()),
        })
    }

    pub fn set_root(&mut self, root: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.preview
            .update(cx, |preview, cx| preview.set_local_context(cx));
        if !self.ssh_context && self.root == root {
            return;
        }
        self.ssh_context = false;
        self.remote = None;
        self.reset_root(root, window, cx);
    }

    pub fn set_remote_root(
        &mut self,
        target: Option<RemoteTarget>,
        saved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ssh_saved = saved;
        if self.ssh_context && self.remote == target {
            return;
        }
        let root = target.as_ref().map(|target| target.cwd().to_owned());
        let same_directory = self
            .remote
            .as_ref()
            .zip(target.as_ref())
            .is_some_and(|(old, new)| old.same_directory(new));
        self.ssh_context = true;
        self.remote = target;
        if same_directory {
            self.scope.store(true, Ordering::Release);
            self.scope = Arc::default();
            self.stop.store(true, Ordering::Release);
            self.loading = false;
            self.menu = None;
            self.expanded
                .retain(|path| self.listings.contains_key(path));
            if let Some(remote) = self.remote.clone() {
                self.preview
                    .update(cx, |preview, cx| preview.update_remote(remote, window, cx));
            }
            self.reload_keeping(window, cx);
            cx.notify();
            return;
        }
        self.preview.update(cx, |preview, cx| {
            if let Some(target) = self
                .remote
                .clone()
                .filter(|target| preview.matches_remote(target, cx))
            {
                preview.update_remote(target, window, cx);
            } else {
                preview.clear_scope(cx);
            }
        });
        self.reset_root(root, window, cx);
    }

    /// Files from Finder need a folder to land in, here or on the server.
    fn accepts_drops(&self) -> bool {
        !self.ssh_context || self.remote.is_some()
    }

    fn reset_root(&mut self, root: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.scope.store(true, Ordering::Release);
        self.scope = Arc::default();
        self.stop.store(true, Ordering::Release);
        for (stop, _) in self.measuring.take().into_iter().chain(self.seeking.take()) {
            stop.store(true, Ordering::Release);
        }
        self.root = root.clone();
        self.folder = root.clone();
        self.listings.clear();
        self.expanded.clear();
        self.restore_selection = None;
        self.marks.clear();
        self.selected = None;
        self.size = None;
        self.menu = None;
        self.naming = None;
        self.renaming = None;
        self.finding = false;
        self.found = None;
        self.matches = None;
        self.error = None;
        self.loading = false;
        if let Some(path) = root {
            if !self.ssh_context
                && let Some(saved) = self.restore_tree.take().filter(|saved| saved.root == path)
            {
                self.expanded.extend(saved.expanded.into_iter().take(32));
                self.restore_selection = saved.selected;
                self.reload_keeping(window, cx);
            } else {
                self.list(path, window, cx);
                self.refresh_marks(cx);
            }
        }
        cx.notify();
    }

    pub fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.hidden = !self.hidden;
        // Remembered where the profile may be written.
        cx.global_mut::<Prefs>().settings.explorer_show_hidden = self.hidden;
        crate::prefs::remember("/terminal/explorerShowHidden", self.hidden.into(), cx);
        cx.notify();
    }

    pub fn show_search(&mut self, searching: bool, window: &mut Window, cx: &mut Context<Self>) {
        if searching && self.root.is_none() {
            return;
        }
        self.timeline = false;
        self.searching = searching;
        if searching {
            self.query.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    /// Run file work off the main thread; a newer request cancels it.
    fn run<T: Send + 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&str, Option<&RemoteTarget>, &AtomicBool) -> Result<T, String>
        + Send
        + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.ssh_context && (self.loading || self.remote.is_none()) {
            return;
        }
        let remote = self.remote.clone();
        self.stop.store(true, Ordering::Release);
        self.stop = Arc::default();
        let stop = self.stop.clone();
        let flag = stop.clone();
        self.loading = true;
        self.error = None;
        let job = cx.background_spawn(async move { work(&root, remote.as_ref(), &flag) });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(value) => done(this, value, window, cx),
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn list(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let (base, target) = (root.clone(), path.clone());
        let remote = self.remote.clone();
        let ssh_context = self.ssh_context;
        if ssh_context {
            if self.loading || remote.is_none() {
                return;
            }
            self.loading = true;
            self.error = None;
        }
        let scope = self.scope.clone();
        let stop = scope.clone();
        let source = remote.clone();
        let job = cx.background_spawn(async move {
            if let Some(remote) = remote {
                remote.list(&target, &stop)
            } else {
                debug_assert!(!ssh_context);
                explorer::list(&base, &target)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let listed = job.await;
            let _ = this.update_in(cx, |this, _, cx| {
                if scope.load(Ordering::Acquire) {
                    return;
                }
                if ssh_context {
                    this.loading = false;
                    if source.as_ref().is_some_and(|source| !source.is_current()) {
                        this.expanded.remove(&path);
                        cx.notify();
                        return;
                    }
                }
                // A single remote folder is one the user just opened.
                if ssh_context && listed.is_err() {
                    this.expanded.remove(&path);
                    this.error = listed.err();
                    cx.notify();
                    return;
                }
                let unread = this.unread.as_deref() == Some(path.as_str());
                this.listed(path.clone(), listed, cx);
                if unread {
                    this.unread = None;
                    this.slide(path, true, cx);
                }
            });
        })
        .detach();
    }

    fn toggle_folder(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.ssh_context && self.loading {
            return;
        }
        if self.expanded.remove(&path) {
            self.unread = None;
            self.slide(path, false, cx);
        } else {
            self.expanded.insert(path.clone());
            if self.listings.contains_key(&path) {
                self.slide(path.clone(), true, cx);
            } else {
                self.unread = Some(path.clone());
            }
            self.list(path, window, cx);
        }
        cx.notify();
    }

    fn slide(&mut self, path: String, open: bool, cx: &mut Context<Self>) {
        self.folds += 1;
        let done = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FOLD).await;
            let _ = this.update(cx, |this, cx| {
                this.fold = None;
                cx.notify();
            });
        });
        self.fold = Some(Fold {
            path,
            open,
            turn: self.folds,
            _done: done,
        });
        cx.notify();
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = None;
        self.reload_keeping(window, cx);
    }

    /// Read Git status off the main thread to color changed files and their folders.
    pub fn refresh_marks(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let remote = self.remote.clone();
        let cwd = root.clone();
        let scope = self.scope.clone();
        let stop = scope.clone();
        let job = cx.background_spawn(async move {
            let changes = match &remote {
                Some(target) => rakit_terminal::git::changed_paths_in(
                    rakit_terminal::git::Repository::Remote(target),
                    &stop,
                ),
                None => rakit_terminal::git::changed_paths(&cwd, &stop),
            }
            .unwrap_or_default();
            if changes.is_empty() {
                return changes;
            }
            let real = match &remote {
                Some(target) => target.resolved_cwd(&stop).ok().map(PathBuf::from),
                None => std::fs::canonicalize(&cwd).ok(),
            };
            match real {
                Some(real) => under_shown_root(changes, &real, &cwd),
                None => changes,
            }
        });
        cx.spawn(async move |this, cx| {
            let changes = job.await;
            let _ = this.update(cx, |this, cx| {
                if scope.load(Ordering::Acquire) {
                    return;
                }
                this.marks.clear();
                for (path, change) in changes {
                    let mark = match change.status.as_str() {
                        "Untracked" | "Added" | "Copied" => Mark::Added,
                        "Deleted" | "Unmerged" => Mark::Deleted,
                        "Ignored" => {
                            // Dimmed by itself; its parents are not changed by it.
                            this.marks.insert(path, Mark::Ignored);
                            continue;
                        }
                        _ => Mark::Modified,
                    };
                    let mut parent = Path::new(&path).parent();
                    while let Some(folder) = parent.filter(|folder| folder.starts_with(&root)) {
                        let slot = this
                            .marks
                            .entry(folder.to_string_lossy().into_owned())
                            .or_insert(mark);
                        *slot = (*slot).max(mark);
                        parent = folder.parent();
                    }
                    let slot = this.marks.entry(path).or_insert(mark);
                    *slot = (*slot).max(mark);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn select_file(&mut self, path: &str, cx: &mut Context<Self>) {
        // The row on show is the selected one, with its size in the footer.
        let entry = self
            .listings
            .values()
            .flat_map(|directory| &directory.entries)
            .find(|entry| entry.path == path)
            .cloned();
        if let Some(entry) = entry {
            self.select(entry, cx);
        }
    }

    pub fn open_file(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.select_file(&path, cx);
        let remote = self.remote.clone();
        self.preview.update(cx, |preview, cx| {
            if let Some(remote) = remote {
                preview.open_remote(remote, path, window, cx);
            } else if !self.ssh_context {
                preview.open(root, path, window, cx);
            }
        });
    }

    fn start_naming(&mut self, naming: Naming, window: &mut Window, cx: &mut Context<Self>) {
        if self.root.is_none() || self.selected.as_ref().is_some_and(|entry| entry.symlink) {
            return;
        }
        self.renaming = None;
        match naming {
            Naming::New => {
                if let Some(entry) = &self.selected {
                    self.folder = if entry.is_dir {
                        Some(entry.path.clone())
                    } else {
                        Path::new(&entry.path)
                            .parent()
                            .map(|parent| parent.to_string_lossy().into_owned())
                    };
                }
                self.show_name_input(naming, String::new(), window, cx);
            }
            Naming::Rename => {
                let Some(entry) = self.selected.clone() else {
                    return;
                };
                self.naming = None;
                self.identify(entry, window, cx, |this, entry, stamp, window, cx| {
                    let name = entry.name.clone();
                    this.renaming = Some((entry, stamp));
                    this.show_name_input(Naming::Rename, name, window, cx);
                });
            }
        }
    }

    fn show_name_input(
        &mut self,
        naming: Naming,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.naming = Some(naming);
        self.name.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.insert(initial, window, cx);
        });
        self.name.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Record what the entry is now, so the action that follows can refuse a changed one.
    fn identify(
        &mut self,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Entry, String, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let path = entry.path.clone();
        self.run(
            window,
            cx,
            move |root, remote, stop| match remote {
                Some(remote) => remote.prepare_file_action(&path, stop),
                None => explorer::identity(root, &path),
            },
            move |this, (stamp, is_dir), window, cx| {
                if is_dir != entry.is_dir {
                    this.error =
                        Some("File or folder changed. Refresh Explorer and try again.".into());
                    return;
                }
                then(this, entry, stamp, window, cx);
            },
        );
    }

    fn apply_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        let Some(naming) = self.naming.take() else {
            return;
        };
        let folder = self.folder.clone();
        let target = self.renaming.take().filter(|_| naming == Naming::Rename);
        let renamed = target.as_ref().map(|(entry, _)| entry.path.clone());
        if let Some(path) = &renamed
            && self
                .preview
                .read(cx)
                .has_edits_under(self.remote.as_ref(), path, cx)
        {
            self.error = Some("Save or discard preview edits before renaming.".into());
            cx.notify();
            return;
        }
        self.run(
            window,
            cx,
            move |root, remote, stop| match (naming, folder, target) {
                (Naming::New, Some(folder), _) => {
                    let (action, name) = name
                        .strip_suffix('/')
                        .map_or(("create", name.as_str()), |name| ("mkdir", name));
                    match remote {
                        Some(remote) => {
                            let (stamp, _) = remote.prepare_file_action(&folder, stop)?;
                            remote.mutate_file(action, &folder, &stamp, name, stop)
                        }
                        None if action == "mkdir" => {
                            explorer::create(root, &folder, &format!("{name}/"))
                        }
                        None => explorer::create(root, &folder, name),
                    }
                }
                (Naming::Rename, _, Some((entry, stamp))) => match remote {
                    Some(remote) => remote.mutate_file("rename", &entry.path, &stamp, &name, stop),
                    None => explorer::rename(root, &entry.path, &name, &stamp),
                },
                _ => Err("Nothing is selected.".into()),
            },
            move |this, (), window, cx| {
                if let Some(path) = renamed {
                    this.preview.update(cx, |preview, cx| {
                        preview.forget(this.remote.as_ref(), &path, window, cx)
                    });
                }
                this.reload(window, cx);
            },
        );
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self
            .selected
            .clone()
            .filter(|entry| !entry.symlink && self.root.as_deref() != Some(&entry.path))
        else {
            return;
        };
        if self
            .preview
            .read(cx)
            .has_edits_under(self.remote.as_ref(), &entry.path, cx)
        {
            self.error = Some("Save or discard preview edits before deleting.".into());
            cx.notify();
            return;
        }
        self.identify(entry, window, cx, Self::confirm_delete);
    }

    fn confirm_delete(
        &mut self,
        entry: Entry,
        stamp: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, button) = if self.remote.is_some() {
            ("Permanently delete this remote entry?", "Delete")
        } else {
            (
                t("Move to Trash. Restore manually from Trash if needed."),
                t("Move to Trash"),
            )
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            title,
            Some(&entry.path),
            &[t("Cancel"), button],
            cx,
        );
        let scope = self.scope.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if scope.load(Ordering::Acquire) {
                    return;
                }
                if this
                    .preview
                    .read(cx)
                    .has_edits_under(this.remote.as_ref(), &entry.path, cx)
                {
                    this.error = Some("Save or discard preview edits before deleting.".into());
                    cx.notify();
                    return;
                }
                let path = entry.path.clone();
                this.run(
                    window,
                    cx,
                    move |root, remote, stop| match remote {
                        Some(remote) => remote.mutate_file("delete", &path, &stamp, "", stop),
                        None => explorer::trash(root, &path, &stamp, stop),
                    },
                    move |this, (), window, cx| {
                        this.preview.update(cx, |preview, cx| {
                            preview.forget(this.remote.as_ref(), &entry.path, window, cx)
                        });
                        this.reload(window, cx);
                    },
                );
            });
        })
        .detach();
    }

    fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        if query.trim().is_empty() {
            return;
        }
        let (case, regex, hidden) = (self.case_sensitive, self.regex, self.hidden);
        self.matches = None;
        self.run(
            window,
            cx,
            move |root, remote, stop| match remote {
                Some(remote) => remote.content_search(&query, case, regex, hidden, stop),
                None => explorer::content_search(root, &query, case, regex, hidden, stop),
            },
            |this, matches, _, _| this.matches = Some(matches),
        );
    }

    fn insert_path(&mut self, cx: &mut Context<Self>) {
        if let Some(entry) = &self.selected {
            cx.emit(Event::Insert(quote(&entry.path), self.remote.clone()));
        }
    }
}
