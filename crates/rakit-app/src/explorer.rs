//! File tree, preview and edit, and Global Search for the active pane's folder.

pub(crate) mod view;

use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use rakit_terminal::explorer::{self, Directory, Entry, Matches, Preview};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const IMAGES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "svg"];

/// How a file differs from the last commit.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Modified,
    Added,
    Deleted,
    Ignored,
}

pub enum Event {
    Close,
    /// Show the Command Timeline of the active pane.
    Timeline,
    /// Put a quoted path into the composer.
    Insert(String),
}

impl EventEmitter<Event> for Explorer {}

#[derive(Clone, Copy, PartialEq)]
enum Naming {
    New,
    Rename,
}

struct Open {
    path: String,
    /// The text on disk when it was read, used to detect outside changes.
    original: String,
    editable: bool,
    image: bool,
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
    open: Option<Open>,
    preview: Entity<TextareaState>,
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
    _events: [Subscription; 2],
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
        let events = [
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
            open: None,
            preview: cx.new(|cx| TextareaState::new(window, cx)),
            name,
            naming: None,
            query,
            searching: false,
            case_sensitive: false,
            regex: false,
            matches: None,
            hidden: false,
            width: 224.,
            loading: false,
            error: None,
            stop: Arc::default(),
            _events: events,
        }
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
        self.close_preview(cx);
        if let Some(path) = root {
            self.list(path, window, cx);
            self.refresh_marks(cx);
        }
        cx.notify();
    }

    pub fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.hidden = !self.hidden;
        cx.notify();
    }

    pub fn close_preview(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        cx.notify();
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
                        this.listings.insert(path, directory);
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
                        "Untracked" | "Added" => Mark::Added,
                        "Deleted" => Mark::Deleted,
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
                        if *slot != mark {
                            *slot = Mark::Modified;
                        }
                        parent = folder.parent();
                    }
                    this.marks.insert(path, mark);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_file(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let image = Path::new(&path)
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| IMAGES.contains(&extension.to_ascii_lowercase().as_str()));
        if image {
            self.open = Some(Open {
                path,
                original: String::new(),
                editable: false,
                image: true,
            });
            cx.notify();
            return;
        }
        let target = path.clone();
        self.run(
            window,
            cx,
            move |root, _| explorer::preview(root, &target),
            move |this, preview: Preview, window, cx| {
                this.preview.update(cx, |editor, cx| {
                    editor.set_value(preview.text.clone(), window, cx)
                });
                this.open = Some(Open {
                    path,
                    original: preview.text,
                    editable: !preview.truncated,
                    image: false,
                });
            },
        );
    }

    /// ⌘S in the preview.
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.open.as_ref().filter(|open| open.editable) else {
            return;
        };
        let (path, expected) = (open.path.clone(), open.original.clone());
        let text = self.preview.read(cx).value().to_string();
        let saved = text.clone();
        self.run(
            window,
            cx,
            move |root, _| explorer::save(root, &path, &expected, &text),
            move |this, (), _, cx| {
                this.refresh_marks(cx);
                if let Some(open) = &mut this.open {
                    open.original = saved;
                }
            },
        );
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
        self.run(
            window,
            cx,
            move |root, _| match (naming, folder, selected) {
                (Naming::New, Some(folder), _) => explorer::create(root, &folder, &name),
                (Naming::Rename, _, Some(entry)) => explorer::rename(root, &entry.path, &name),
                _ => Err("Nothing is selected.".into()),
            },
            |this, (), window, cx| {
                this.open = None;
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
            "Move to Trash?",
            Some(&entry.name),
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
                    move |root, stop| explorer::trash(root, &entry.path, stop),
                    |this, (), window, cx| {
                        this.open = None;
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
            .open
            .as_ref()
            .map(|open| open.path.clone())
            .or_else(|| self.selected.as_ref().map(|entry| entry.path.clone()))
        {
            cx.emit(Event::Insert(quote(&path)));
        }
    }
}
