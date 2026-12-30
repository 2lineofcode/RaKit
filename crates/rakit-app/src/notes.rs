//! The Notes page, ported from RaKit's `NotesPane.tsx` (3cab6227).
//!
//! All Markdown I/O runs on one serialized pipeline: pending drafts are written
//! first, then the requested folder operation. The page is kept while hidden.

mod actions;
mod ai;
mod dialogs;
mod document;
mod editor;
mod explorer;
#[cfg_attr(target_os = "linux", path = "notes/menu_linux.rs")]
pub(crate) mod native_menu;
mod persistence;
mod render;
mod rich;
mod table;
#[cfg(test)]
mod tests;
mod wiki;

use crate::icons::{icon, icon_button};
use crate::motion::Motion;
use crate::prefs::{Prefs, ui_text};
use crate::ui::{
    Enabled, GAP, Kind as Tone, badge, between_cards, button, card, dialog as dialog_panel,
    dialog_button, dialog_footer, dialog_header, icon_segment, primary_button, scrim, segmented,
};
use editor::{NoteEditor, Session};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    input::{Input, InputEvent, InputState},
    text::{TextView, TextViewStyle},
};
use rakit_core::{
    DataDir,
    i18n::{t, tf},
    keybindings,
    notes::{self, Data, Folder, Item, Kind, Note, Vault, Workspace},
    theme::Theme,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};
use unicode_segmentation::UnicodeSegmentation;

pub const CONTEXT: &str = "Notes";
const SESSIONS: usize = 20;
const SIDEBAR: f32 = 240.;
const SIDEBAR_MAX: f32 = 420.;

actions!(notes, [NewNote, ToggleReading, SearchNotes, SaveNotes]);

/// Titles and folder paths for the Command Palette. A separate scan numbers
/// notes on its own, so the path and title identify one.
pub(crate) fn palette_entries(data: &DataDir) -> Vec<(Vec<String>, String)> {
    let Ok(workspace) = Vault::new(data.root().join("notes")).workspace() else {
        return Vec::new();
    };
    let mut entries: Vec<_> = workspace
        .notes
        .iter()
        .map(|note| {
            (
                explorer::folder_path(note.folder_id, &workspace.folders),
                note.title.clone(),
            )
        })
        .collect();
    entries.sort();
    entries
}

actions!(notes_view, [ToggleSidebar]);

pub fn bind(cx: &mut App) {
    editor::bind(cx);
}

pub enum Event {
    /// A quit that waited for the drafts may now continue.
    Saved,
    SaveFailed,
    Command(String),
}

/// What a folder operation changed.
enum Outcome {
    Workspace(Workspace),
    Created(Note, Workspace),
    Imported(Workspace),
}

type Operation = Box<dyn FnOnce(&mut Vault) -> Result<Outcome, String> + Send>;

enum Dialog {
    Delete(Vec<Item>),
    Runbook(String),
    Name {
        /// `None` creates a folder.
        item: Option<Item>,
        parent: Option<i64>,
        input: Entity<InputState>,
        _events: Subscription,
    },
    Import {
        data: Arc<Data>,
        issue: Option<String>,
    },
    Ai(Box<ai::Dialog>),
}

pub struct NotesView {
    sidebar_slot: crate::motion::Reveal,
    vault: Arc<Mutex<Vault>>,
    data: DataDir,
    writable: bool,
    notes: Vec<Note>,
    folders: Vec<Folder>,
    backlinks: HashSet<i64>,
    link_names: HashMap<i64, String>,
    link_page: usize,
    indexing: Option<Task<()>>,
    revision: String,
    loaded: bool,
    selected: Option<i64>,
    restore_note: Option<(i64, usize)>,
    saved_titles: HashMap<i64, String>,
    pending: Vec<Note>,
    operation: Option<Operation>,
    running: bool,
    failed: bool,
    version: u64,
    quit_wait: Option<Task<()>>,
    /// "New note" arrived before the workspace was read.
    create_pending: bool,
    /// A note the palette asked for before the folder was read.
    open_pending: Option<(Vec<String>, String)>,
    shortcuts: keybindings::Overrides,
    resize_focus: FocusHandle,
    /// The key being handled is auto-repeating.
    held: bool,
    debounce: Option<Task<()>>,
    error: Option<String>,
    editor: Entity<NoteEditor>,
    sessions: VecDeque<(i64, Session)>,
    title: Entity<InputState>,
    search: Entity<InputState>,
    reading: bool,
    live: bool,
    sidebar: bool,
    width: f32,
    resizing: bool,
    visible: bool,
    refresh: Option<Task<()>>,
    explorer: explorer::State,
    dialog: Option<Dialog>,
    focus: FocusHandle,
    _events: Vec<Subscription>,
}

impl EventEmitter<Event> for NotesView {}

impl NotesView {
    pub fn new(data: &DataDir, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(NoteEditor::new);
        let title = cx.new(|cx| InputState::new(window, cx).placeholder(t("Untitled note")));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Search notes…")));
        let explorer = explorer::State::new(cx);
        let events = vec![
            cx.on_focus(&explorer.focus, window, Self::sync_tree_focus),
            cx.subscribe_in(&editor, window, |view, _, event, window, cx| match event {
                editor::Event::Changed(body) => view.edit_body(body.clone(), window, cx),
                editor::Event::Follow(title) => view.follow(title, window, cx),
                editor::Event::Command(command) => cx.emit(Event::Command(command.clone())),
                editor::Event::TooLarge => {
                    view.error = Some(
                        "Notes support up to 64 KiB of Markdown each, without null characters."
                            .into(),
                    );
                    cx.notify();
                }
                editor::Event::Menu(position) => view.editor_menu(*position, window, cx),
            }),
            cx.subscribe_in(&title, window, |view, _, event, window, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    view.commit_title(window, cx);
                }
            }),
            cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        let mut view = Self {
            vault: Arc::new(Mutex::new(Vault::new(data.root().join("notes")))),
            writable: data.is_writable(),
            data: data.clone(),
            notes: Vec::new(),
            folders: Vec::new(),
            backlinks: HashSet::new(),
            link_names: HashMap::new(),
            link_page: 0,
            indexing: None,
            revision: String::new(),
            loaded: false,
            selected: None,
            restore_note: None,
            saved_titles: HashMap::new(),
            pending: Vec::new(),
            operation: None,
            running: false,
            failed: false,
            version: 0,
            quit_wait: None,
            create_pending: false,
            open_pending: None,
            shortcuts: Default::default(),
            resize_focus: cx.focus_handle().tab_stop(true),
            held: false,
            debounce: None,
            error: None,
            editor,
            sessions: VecDeque::new(),
            title,
            search,
            reading: false,
            live: true,
            sidebar: true,
            sidebar_slot: Default::default(),
            width: SIDEBAR,
            resizing: false,
            visible: false,
            refresh: None,
            explorer,
            dialog: None,
            focus: cx.focus_handle(),
            _events: events,
        };
        view.load(window, cx);
        view
    }

    pub fn set_visible(&mut self, visible: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.refresh = None;
        if !visible {
            self.explorer.menu = None;
            // AI work and an unconfirmed import do not outlive the page.
            if matches!(
                self.dialog,
                Some(Dialog::Ai(_) | Dialog::Import { .. } | Dialog::Runbook(_))
            ) {
                self.dialog = None;
            }
            self.commit_title(window, cx);
            self.flush(window, cx);
            return;
        }
        // External changes are picked up every two seconds while visible.
        self.refresh = Some(cx.spawn_in(window, async move |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if view
                    .update_in(cx, |view, window, cx| view.poll(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        self.poll(window, cx);
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_some() && !self.reading {
            window.focus(&self.editor.read(cx).focus_handle(), cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }

    /// Command Palette's choice of one note.
    pub fn open_note(
        &mut self,
        path: Vec<String>,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_pending = Some((path, title));
        if self.loaded {
            self.open_requested(window, cx);
        }
    }

    fn open_requested(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((path, title)) = self.open_pending.take() else {
            return;
        };
        let found = self.notes.iter().find(|note| {
            note.title == title && explorer::folder_path(note.folder_id, &self.folders) == path
        });
        match found.map(|note| note.id) {
            Some(id) => self.open(Some(id), window, cx),
            None => self.error = Some("This note no longer exists.".into()),
        }
        cx.notify();
    }

    /// Command Palette's "New note", next to the open one.
    pub fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loaded {
            let folder = self.note().and_then(|note| note.folder_id);
            self.create(folder, window, cx);
        } else {
            self.create_pending = true;
        }
    }

    /// A button's name with its shortcut, when it has one.
    fn tooltip(&self, label: &'static str, action: &str) -> String {
        let chord = keybindings::shortcut_label(&self.shortcuts, action);
        if chord.is_empty() {
            t(label).to_owned()
        } else {
            format!("{}  {chord}", t(label))
        }
    }

    pub fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub(crate) fn restore_view(
        &mut self,
        saved: crate::workspace::state::Notes,
        cx: &mut Context<Self>,
    ) {
        self.restore_note = saved.note.map(|note| (note, saved.cursor));
        self.sidebar = saved.sidebar;
        self.width = saved.width.clamp(160., SIDEBAR_MAX);
        self.reading = saved.reading;
        self.live = saved.live;
        self.explorer.expanded = saved.expanded.into_iter().take(256).collect();
        self.editor
            .update(cx, |editor, cx| editor.set_live(saved.live, cx));
    }

    pub(crate) fn saved_view(&self, cx: &App) -> crate::workspace::state::Notes {
        let mut expanded: Vec<_> = self.explorer.expanded.iter().copied().collect();
        expanded.sort_unstable();
        expanded.truncate(256);
        let (note, cursor) = self
            .restore_note
            .map(|(id, cursor)| (Some(id), cursor))
            .unwrap_or_else(|| (self.selected, self.editor.read(cx).selection().end));
        crate::workspace::state::Notes {
            note,
            cursor,
            sidebar: self.sidebar,
            width: self.width,
            reading: self.reading,
            live: self.live,
            expanded,
        }
    }

    fn busy(&self) -> bool {
        !self.loaded || self.operation.is_some()
    }

    fn note(&self) -> Option<&Note> {
        self.notes
            .iter()
            .find(|note| Some(note.id) == self.selected)
    }

    fn show_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self
            .note()
            .map(|note| note.title.clone())
            .unwrap_or_default();
        if self.title.read(cx).value() != title.as_str() {
            self.title
                .update(cx, |input, cx| input.set_value(title, window, cx));
        }
    }

    fn open(&mut self, id: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected == id && id.is_some() {
            return;
        }
        self.commit_title(window, cx);
        self.flush(window, cx);
        if matches!(self.dialog, Some(Dialog::Ai(_))) {
            self.dialog = None;
        }
        if let Some(previous) = self.selected {
            let session = self.editor.read(cx).session();
            self.sessions.retain(|(id, _)| *id != previous);
            self.sessions.push_back((previous, session));
            if self.sessions.len() > SESSIONS {
                self.sessions.pop_front();
            }
        }
        self.selected = id;
        let body = self
            .note()
            .map(|note| note.body.clone())
            .unwrap_or_default();
        // Undo and cursor survive switching notes while the text is unchanged.
        let session = self
            .sessions
            .iter()
            .position(|(other, session)| Some(*other) == id && session.text == body)
            .and_then(|index| self.sessions.remove(index))
            .map(|(_, session)| session)
            .unwrap_or_else(|| Session::new(body));
        let read_only = !self.writable;
        self.editor.update(cx, |editor, cx| {
            editor.read_only = read_only;
            editor.open(session, cx);
        });
        if let Some(id) = id {
            self.explorer.select_note(id, &self.notes, &self.folders);
        }
        self.show_title(window, cx);
        self.refresh_links(cx);
        cx.notify();
    }

    fn toggle_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.note().is_none() {
            return;
        }
        self.reading = !self.reading;
        self.focus(window, cx);
        cx.notify();
    }

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar = !self.sidebar;
        // Never leave the keyboard in a hidden tree.
        if !self.sidebar {
            self.focus(window, cx);
        }
        cx.notify();
    }

    /// Live preview, Markdown source, or the reading view.
    fn set_mode(&mut self, reading: bool, live: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !reading && self.live != live {
            self.live = live;
            self.editor
                .update(cx, |editor, cx| editor.set_live(live, cx));
        }
        if self.reading != reading {
            self.toggle_reading(window, cx);
        }
        cx.notify();
    }
}

/// Backend errors are English keys; translate the ones the table knows.
fn t_owned(message: &str) -> String {
    rakit_core::i18n::translate(message)
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

/// RaKit's document column: at most 760px, with room that follows the window.
fn column(window: &Window) -> Div {
    let width = f32::from(window.viewport_size().width);
    let side = if width <= 760. {
        64.
    } else {
        (width * 0.04).clamp(64., 72.)
    };
    div()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(760. + side * 2.))
        .mx_auto()
        .px(px(side))
        .pt(px(28.))
        .pb(px(16.))
}

fn title_field(title: &Entity<InputState>, disabled: bool, theme: Theme) -> Div {
    div()
        .flex_none()
        .w_full()
        .mb(px(18.))
        .text_size(px(25.))
        .line_height(relative(1.4))
        .font_weight(FontWeight(650.))
        .text_color(rgb(theme.heading))
        .cursor_text()
        // Clicks in the title must not move the note's cursor.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(
            Input::new(title)
                .appearance(false)
                .disabled(disabled)
                .px_0()
                .h(px(35.))
                .text_size(px(25.)),
        )
}

/// Folders opened in the tree survive a rescan.
pub(crate) type Expanded = HashSet<i64>;
