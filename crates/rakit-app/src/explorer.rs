//! File tree and Global Search for the active pane's folder.

pub(crate) mod view;

use crate::{
    prefs::Prefs,
    preview::{self, FilePreview},
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState};
use rakit_core::{DataDir, settings};
use rakit_terminal::explorer::{self, Directory, Entry, Matches};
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
    Insert(String),
    /// Run `cd` to a folder in the active pane.
    Cd(String),
    /// Open a folder in a new tab.
    NewTab(String),
}

/// A row dragged out of the tree, onto a terminal.
pub struct DraggedPath {
    pub path: String,
    name: String,
    glyph: &'static str,
}

impl Render for DraggedPath {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        view::drag_chip(self.glyph, self.name.clone(), cx)
    }
}

impl EventEmitter<Event> for Explorer {}

#[derive(Clone, Copy, PartialEq)]
enum Naming {
    New,
    Rename,
}

pub struct Explorer {
    root: Option<String>,
    folder: Option<String>,
    /// Listings of the root and every folder that was opened.
    listings: HashMap<String, Directory>,
    expanded: HashSet<String>,
    /// Changed files, and the folders that contain them.
    marks: HashMap<String, Mark>,
    menu: Option<Point<Pixels>>,
    selected: Option<Entry>,
    /// The file preview; the workspace places it right of the terminals.
    pub preview: Entity<FilePreview>,
    name: Entity<InputState>,
    naming: Option<Naming>,
    query: Entity<InputState>,
    searching: bool,
    case_sensitive: bool,
    regex: bool,
    matches: Option<Matches>,
    hidden: bool,
    width: f32,
    loading: bool,
    error: Option<String>,
    stop: Arc<AtomicBool>,
    _events: [Subscription; 4],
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
        self.stop.store(true, Ordering::Release);
    }
}

fn quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

impl Explorer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("name, or folder/"));
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search in files"));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Search files…"));
        let preview = cx.new(FilePreview::new);
        let events = [
            cx.subscribe(&preview, |this, _, event, cx| {
                let preview::Event::Saved = event;
                this.refresh_marks(cx);
            }),
            cx.subscribe_in(&find, window, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    this.find_files(cx);
                }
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
            folder: None,
            listings: HashMap::new(),
            expanded: HashSet::new(),
            marks: HashMap::new(),
            menu: None,
            selected: None,
            preview,
            name,
            naming: None,
            query,
            searching: false,
            case_sensitive: false,
            regex: false,
            matches: None,
            hidden: Prefs::get(cx).settings.explorer_show_hidden,
            width: 224.,
            loading: false,
            error: None,
            stop: Arc::default(),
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
        if std::mem::replace(&mut self.revision, revision) != revision {
            self.reload_keeping(window, cx);
        }
    }

    /// Select a row and measure what it holds.
    fn select(&mut self, entry: Entry, cx: &mut Context<Self>) {
        if let Some((stop, _)) = self.measuring.take() {
            stop.store(true, Ordering::Release);
        }
        self.size = None;
        if let Some(root) = self.root.clone() {
            let path = entry.path.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let flag = stop.clone();
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                let size = cx
                    .background_spawn(async move { explorer::size(&root, &path, &flag).ok() })
                    .await;
                let _ = this.update(cx, |this, cx| {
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
        self.finding = finding;
        self.found = None;
        self.seeking = None;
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
        let Some(root) = self.root.clone().filter(|_| !query.is_empty()) else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let found = cx
                .background_spawn(async move { explorer::search(&root, &query, false, &flag).ok() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.found = found;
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
        self.run(
            window,
            cx,
            move |root, stop| explorer::import(root, &folder, &paths, stop),
            |this, (), window, cx| this.reload_keeping(window, cx),
        );
    }

    fn reload_keeping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut open: Vec<_> = self.expanded.iter().cloned().collect();
        open.extend(self.root.clone());
        for path in open {
            self.list(path, window, cx);
        }
        self.refresh_marks(cx);
    }

    pub fn set_root(&mut self, root: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.root == root {
            return;
        }
        self.stop.store(true, Ordering::Release);
        self.root = root.clone();
        self.folder = root.clone();
        self.listings.clear();
        self.expanded.clear();
        self.marks.clear();
        self.selected = None;
        self.matches = None;
        self.error = None;
        self.loading = false;
        if let Some(path) = root {
            self.list(path, window, cx);
            self.refresh_marks(cx);
        }
        cx.notify();
    }

    pub fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.hidden = !self.hidden;
        // Remembered where the profile may be written.
        if let Ok(data) = DataDir::from_env()
            && data.is_isolated()
            && let Ok(updated) =
                settings::update(&data, "/terminal/explorerShowHidden", self.hidden.into())
        {
            cx.global_mut::<Prefs>().settings = updated;
        }
        cx.notify();
    }

    pub fn close_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview
            .update(cx, |preview, cx| preview.close(window, cx));
    }

    pub fn show_search(&mut self, searching: bool, window: &mut Window, cx: &mut Context<Self>) {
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
        work: impl FnOnce(&str, &AtomicBool) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.stop.store(true, Ordering::Release);
        self.stop = Arc::default();
        let stop = self.stop.clone();
        let flag = stop.clone();
        self.loading = true;
        self.error = None;
        let job = cx.background_spawn(async move { work(&root, &flag) });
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
        let job = cx.background_spawn(async move { explorer::list(&base, &target) });
        cx.spawn_in(window, async move |this, cx| {
            let listed = job.await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.root.as_deref() != Some(root.as_str()) {
                    return;
                }
                match listed {
                    Ok(directory) => {
                        // A file opened before its folder was read is selected now.
                        let shown = this.preview.read(cx).path();
                        let entry = shown.filter(|_| this.selected.is_none()).and_then(|shown| {
                            directory
                                .entries
                                .iter()
                                .find(|entry| entry.path == shown)
                                .cloned()
                        });
                        this.listings.insert(path, directory);
                        if let Some(entry) = entry {
                            this.select(entry, cx);
                        }
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_folder(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.expanded.remove(&path) {
            self.expanded.insert(path.clone());
            self.list(path, window, cx);
        }
        cx.notify();
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut open: Vec<_> = self.expanded.iter().cloned().collect();
        open.extend(self.root.clone());
        self.selected = None;
        for path in open {
            self.list(path, window, cx);
        }
        self.refresh_marks(cx);
    }

    /// Read Git status off the main thread to color changed files and their folders.
    pub fn refresh_marks(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let cwd = root.clone();
        let job = cx.background_spawn(async move {
            rakit_terminal::git::changed_paths(&cwd, &AtomicBool::new(false)).unwrap_or_default()
        });
        cx.spawn(async move |this, cx| {
            let changes = job.await;
            let _ = this.update(cx, |this, cx| {
                if this.root.as_deref() != Some(root.as_str()) {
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

    pub fn open_file(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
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
        self.preview
            .update(cx, |preview, cx| preview.open(root, path, window, cx));
    }

    fn start_naming(&mut self, naming: Naming, window: &mut Window, cx: &mut Context<Self>) {
        let initial = match naming {
            Naming::New => String::new(),
            Naming::Rename => match &self.selected {
                Some(entry) => entry.name.clone(),
                None => return,
            },
        };
        self.naming = Some(naming);
        if naming == Naming::New
            && let Some(entry) = &self.selected
        {
            self.folder = if entry.is_dir {
                Some(entry.path.clone())
            } else {
                Path::new(&entry.path)
                    .parent()
                    .map(|parent| parent.to_string_lossy().into_owned())
            };
        }
        self.name.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.insert(initial, window, cx);
        });
        self.name.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn apply_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        let Some(naming) = self.naming.take() else {
            return;
        };
        let (folder, selected) = (self.folder.clone(), self.selected.clone());
        let renamed = selected
            .as_ref()
            .filter(|_| naming == Naming::Rename)
            .map(|entry| entry.path.clone());
        self.run(
            window,
            cx,
            move |root, _| match (naming, folder, selected) {
                (Naming::New, Some(folder), _) => explorer::create(root, &folder, &name),
                (Naming::Rename, _, Some(entry)) => explorer::rename(root, &entry.path, &name),
                _ => Err("Nothing is selected.".into()),
            },
            move |this, (), window, cx| {
                if let Some(path) = renamed {
                    this.preview
                        .update(cx, |preview, cx| preview.forget(&path, cx));
                }
                this.reload(window, cx);
            },
        );
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.selected.clone() else {
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            "Move to Trash. Restore manually from Trash if needed.",
            Some(&entry.path),
            &["Cancel", "Move to Trash"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.run(
                    window,
                    cx,
                    {
                        let path = entry.path.clone();
                        move |root, stop| explorer::trash(root, &path, stop)
                    },
                    move |this, (), window, cx| {
                        this.preview
                            .update(cx, |preview, cx| preview.forget(&entry.path, cx));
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
            move |root, stop| explorer::content_search(root, &query, case, regex, hidden, stop),
            |this, matches, _, _| this.matches = Some(matches),
        );
    }

    fn insert_path(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self
            .preview
            .read(cx)
            .path()
            .or_else(|| self.selected.as_ref().map(|entry| entry.path.clone()))
        {
            cx.emit(Event::Insert(quote(&path)));
        }
    }
}
