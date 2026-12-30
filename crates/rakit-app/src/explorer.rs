//! File tree and Global Search for the active pane's folder.

mod actions;
mod listings;
mod marks;
mod navigation;
mod roots;
mod search;
#[cfg(test)]
mod tests;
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
                    this.open_found_file(window, cx);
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
}
