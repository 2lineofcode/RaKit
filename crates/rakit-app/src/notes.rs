//! The Notes page, ported from RaKit's `NotesPane.tsx` (3cab6227).
//!
//! All Markdown I/O runs on one serialized pipeline: pending drafts are written
//! first, then the requested folder operation. The page is kept while hidden.

mod ai;
mod document;
mod editor;
mod explorer;
#[cfg_attr(target_os = "linux", path = "notes/menu_linux.rs")]
pub(crate) mod native_menu;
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

    fn clean(&self) -> bool {
        self.pending.is_empty() && !self.running
    }

    /// Save before quitting; `false` means `Event::Saved` or `SaveFailed` follows.
    pub fn ready_to_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.commit_title(window, cx);
        if self.clean() {
            return true;
        }
        if self.quit_wait.is_none() {
            self.quit_wait = Some(cx.spawn_in(window, async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(60))
                    .await;
                let _ = view.update_in(cx, |view, _, _| {
                    view.quit_wait = None;
                });
            }));
        }
        self.flush(window, cx);
        false
    }

    fn busy(&self) -> bool {
        !self.loaded || self.operation.is_some()
    }

    fn note(&self) -> Option<&Note> {
        self.notes
            .iter()
            .find(|note| Some(note.id) == self.selected)
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        let vault = self.vault.clone();
        let data = self.data.clone();
        let task = cx.background_spawn(async move {
            let shortcuts = keybindings::parse_overrides(keybindings::read(&data).as_deref());
            let workspace = vault
                .lock()
                .map_err(|_| "Notes workspace unavailable.".to_owned())
                .and_then(|mut vault| {
                    vault.initialize()?;
                    vault.workspace()
                });
            (shortcuts.unwrap_or_default(), workspace)
        });
        cx.spawn_in(window, async move |view, cx| {
            let (shortcuts, result) = task.await;
            let _ = view.update(cx, |view, _| view.shortcuts = shortcuts);
            let _ = view.update_in(cx, |view, window, cx| match result {
                Ok(workspace) => {
                    view.loaded = true;
                    view.apply(workspace, window, cx);
                    if std::mem::take(&mut view.create_pending) {
                        view.create(None, window, cx);
                    }
                    view.open_requested(window, cx);
                }
                Err(error) => {
                    view.error = Some(error);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.loaded
            || !self.clean()
            || self.operation.is_some()
            || self.dialog.is_some()
            || self.title_draft(cx).is_some()
            || !window.is_window_active()
        {
            return;
        }
        let vault = self.vault.clone();
        let revision = self.revision.clone();
        let version = self.version;
        let task = cx.background_spawn(async move {
            vault
                .lock()
                .map_err(|_| "Notes workspace unavailable.".to_owned())?
                .refresh(Some(&revision))
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |view, window, cx| {
                // A late reply never replaces a newer draft.
                if view.version != version || !view.clean() || view.title_draft(cx).is_some() {
                    return;
                }
                match result {
                    Ok(Some(workspace)) => view.apply(workspace, window, cx),
                    Ok(None) => {}
                    Err(error) => {
                        view.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn apply(&mut self, workspace: Workspace, window: &mut Window, cx: &mut Context<Self>) {
        self.revision = workspace.revision;
        self.saved_titles = workspace
            .notes
            .iter()
            .map(|note| (note.id, note.title.clone()))
            .collect();
        self.explorer
            .reconcile(&workspace.notes, &workspace.folders, &self.folders);
        self.notes = workspace.notes;
        self.folders = workspace.folders;
        let selected = self
            .selected
            .filter(|id| self.notes.iter().any(|note| note.id == *id));
        match selected {
            Some(_) => {
                if let Some(body) = self.note().map(|note| note.body.clone()) {
                    self.editor
                        .update(cx, |editor, cx| editor.refresh(&body, cx));
                }
                self.show_title(window, cx);
                self.refresh_links(cx);
            }
            None => {
                self.selected = None;
                let saved = self
                    .restore_note
                    .take()
                    .filter(|(id, _)| self.notes.iter().any(|note| note.id == *id));
                let selected = saved
                    .map(|(id, _)| id)
                    .or_else(|| self.notes.first().map(|note| note.id));
                self.open(selected, window, cx);
                if let Some((_, cursor)) = saved {
                    self.editor
                        .update(cx, |editor, cx| editor.restore_cursor(cursor, cx));
                }
            }
        }
        cx.notify();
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

    fn put(&mut self, note: Note, window: &mut Window, cx: &mut Context<Self>) {
        self.version += 1;
        match self.pending.iter_mut().find(|other| other.id == note.id) {
            Some(other) => *other = note,
            None => self.pending.push(note),
        }
        if self.failed || self.running || self.debounce.is_some() {
            return;
        }
        // Edits within 200 ms share one write; typing does not extend it.
        self.debounce = Some(cx.spawn_in(window, async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.debounce = None;
                view.run(window, cx);
            });
        }));
    }

    fn edit_body(&mut self, body: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable {
            return;
        }
        let Some(note) = self
            .notes
            .iter_mut()
            .find(|note| Some(note.id) == self.selected)
        else {
            return;
        };
        self.link_page = 0;
        note.body = body;
        note.updated_at = now();
        let note = note.clone();
        self.error = None;
        self.put(note, window, cx);
        cx.notify();
    }

    /// Write every draft now.
    fn flush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.debounce = None;
        self.failed = false;
        self.run(window, cx);
    }

    fn operate(&mut self, operation: Operation, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.writable {
            return;
        }
        self.commit_title(window, cx);
        self.error = None;
        self.operation = Some(operation);
        self.flush(window, cx);
        cx.notify();
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running || (self.pending.is_empty() && self.operation.is_none()) {
            return;
        }
        self.running = true;
        let drafts = std::mem::take(&mut self.pending);
        // The operation stays visible as busy until the reply.
        let operation = self.operation.replace(Box::new(|_| Err(String::new())));
        let had_operation = operation.is_some();
        if !had_operation {
            self.operation = None;
        }
        let vault = self.vault.clone();
        let task = cx.background_spawn(async move {
            let mut saved = Vec::new();
            let mut left = Vec::new();
            let mut outcome = None;
            let mut error = None;
            match vault.lock() {
                Ok(mut vault) => {
                    let mut drafts = drafts.into_iter();
                    for draft in drafts.by_ref() {
                        match vault.save(&draft) {
                            Ok(note) => saved.push((note, draft)),
                            Err(message) => {
                                error = Some(message);
                                left.push(draft);
                                break;
                            }
                        }
                    }
                    left.extend(drafts);
                    if error.is_none()
                        && let Some(operation) = operation
                    {
                        match operation(&mut vault) {
                            Ok(done) => outcome = Some(done),
                            Err(message) => error = Some(message),
                        }
                    }
                }
                Err(_) => {
                    left = drafts;
                    error = Some("Notes workspace unavailable.".into());
                }
            }
            (saved, left, outcome, error)
        });
        cx.spawn_in(window, async move |view, cx| {
            let (saved, left, outcome, error) = task.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.finish(saved, left, outcome, error, had_operation, window, cx)
            });
        })
        .detach();
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(
        &mut self,
        saved: Vec<(Note, Note)>,
        left: Vec<Note>,
        outcome: Option<Outcome>,
        error: Option<String>,
        had_operation: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.running = false;
        self.version += 1;
        if had_operation {
            self.operation = None;
        }
        for (note, submitted) in saved {
            self.saved_titles.insert(note.id, note.title.clone());
            if let Some(draft) = self.pending.iter_mut().find(|draft| draft.id == note.id) {
                draft.revision = note.revision.clone();
            }
            if let Some(row) = self.notes.iter_mut().find(|row| row.id == note.id) {
                if row.title == submitted.title && row.body == submitted.body {
                    *row = note;
                } else {
                    row.revision = note.revision;
                }
            }
        }
        if let Some(error) = error {
            // A failed action is not retried behind the user's back.
            self.operation = None;
            // Keep every unsaved draft, preferring newer edits.
            for draft in left {
                if !self.pending.iter().any(|other| other.id == draft.id) {
                    self.pending.push(draft);
                }
            }
            self.failed = !self.pending.is_empty();
            self.error = Some(error);
            if self.quit_wait.take().is_some() {
                cx.emit(Event::SaveFailed);
            }
            cx.notify();
            return;
        }
        self.failed = false;
        match outcome {
            Some(Outcome::Workspace(workspace)) => {
                self.dialog = None;
                self.apply(workspace, window, cx);
            }
            Some(Outcome::Imported(workspace)) => {
                self.dialog = None;
                let first = workspace
                    .notes
                    .iter()
                    .filter(|note| !self.notes.iter().any(|old| old.id == note.id))
                    .map(|note| note.id)
                    .min();
                self.apply(workspace, window, cx);
                self.open(first.or(self.selected), window, cx);
                self.clear_search(window, cx);
            }
            Some(Outcome::Created(note, workspace)) => {
                self.dialog = None;
                let id = note.id;
                self.apply(workspace, window, cx);
                self.reading = false;
                self.open(Some(id), window, cx);
                self.clear_search(window, cx);
                self.title.update(cx, |title, cx| title.focus(window, cx));
            }
            None => {}
        }
        if !self.pending.is_empty() || self.operation.is_some() {
            self.run(window, cx);
        } else if self.quit_wait.take().is_some() {
            cx.emit(Event::Saved);
        }
        cx.notify();
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
    }

    /// The title being typed, when it differs from the note.
    fn title_draft(&self, cx: &App) -> Option<String> {
        let note = self.note()?;
        let value = self.title.read(cx).value().to_string();
        (value != note.title).then_some(value)
    }

    fn commit_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.title_draft(cx) else {
            return;
        };
        let value: String = draft
            .chars()
            .filter(|c| !c.is_control())
            .take(160)
            .collect();
        let value = value.trim();
        let Some(index) = self
            .notes
            .iter()
            .position(|note| Some(note.id) == self.selected)
        else {
            return;
        };
        let id = self.notes[index].id;
        // An empty title returns to the last one that reached the disk.
        let value = if value.is_empty() {
            self.saved_titles
                .get(&id)
                .cloned()
                .unwrap_or_else(|| self.notes[index].title.clone())
        } else {
            value.to_owned()
        };
        let changed = value != self.notes[index].title && self.writable;
        if changed {
            self.notes[index].title = value;
            self.refresh_links(cx);
            self.notes[index].updated_at = now();
            let note = self.notes[index].clone();
            self.put(note, window, cx);
            self.flush(window, cx);
        }
        self.show_title(window, cx);
        cx.notify();
    }

    pub fn command_unavailable(&mut self, cx: &mut Context<Self>) {
        self.error = Some("Select an idle terminal with an empty composer.".into());
        cx.notify();
    }

    pub fn review_runbook(
        &mut self,
        commands: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.writable || self.dialog.is_some() {
            return;
        }
        self.error = None;
        if let Some(body) = document::runbook(commands) {
            self.dialog = Some(Dialog::Runbook(body));
            window.focus(&self.focus, cx);
        } else {
            self.error = Some(
                "Notes support up to 64 KiB of Markdown each, without null characters.".into(),
            );
        }
        cx.notify();
    }

    fn create(&mut self, folder: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        self.create_body(folder, String::new(), window, cx);
    }

    fn create_body(
        &mut self,
        folder: Option<i64>,
        body: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.notes.len() >= 200 {
            self.error = Some("You can save up to 200 notes.".into());
            cx.notify();
            return;
        }
        self.operate(
            Box::new(move |vault| {
                let (note, workspace) = vault.create_document(folder, None, &body)?;
                Ok(Outcome::Created(note, workspace))
            }),
            window,
            cx,
        );
    }

    fn move_items(
        &mut self,
        items: Vec<Item>,
        folder: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(folder) = folder {
            self.explorer.expanded.insert(folder);
        }
        self.operate(
            Box::new(move |vault| vault.move_items(&items, folder).map(Outcome::Workspace)),
            window,
            cx,
        );
    }

    fn delete(&mut self, items: Vec<Item>, window: &mut Window, cx: &mut Context<Self>) {
        self.operate(
            Box::new(move |vault| vault.delete(&items).map(Outcome::Workspace)),
            window,
            cx,
        );
    }

    fn name_dialog(
        &mut self,
        item: Option<Item>,
        parent: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_title(window, cx);
        let value = match item {
            None => t("New folder").to_owned(),
            Some(Item {
                kind: Kind::Note,
                id,
            }) => self
                .notes
                .iter()
                .find(|note| note.id == id)
                .map(|note| note.title.clone())
                .unwrap_or_default(),
            Some(Item { id, .. }) => self
                .folders
                .iter()
                .find(|folder| folder.id == id)
                .map(|folder| folder.name.clone())
                .unwrap_or_default(),
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        let events = cx.subscribe_in(&input, window, |view, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                view.save_name(window, cx);
            }
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            window.dispatch_action(Box::new(gpui_kit::component::input::SelectAll), cx);
        });
        self.error = None;
        self.dialog = Some(Dialog::Name {
            item,
            parent,
            input,
            _events: events,
        });
        cx.notify();
    }

    fn save_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Name {
            item,
            parent,
            input,
            ..
        }) = &self.dialog
        else {
            return;
        };
        let (item, parent) = (*item, *parent);
        let name = input.read(cx).value().to_string();
        if name.trim().is_empty() {
            return;
        }
        let operation: Operation = match item {
            Some(Item {
                kind: Kind::Note,
                id,
            }) => {
                let Some(mut note) = self.notes.iter().find(|note| note.id == id).cloned() else {
                    return;
                };
                note.title = name;
                Box::new(move |vault| {
                    // Drafts were just written, so take the current revision.
                    let workspace = vault.workspace()?;
                    if let Some(current) = workspace.notes.iter().find(|n| n.id == note.id) {
                        note.revision.clone_from(&current.revision);
                        note.body.clone_from(&current.body);
                    }
                    vault.save(&note)?;
                    vault.workspace().map(Outcome::Workspace)
                })
            }
            _ => Box::new(move |vault| {
                vault.folder_save(item.map(|item| item.id), &name, parent)?;
                vault.workspace().map(Outcome::Workspace)
            }),
        };
        self.operate(operation, window, cx);
    }

    fn import_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.writable {
            return;
        }
        self.commit_title(window, cx);
        self.flush(window, cx);
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t("Import folder").into()),
        });
        let vault = self.vault.clone();
        cx.spawn_in(window, async move |view, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let scanned = cx
                .background_spawn(async move {
                    let data = notes::scan(&path)?;
                    let issue = vault
                        .lock()
                        .map_err(|_| "Notes workspace unavailable.".to_owned())?
                        .check_import(&data)
                        .err();
                    Ok::<_, String>((data, issue))
                })
                .await;
            let _ = view.update_in(cx, |view, _, cx| {
                match scanned {
                    // Leaving the page drops an unconfirmed preview.
                    Ok((data, issue)) if view.visible => {
                        view.dialog = Some(Dialog::Import {
                            data: Arc::new(data),
                            issue,
                        });
                    }
                    Ok(_) => {}
                    Err(error) => view.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        self.focus(window, cx);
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

    /// The folders of the open note, quiet, then its title.
    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar = !self.sidebar;
        // Never leave the keyboard in a hidden tree.
        if !self.sidebar {
            self.focus(window, cx);
        }
        cx.notify();
    }

    fn breadcrumb(&self, theme: Theme) -> Div {
        let row = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .overflow_hidden()
            .gap(px(4.));
        let Some(note) = self.note() else {
            return row.text_color(rgb(theme.muted)).child(t("Notes"));
        };
        let title = if note.title.trim().is_empty() {
            t("Untitled note").to_owned()
        } else {
            note.title.clone()
        };
        row.children(
            explorer::folder_path(note.folder_id, &self.folders)
                .into_iter()
                .flat_map(|name| {
                    [
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme.muted))
                            .child(name)
                            .into_any_element(),
                        icon("chevron-right", 11., theme.muted).into_any_element(),
                    ]
                }),
        )
        .child(
            div()
                .flex_none()
                .max_w(px(320.))
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.heading))
                .child(title),
        )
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

    fn header(&mut self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let failed_load = !self.loaded && self.error.is_some();
        let new_note = self.tooltip("New note", "notes:new");
        let reading_hint = self.tooltip("Reading view", "notes:preview");
        let sidebar_hint = crate::ui::shortcut_hint(
            t("Toggle note explorer"),
            &ToggleSidebar,
            CONTEXT,
            window,
            cx,
        );
        let note = self.note().is_some();
        let settings = &Prefs::get(cx).settings;
        let ai = settings.ai.enabled && settings.ai_features.notes && note && !self.reading;
        let shut = |id: &'static str, name: &'static str, label: String| {
            icon_button(id, name, label, theme)
        };
        let modes = [
            ("notes-mode-preview", "eye", "Preview", false, true),
            ("notes-mode-source", "code", "Source", false, false),
            ("notes-mode-read", "book", "Read", true, self.live),
        ];
        let modes =
            segmented(theme)
                .flex_none()
                .flex_nowrap()
                .children(modes.map(|(id, glyph, label, reading, live)| {
                    let selected = self.reading == reading && (reading || self.live == live);
                    let label = t(label);
                    let hint = if reading {
                        reading_hint.clone().into()
                    } else {
                        SharedString::from(label)
                    };
                    icon_segment(id, glyph, label, hint, selected, theme).on_click(cx.listener(
                        move |view, _, window, cx| view.set_mode(reading, live, window, cx),
                    ))
                }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(44.))
            .px(px(10.))
            .child(
                shut(
                    "notes-sidebar",
                    if self.sidebar {
                        "panel-left"
                    } else {
                        "panel-left-open"
                    },
                    sidebar_hint,
                )
                .on_click(cx.listener(|view, _, window, cx| view.toggle_sidebar(window, cx))),
            )
            .when(!self.sidebar, |bar| {
                bar.child(shut("notes-new", "plus", new_note).on_click(cx.listener(
                    |view, _, window, cx| {
                        let folder = view.note().and_then(|note| note.folder_id);
                        view.create(folder, window, cx);
                    },
                )))
            })
            .child(self.breadcrumb(theme).ml(px(4.)))
            .when(self.failed, |bar| {
                bar.child(
                    div()
                        .flex_none()
                        .text_color(rgb(theme.warning))
                        .child(t("Unsaved changes")),
                )
                .child(
                    button("notes-retry", t("Retry"), theme)
                        .on_click(cx.listener(|view, _, window, cx| view.flush(window, cx))),
                )
            })
            .when(failed_load, |bar| {
                bar.child(
                    button("notes-load-retry", t("Retry"), theme)
                        .on_click(cx.listener(|view, _, window, cx| view.load(window, cx))),
                )
            })
            .when(note, |bar| bar.child(modes))
            .when(ai, |bar| {
                bar.child(
                    shut("notes-ai", "sparkles", t("Notes AI").into())
                        .on_click(cx.listener(|view, _, window, cx| view.open_ai(window, cx))),
                )
            })
            .when(note, |bar| {
                bar.child(
                    shut("notes-delete", "trash", t("Delete note").into()).on_click(cx.listener(
                        |view, _, _, cx| {
                            if let Some(id) = view.selected {
                                view.error = None;
                                view.dialog = Some(Dialog::Delete(vec![Item {
                                    kind: Kind::Note,
                                    id,
                                }]));
                                cx.notify();
                            }
                        },
                    )),
                )
            })
    }

    fn document(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(body) = self.note().map(|note| note.body.clone()) else {
            return self.empty(theme, cx).into_any_element();
        };
        let settings = &Prefs::get(cx).settings;
        let size = f32::from(if settings.notes_match_terminal {
            settings.font_size
        } else {
            settings.notes_font_size
        });
        let words = body.unicode_words().count();
        let characters = body.chars().count();
        let disabled = self.busy() || !self.writable;
        let content = if self.reading {
            let body = if body.is_empty() {
                t("This note is empty.").to_owned()
            } else {
                rich::prepare(&body)
            };
            let id = self.selected.unwrap_or_default() as usize;
            let extensions = self.editor.update(cx, |editor, _| editor.extensions());
            let style = TextViewStyle::default().heading_font_size(move |level, _| {
                let heading = match level {
                    1 => 24.,
                    2 => 20.,
                    3 => 16.,
                    _ => 14.,
                };
                px(heading * size / 14.)
            });
            div()
                .id(("note-reading-scroll", id))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    column(window)
                        .child(title_field(&self.title, disabled, theme))
                        .child(
                            div().text_size(px(size)).line_height(relative(1.8)).child(
                                TextView::markdown(("note-reading", id), body)
                                    .style(style)
                                    .markdown_extensions(extensions)
                                    .selectable(true)
                                    .on_link_click(|url, _, _, cx| editor::open_link(url, cx)),
                            ),
                        ),
                )
                .into_any_element()
        } else {
            let title = self.title.clone();
            self.editor
                .update(cx, |editor, _| editor.set_header(title, disabled));
            div()
                .flex_1()
                .min_h_0()
                .child(self.editor.clone())
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(content)
            .children(self.links(theme, cx))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .gap(px(6.))
                    .h(px(32.))
                    .px(px(12.))
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .child(badge(tf("{0} words", &[&grouped(words)]), None, theme))
                    .child(badge(
                        tf("{0} characters", &[&grouped(characters)]),
                        None,
                        theme,
                    )),
            )
            .into_any_element()
    }

    fn empty(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let page = div()
            .flex()
            .flex_col()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(8.))
            .text_color(rgb(theme.muted));
        if !self.loaded {
            return page.child(if self.error.is_some() {
                t("Unable to load notes.")
            } else {
                t("Loading notes…")
            });
        }
        page.child(
            div()
                .size(px(56.))
                .mb(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(14.))
                .bg(rgb(theme.control))
                .child(icon("file-text", 26., theme.secondary)),
        )
        .child(
            div()
                .text_size(ui_text(18.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.heading))
                .child(t("Your space to think")),
        )
        .child(t("Keep ideas, snippets, and everyday notes in Markdown."))
        .child(
            primary_button("notes-first", t("New note"), theme)
                .mt(px(8.))
                .enabled(self.writable)
                .on_click(cx.listener(|view, _, window, cx| {
                    if view.writable {
                        view.create(None, window, cx);
                    }
                })),
        )
        .child(
            div()
                .text_size(ui_text(11.))
                .child(if cfg!(target_os = "linux") {
                    "Super+N"
                } else {
                    "⌘N"
                }),
        )
    }

    fn dialog_view(
        &mut self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let action = |id: &'static str, label: &'static str, kind: Tone, enabled: bool| {
            dialog_button(id, t(label), kind, enabled, theme)
        };
        let cancel = action("notes-cancel", "Cancel", Tone::Plain, true)
            .on_click(cx.listener(|view, _, window, cx| view.close_dialog(window, cx)));
        let buttons = dialog_footer(theme);
        let heading = |glyph: &'static str, text: &'static str| dialog_header(glyph, text, theme);
        let error = self
            .error
            .as_ref()
            .map(|error| div().text_color(rgb(theme.warning)).child(t_owned(error)));
        let body: AnyElement = match dialog {
            Dialog::Runbook(body) => {
                let body = body.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(heading("terminal", t("Save commands as note…")))
                    .child(t(
                        "Check for secrets before saving. Terminal output is excluded.",
                    ))
                    .child(
                        div()
                            .id("runbook-review")
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .child(body.clone()),
                    )
                    .children(error)
                    .child(buttons.child(cancel).child(
                        action("runbook-save", "Save", Tone::Primary, !self.busy()).on_click(
                            cx.listener(move |view, _, window, cx| {
                                let folder = view.note().and_then(|note| note.folder_id);
                                view.create_body(folder, body.clone(), window, cx);
                            }),
                        ),
                    ))
                    .into_any_element()
            }
            Dialog::Delete(items) => {
                let names: Vec<String> = items
                    .iter()
                    .filter_map(|item| explorer::item_name(*item, &self.notes, &self.folders))
                    .collect();
                let items = items.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(heading("trash", t("Delete selected items?")))
                    .child(t("Moved to .trash."))
                    .child(
                        div()
                            .id("notes-delete-items")
                            .max_h(px(180.))
                            .overflow_y_scroll()
                            .children(names),
                    )
                    .children(error)
                    .child(
                        buttons.child(cancel).child(
                            action(
                                "notes-confirm-delete",
                                "Delete selected items",
                                Tone::Danger,
                                true,
                            )
                            .on_click(cx.listener(
                                move |view, _, window, cx| view.delete(items.clone(), window, cx),
                            )),
                        ),
                    )
                    .into_any_element()
            }
            Dialog::Name { item, input, .. } => {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(heading(
                        "folder",
                        if item.is_none() {
                            t("New folder")
                        } else {
                            t("Rename")
                        },
                    ))
                    .child(crate::ui::text_field(
                        input,
                        t("Name"),
                        None,
                        Vec::new(),
                        window,
                        cx,
                        theme,
                    ))
                    .children(error)
                    .child(buttons.child(cancel).child(
                        action("notes-save-name", "Save", Tone::Primary, true).on_click(
                            cx.listener(|view, _, window, cx| view.save_name(window, cx)),
                        ),
                    ))
                    .into_any_element()
            }
            Dialog::Import { data, issue } => {
                let disabled = issue.is_some();
                let pending = data.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(heading("cloud-download", t("Import folder")))
                    .child(data.folders[0].name.clone())
                    .child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .child(tf("{0} notes", &[&data.notes.len().to_string()]))
                            .child(tf("{0} folders", &[&data.folders.len().to_string()]))
                            .when(data.skipped_count > 0, |row| {
                                row.child(tf(
                                    "{0} skipped items",
                                    &[&data.skipped_count.to_string()],
                                ))
                            }),
                    )
                    .child(div().text_color(rgb(theme.muted)).child(t(
                        "Copies Markdown text only; images and linked files are excluded.",
                    )))
                    .child(
                        div()
                            .id("notes-skipped")
                            .max_h(px(160.))
                            .overflow_y_scroll()
                            .children(data.skipped.iter().map(|skipped| {
                                div()
                                    .flex()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(skipped.name.clone())
                                    .child(
                                        div().text_color(rgb(theme.muted)).child(t(skipped.reason)),
                                    )
                            })),
                    )
                    .children(
                        issue.as_ref().map(|issue| {
                            div().text_color(rgb(theme.warning)).child(t_owned(issue))
                        }),
                    )
                    .children(error)
                    .child(
                        buttons.child(cancel).child(
                            action(
                                "notes-confirm-import",
                                "Import",
                                Tone::Primary,
                                !(disabled || self.operation.is_some()),
                            )
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    if disabled || view.operation.is_some() {
                                        return;
                                    }
                                    let data = pending.clone();
                                    view.operate(
                                        Box::new(move |vault| {
                                            vault.import(&data).map(Outcome::Imported)
                                        }),
                                        window,
                                        cx,
                                    );
                                },
                            )),
                        ),
                    )
                    .into_any_element()
            }
            Dialog::Ai(dialog) => ai::render(dialog, theme, window, cx),
        };
        Some(
            scrim()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                )
                .child(
                    dialog_panel(theme)
                        .w(px(if matches!(dialog, Dialog::Ai(_)) {
                            500.
                        } else {
                            440.
                        }))
                        .max_h(relative(0.85))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(body)
                        .dialog_in("notes-dialog"),
                )
                .into_any_element(),
        )
    }
}

/// Thousands separators of the interface language.
fn grouped(number: usize) -> String {
    let separator = if rakit_core::i18n::translate("Save") == "Save" {
        ','
    } else {
        '.'
    };
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(digit);
    }
    out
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

impl Render for NotesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let frame = Prefs::get(cx).frame_fill(theme.frame);
        let available = f32::from(window.viewport_size().width);
        let width = self.width.min((available - 325.).min(420.)).max(160.);
        self.sidebar_slot.set(self.sidebar);
        let sidebar = self.sidebar_slot.present().then(|| {
            let sidebar = self.sidebar(width, theme, window, cx);
            let card = card(sidebar, frame);
            self.sidebar_slot.wrap(card, px(width), GAP)
        });
        let handle = self.sidebar.then(|| self.sidebar_handle(theme, cx));
        let header = self.header(theme, window, cx);
        let document = self.document(theme, window, cx);
        let dialog = self.dialog_view(theme, window, cx);
        self.show_context_menu(window, cx);
        let error = self.error.clone().filter(|_| self.dialog.is_none());
        let readonly = !self.writable;
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .gap(px(GAP))
            .text_size(ui_text(13.))
            .text_color(rgb(theme.text))
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, _, _| {
                view.held = event.is_held;
            }))
            .on_action(cx.listener(|view, _: &NewNote, window, cx| {
                if view.dialog.is_none() && !view.held {
                    let folder = view.note().and_then(|note| note.folder_id);
                    view.create(folder, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &ToggleReading, window, cx| {
                if view.dialog.is_none() && !view.held {
                    view.toggle_reading(window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &ToggleSidebar, window, cx| {
                if view.dialog.is_none() && !view.held {
                    view.toggle_sidebar(window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &SearchNotes, window, cx| {
                if view.dialog.is_some() {
                    return;
                }
                view.sidebar = true;
                view.search
                    .update(cx, |search, cx| search.focus(window, cx));
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &SaveNotes, window, cx| {
                if view.dialog.is_some() {
                    return;
                }
                view.commit_title(window, cx);
                view.flush(window, cx);
            }))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                if view.explorer.menu.take().is_some() {
                    cx.notify();
                } else if view.dialog.is_some() {
                    view.close_dialog(window, cx);
                } else {
                    return;
                }
                cx.stop_propagation();
            }))
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                if view.resizing && event.dragging() {
                    view.width = (f32::from(event.position.x) - GAP).clamp(160., SIDEBAR_MAX);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| {
                    view.resizing = false;
                    cx.notify();
                }),
            )
            .children(sidebar)
            .children(handle.map(between_cards))
            .child(
                card(
                    div()
                        .bg(rgb(theme.terminal.background))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(header)
                        .children(readonly.then(|| {
                            div()
                                .px(px(12.))
                                .py(px(4.))
                                .text_color(rgb(theme.warning))
                                .child("Read-only: this profile is not writable.")
                        }))
                        .children(error.map(|error| {
                            div()
                                .id("notes-error")
                                .flex()
                                .justify_between()
                                .gap(px(8.))
                                .px(px(12.))
                                .py(px(4.))
                                .text_color(rgb(theme.warning))
                                .cursor_pointer()
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.error = None;
                                    cx.notify();
                                }))
                                .child(t_owned(&error))
                                .child("×")
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .child(document)
                                .drop_in(ElementId::Name(
                                    format!("note-{:?}-{}", self.selected, self.reading).into(),
                                )),
                        ),
                    frame,
                )
                .flex_1(),
            )
            .children(dialog)
    }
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
