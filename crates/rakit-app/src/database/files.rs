//! Query files, their explorer actions, and file-backed query tabs.
use super::{Command, DatabaseView, dialog::Dialog, menu::Item};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState};
use rakit_core::{
    database::query_files::{Action, Files, Link, Snapshot, Source},
    i18n::{t, tf},
    notes::{Item as Entry, Kind, Note, Workspace},
    theme::Theme,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};

const ACCESS: &str = "Unable to access query files.";

#[derive(Clone)]
pub enum FileCommand {
    Toggle(Source, Option<i64>),
    Open(Source, i64),
    Create(Source, Option<i64>, Option<u64>),
    NewFolder(Source, Option<i64>),
    Rename(Source, Entry),
    Move(Source, Entry),
    Trash(Source, Entry),
    Refresh(Source),
    Link(i64),
    Unlink(Source),
}

#[derive(Default)]
pub(super) struct Documents {
    files: Arc<Mutex<Files>>,
    pub snapshots: HashMap<Source, Workspace>,
    pub links: HashMap<i64, Link>,
    targets: HashMap<Source, HashMap<i64, i64>>,
    pub open: HashSet<(Source, Option<i64>)>,
    pub error: Option<String>,
    pub busy: bool,
    quit: Option<async_channel::Sender<()>>,
    closing: Option<(Vec<u64>, Option<u64>)>,
}

pub(super) struct File {
    pub source: Source,
    pub note: Note,
    pub dirty: bool,
    pub error: Option<String>,
    saving: bool,
    pub target_pending: bool,
    close: bool,
    timer: Option<Task<()>>,
    _edit: Subscription,
}

#[derive(Clone)]
enum Change {
    Create {
        folder: Option<i64>,
        tab: Option<u64>,
    },
    Folder(Option<i64>),
    Rename(Entry),
    Trash(Entry),
    Move(Entry),
    Unlink,
    Discard(u64),
    DiscardTabs(Vec<u64>, Option<u64>),
}

struct Destination {
    select: Entity<crate::dropdown::Dropdown>,
    ids: Vec<Option<i64>>,
}

pub struct Form {
    source: Source,
    change: Change,
    title: &'static str,
    name: Option<Entity<InputState>>,
    destination: Option<Destination>,
    description: Option<String>,
    _event: Option<Subscription>,
}

fn normalized(value: &str) -> String {
    value.replace("\r\n", "\n").replace('\r', "\n")
}

impl File {
    fn differs_from(&self, query: &super::query::Query, cx: &App) -> bool {
        query.editor.read(cx).value().as_ref() != normalized(&self.note.body)
    }
}

impl DatabaseView {
    fn install_file(&mut self, id: u64, source: Source, note: Note, cx: &mut Context<Self>) {
        let Some(query) = self.query(id) else { return };
        let event = cx.subscribe(&query.editor, move |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.file_edited(id, cx);
            }
        });
        if let Some(query) = self.query_mut(id) {
            query.file = Some(File {
                source,
                note,
                dirty: false,
                error: None,
                saving: false,
                target_pending: false,
                close: false,
                timer: None,
                _edit: event,
            });
        }
        cx.notify();
    }

    pub(super) fn query_files_block_removal(&self, profile: i64, cx: &App) -> bool {
        self.documents.busy
            || self.busy && matches!(self.dialog, Some(Dialog::Snippets(_)))
            || self.tabs.iter().any(|tab| {
                self.query(tab.id).is_some_and(|query| {
                    let file = query.file.as_ref();
                    (tab.profile == profile
                        || file.is_some_and(|file| file.source.owner == profile))
                        && (query.running.is_some()
                            || file.is_some_and(|file| {
                                file.saving || file.target_pending || file.differs_from(query, cx)
                            }))
                })
            })
    }

    pub(super) fn remove_profile_and_query_cache(
        &mut self,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let data = self.data.clone();
        let files = self.documents.files.clone();
        self.busy = true;
        self.dialog_error = None;
        cx.spawn_in(window, async move |view, cx| {
            let changed = cx
                .background_spawn(async move {
                    rakit_core::database::remove(&data, profile)?;
                    let _ = super::passwords::set(&data, profile, None);
                    if let Ok(mut files) = files.lock() {
                        files.forget(profile);
                    }
                    Ok(())
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                if let Err(error) = changed {
                    view.dialog_error = Some(error);
                    cx.notify();
                    return;
                }
                view.close_connection(profile, cx);
                view.forget_postgres_query_cache(profile);
                view.documents
                    .snapshots
                    .retain(|source, _| source.owner != profile);
                view.documents
                    .targets
                    .retain(|source, _| source.owner != profile);
                view.documents
                    .open
                    .retain(|(source, _)| source.owner != profile);
                view.documents.links.remove(&profile);
                let owned: Vec<_> = view
                    .tabs
                    .iter()
                    .filter_map(|tab| {
                        let file = view.query(tab.id)?.file.as_ref()?;
                        (file.source.owner == profile).then_some(tab.id)
                    })
                    .collect();
                for id in owned {
                    view.close_tab(id, cx);
                }
                view.profiles.retain(|entry| entry.id != profile);
                view.close_dialog(window, cx);
                view.load_profiles(None, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub fn has_query_drafts(&self, cx: &App) -> bool {
        self.tabs.iter().any(|tab| {
            self.query(tab.id).is_some_and(|query| {
                query
                    .file
                    .as_ref()
                    .is_some_and(|file| file.differs_from(query, cx))
            })
        })
    }

    pub fn prepare_query_quit(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<async_channel::Receiver<()>> {
        if !self.flush_query_drafts(cx) {
            return None;
        }
        let (done, wait) = async_channel::bounded(1);
        self.documents.quit = Some(done);
        Some(wait)
    }

    fn flush_query_drafts(&mut self, cx: &mut Context<Self>) -> bool {
        let dirty: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|tab| {
                let query = self.query(tab.id)?;
                let file = query.file.as_ref()?;
                (self.writable
                    && !file.saving
                    && file.error.is_none()
                    && file.differs_from(query, cx))
                .then_some(tab.id)
            })
            .collect();
        for id in dirty {
            self.save_query_file(id, false, cx);
        }
        self.documents.busy
            || self.busy && matches!(self.dialog, Some(Dialog::Snippets(_)))
            || self.tabs.iter().any(|tab| {
                self.query(tab.id)
                    .and_then(|query| query.file.as_ref())
                    .is_some_and(|file| file.saving || file.target_pending)
            })
    }

    pub(super) fn settle_query_quit(&mut self, cx: &mut Context<Self>) {
        if self.documents.quit.is_some()
            && !self.flush_query_drafts(cx)
            && let Some(done) = self.documents.quit.take()
        {
            let _ = done.try_send(());
        }
    }

    fn file_edited(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(query) = self.query(id) else { return };
        let Some(file) = &query.file else { return };
        let dirty = file.saving || file.differs_from(query, cx);
        let task = (dirty && self.writable).then(|| {
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(600))
                    .await;
                let _ = view.update(cx, |view, cx| {
                    view.save_query_file(id, false, cx);
                });
            })
        });
        if let Some(file) = self.query_mut(id).and_then(|query| query.file.as_mut()) {
            file.dirty = dirty;
            file.timer = task;
        }
        cx.notify();
    }

    pub(super) fn request_close_tabs(&mut self, keep: Option<u64>, cx: &mut Context<Self>) {
        if self.documents.closing.is_some() || !self.can_close_tabs(keep) {
            return;
        }
        let ids: Vec<_> = self
            .tabs
            .iter()
            .map(|tab| tab.id)
            .filter(|id| Some(*id) != keep)
            .collect();
        if ids.is_empty()
            || ids.iter().any(|&id| {
                self.query(id)
                    .and_then(|query| query.file.as_ref())
                    .is_some_and(|file| {
                        file.saving || file.target_pending || (!self.writable && file.dirty)
                    })
            })
        {
            return;
        }
        for &id in &ids {
            self.save_query_file(id, false, cx);
        }
        self.documents.closing = Some((ids, keep));
        self.settle_close_tabs(cx);
    }

    fn settle_close_tabs(&mut self, cx: &mut Context<Self>) {
        let Some((ids, _)) = &self.documents.closing else {
            return;
        };
        if ids.iter().any(|&id| {
            self.query(id)
                .and_then(|query| query.file.as_ref())
                .is_some_and(|file| file.saving)
        }) {
            return;
        }
        let (ids, keep) = self.documents.closing.take().unwrap();
        if self.busy || ids.iter().any(|&id| self.tab_running(id)) {
            return;
        }
        let unsaved = ids.iter().find_map(|&id| {
            let query = self.query(id)?;
            let file = query.file.as_ref()?;
            (file.target_pending
                || query.editor.read(cx).value().as_ref() != normalized(&file.note.body))
            .then(|| file.source.clone())
        });
        if let Some(source) = unsaved {
            if self.dialog.is_none() {
                self.show(
                    Dialog::QueryFile(Form {
                        source,
                        change: Change::DiscardTabs(ids, keep),
                        title: "Close query file",
                        name: None,
                        destination: None,
                        description: Some(
                            t("Close the selected tabs and discard their unsaved changes?").into(),
                        ),
                        _event: None,
                    }),
                    cx,
                );
            }
            return;
        }
        self.finish_close_tabs(ids, keep, cx);
    }

    fn finish_close_tabs(&mut self, ids: Vec<u64>, keep: Option<u64>, cx: &mut Context<Self>) {
        for id in ids {
            self.close_tab(id, cx);
        }
        if let Some(id) = keep
            && self.tabs.iter().any(|tab| tab.id == id)
        {
            self.active = Some(id);
            cx.notify();
        }
    }

    /// True when a close must wait for a write or an explicit discard.
    pub(super) fn save_query_file(&mut self, id: u64, close: bool, cx: &mut Context<Self>) -> bool {
        let Some(query) = self.query(id) else {
            return false;
        };
        let Some(file) = &query.file else {
            return false;
        };
        let body = query.editor.read(cx).value().to_string();
        if close && file.target_pending {
            self.query_mut(id).unwrap().file.as_mut().unwrap().close = true;
            return true;
        }
        if !file.saving && body == normalized(&file.note.body) {
            return false;
        }
        if !self.writable || close && file.error.is_some() {
            if close && self.dialog.is_none() {
                let source = file.source.clone();
                self.show(
                    Dialog::QueryFile(Form {
                        source,
                        change: Change::Discard(id),
                        title: "Close query file",
                        name: None,
                        destination: None,
                        description: Some(tf(
                            "Close {0} and discard its unsaved changes?",
                            &[&file.note.title],
                        )),
                        _event: None,
                    }),
                    cx,
                );
            }
            return true;
        }
        let file = self.query_mut(id).unwrap().file.as_mut().unwrap();
        file.close |= close;
        file.timer = None;
        if file.saving {
            return true;
        }
        file.saving = true;
        file.error = None;
        let mut note = file.note.clone();
        note.body = body;
        let source = file.source.clone();
        let data = self.data.clone();
        let files = self.documents.files.clone();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_spawn({
                    let source = source.clone();
                    async move {
                        files
                            .lock()
                            .map_err(|_| ACCESS)?
                            .action(&data, &source, Action::Save(note))
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let Some(file) = view.query_mut(id).and_then(|query| query.file.as_mut()) else {
                    view.settle_close_tabs(cx);
                    return;
                };
                file.saving = false;
                let close = std::mem::take(&mut file.close);
                match result {
                    Ok(snapshot) => {
                        if let Some(note) = snapshot.file {
                            file.note = note.clone();
                            if let Some(stored) = view
                                .documents
                                .snapshots
                                .get_mut(&source)
                                .and_then(|workspace| {
                                    workspace
                                        .notes
                                        .iter_mut()
                                        .find(|stored| stored.id == note.id)
                                })
                            {
                                *stored = note;
                            }
                        }
                        view.file_edited(id, cx);
                        if close {
                            view.close_tab(id, cx);
                        }
                    }
                    Err(error) => {
                        file.error = Some(error);
                        file.timer = None;
                        if close {
                            view.close_tab(id, cx);
                        }
                    }
                }
                view.settle_close_tabs(cx);
                view.settle_query_quit(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub(super) fn supports_query_files(&self, profile: i64) -> bool {
        self.path(profile).is_some()
            || self.server_engine(profile) == Some(super::postgres::Engine::Postgres)
    }

    pub(super) fn query_save_shortcut(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.query(id).is_some_and(|query| query.file.is_some()) {
            self.save_query_file(id, false, cx);
        } else if self.query(id).is_some_and(|query| !query.detached)
            && let Some(tab) = self.tabs.iter().find(|tab| tab.id == id)
            && self.supports_query_files(tab.profile)
        {
            let source = Source::local(tab.profile);
            self.file_command(FileCommand::Create(source, None, Some(id)), window, cx);
        }
    }

    pub(super) fn save_file_target(
        &mut self,
        id: u64,
        target: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.writable {
            return false;
        }
        let Some(file) = self.query_mut(id).and_then(|query| query.file.as_mut()) else {
            return false;
        };
        file.target_pending = true;
        let (source, note) = (file.source.clone(), file.note.id);
        let data = self.data.clone();
        let files = self.documents.files.clone();
        cx.spawn_in(window, async move |view, cx| {
            let result = cx
                .background_spawn({
                    let source = source.clone();
                    async move {
                        files.lock().map_err(|_| ACCESS)?.action(
                            &data,
                            &source,
                            Action::SetTarget { file: note, target },
                        )
                    }
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                let close = view
                    .query_mut(id)
                    .and_then(|query| query.file.as_mut())
                    .is_some_and(|file| {
                        file.target_pending = false;
                        !file.saving && std::mem::take(&mut file.close)
                    });
                match result {
                    Ok(_) => {
                        view.documents
                            .targets
                            .entry(source)
                            .or_default()
                            .insert(note, target);
                        if !close && view.supports_query_files(target) {
                            view.apply_query_connection(id, target, window, cx);
                        }
                    }
                    Err(error) => {
                        view.documents.error = Some(error);
                        view.fail(id, "Unable to save the query connection.", cx);
                    }
                }
                if close {
                    view.close_tab(id, cx);
                }
                view.settle_query_quit(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    pub(super) fn resume_view(
        &mut self,
        mut saved: crate::workspace::state::Database,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::workspace::state::DatabaseContent;
        self.explorer.width = saved.width.map(|width| width.clamp(160., 600.));
        self.explorer.hidden = saved.explorer_hidden;
        self.collapsed = saved
            .collapsed
            .into_iter()
            .take(256)
            .filter(|id| self.profiles.iter().any(|profile| profile.id == *id))
            .collect();
        if !self.tabs.is_empty() || saved.tabs.is_empty() {
            return;
        }
        saved.tabs.truncate(super::TABS);
        let sources: HashSet<_> = saved
            .tabs
            .iter()
            .filter_map(|tab| match &tab.content {
                DatabaseContent::File { owner, link, .. } if self.supports_query_files(*owner) => {
                    Some(Source {
                        owner: *owner,
                        link: link.clone(),
                    })
                }
                _ => None,
            })
            .collect();
        let files = self.documents.files.clone();
        let data = self.data.clone();
        self.restoring_view = true;
        cx.spawn_in(window, async move |view, cx| {
            let snapshots = cx
                .background_spawn(async move {
                    let Ok(mut files) = files.lock() else {
                        return Vec::new();
                    };
                    sources
                        .into_iter()
                        .filter_map(|source| {
                            let snapshot = files.action(&data, &source, Action::List).ok()?;
                            Some((source, snapshot))
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.restoring_view = false;
                if !view.tabs.is_empty() || view.dialog.is_some() {
                    cx.notify();
                    return;
                }
                for (source, snapshot) in snapshots {
                    view.file_snapshot(&source, snapshot);
                }
                let focus = window.focused(cx);
                let mut active = None;
                for (index, tab) in saved.tabs.into_iter().enumerate() {
                    if !view
                        .profiles
                        .iter()
                        .any(|profile| profile.id == tab.profile)
                    {
                        continue;
                    }
                    let previous = view.active;
                    let (tab_state_table, tab_state_diagram) = (tab.table, tab.diagram);
                    match tab.content {
                        DatabaseContent::Query => {
                            view.open_query(tab.profile, String::new(), window, cx)
                        }
                        DatabaseContent::File { owner, link, id } => {
                            view.open_document(Source { owner, link }, id, window, cx);
                        }
                        DatabaseContent::Table {
                            name,
                            properties,
                            diagram,
                        } => {
                            if diagram {
                                view.open_diagram(tab.profile, Some(name), window, cx);
                            } else {
                                view.open_relation(tab.profile, name, properties, window, cx);
                            }
                        }
                        DatabaseContent::Diagram => {
                            view.open_diagram(tab.profile, None, window, cx)
                        }
                    }
                    if let Some(id) = view.active.filter(|id| Some(*id) != previous) {
                        let mut needs_reload = false;
                        let diagram = view.tab(id).and_then(|tab| match &mut tab.content {
                            super::Content::Table(table) => {
                                if let Some(saved) = tab_state_table {
                                    table.section = super::properties::SECTIONS
                                        .get(saved.section)
                                        .map_or(Default::default(), |(section, ..)| *section);
                                    if super::result::PAGE_SIZES.contains(&saved.size) {
                                        needs_reload =
                                            table.grid.size != saved.size || saved.offset != 0;
                                        table.grid.size = saved.size;
                                        table.grid.offset = saved.offset;
                                    }
                                }
                                table.diagram.clone()
                            }
                            super::Content::Diagram(diagram) => Some(diagram.clone()),
                            super::Content::Query(_) => None,
                        });
                        if let (Some(diagram), Some(saved)) = (diagram, tab_state_diagram) {
                            diagram.update(cx, |diagram, cx| {
                                diagram.restore_view(saved);
                                cx.notify();
                            });
                        }
                        if needs_reload {
                            view.reload(id, cx);
                        }
                    }
                    if saved.active == Some(index) && view.active != previous {
                        active = view.active;
                    }
                }
                view.active = active.or(view.active);
                if let Some(focus) = focus {
                    focus.focus(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_document(
        &mut self,
        source: Source,
        file: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((id, editor)) = self.tabs.iter().find_map(|tab| {
            let query = self.query(tab.id)?;
            query
                .file
                .as_ref()
                .filter(|open| open.source == source && open.note.id == file)?;
            Some((tab.id, query.editor.clone()))
        }) {
            self.active = Some(id);
            editor.focus_handle(cx).focus(window, cx);
            cx.notify();
            return;
        }
        let Some(note) = self
            .documents
            .snapshots
            .get(&source)
            .and_then(|workspace| workspace.notes.iter().find(|note| note.id == file))
            .cloned()
        else {
            return;
        };
        let profile = self
            .documents
            .targets
            .get(&source)
            .and_then(|targets| targets.get(&file))
            .copied()
            .filter(|id| self.supports_query_files(*id))
            .unwrap_or(source.owner);
        let next_id = self.next_id;
        self.open_query(profile, normalized(&note.body), window, cx);
        if self.next_id != next_id
            && let Some(id) = self.active
        {
            self.install_file(id, source, note, cx);
        }
    }

    fn file_snapshot(&mut self, source: &Source, snapshot: Snapshot) -> Option<Note> {
        let Snapshot {
            workspace,
            file,
            link,
            targets,
        } = snapshot;
        if let Some(mut workspace) = workspace {
            workspace
                .folders
                .sort_by_cached_key(|folder| folder.name.to_lowercase());
            workspace
                .notes
                .sort_by_cached_key(|note| note.title.to_lowercase());
            self.documents.snapshots.insert(source.clone(), workspace);
            self.documents.targets.insert(source.clone(), targets);
        }
        if let Some(link) = link {
            self.documents.links.insert(source.owner, link);
        } else if source.link.is_none() {
            self.documents.links.remove(&source.owner);
        }
        file
    }

    fn access_files(
        &mut self,
        source: Source,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let create = matches!(action, Action::Create { .. });
        let closes = matches!(self.dialog, Some(Dialog::QueryFile(_)));
        let trash = matches!(action, Action::Trash(_));
        let data = self.data.clone();
        let files = self.documents.files.clone();
        self.documents.busy = true;
        self.documents.error = None;
        self.dialog_error = None;
        cx.spawn_in(window, async move |view, cx| {
            let result = cx
                .background_spawn({
                    let source = source.clone();
                    async move {
                        files
                            .lock()
                            .map_err(|_| ACCESS)?
                            .action(&data, &source, action)
                    }
                })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.documents.busy = false;
                match result {
                    Ok(snapshot) => {
                        let file = view.file_snapshot(&source, snapshot);
                        if closes {
                            view.close_dialog(window, cx);
                        }
                        if let Some(note) = file {
                            if create {
                                view.open_document(source.clone(), note.id, window, cx);
                            } else {
                                let opened = view.tabs.iter().find_map(|tab| {
                                    let file = view.query(tab.id)?.file.as_ref()?;
                                    (file.source == source && file.note.id == note.id)
                                        .then_some(tab.id)
                                });
                                if let Some(file) = opened
                                    .and_then(|id| view.query_mut(id))
                                    .and_then(|query| query.file.as_mut())
                                {
                                    file.note.title = note.title;
                                }
                            }
                        }
                        if trash {
                            let removed: Vec<_> = view
                                .source_tabs(&source)
                                .into_iter()
                                .filter(|id| {
                                    let Some(file) =
                                        view.query(*id).and_then(|query| query.file.as_ref())
                                    else {
                                        return false;
                                    };
                                    !view.documents.snapshots[&source]
                                        .notes
                                        .iter()
                                        .any(|note| note.id == file.note.id)
                                })
                                .collect();
                            for id in removed {
                                view.close_tab(id, cx);
                            }
                        }
                    }
                    Err(error) => view.documents.error = Some(error),
                }
                view.settle_query_quit(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn source_tabs(&self, source: &Source) -> Vec<u64> {
        self.tabs
            .iter()
            .filter_map(|tab| {
                self.query(tab.id)?
                    .file
                    .as_ref()
                    .filter(|file| &file.source == source)
                    .map(|_| tab.id)
            })
            .collect()
    }

    fn source_dirty(&self, source: &Source, cx: &App) -> bool {
        self.source_tabs(source).iter().any(|id| {
            self.query(*id).is_some_and(|query| {
                query.file.as_ref().is_some_and(|file| {
                    file.saving || file.target_pending || file.differs_from(query, cx)
                })
            })
        })
    }

    fn file_form(
        &mut self,
        source: Source,
        change: Change,
        (title, description): (&'static str, Option<String>),
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialog.is_some() {
            return;
        }
        self.documents.error = None;
        let focus = self.dialog_focus.clone();
        let name = name.map(|value| {
            let hint = match &change {
                Change::Folder(_)
                | Change::Rename(Entry {
                    kind: Kind::Folder, ..
                }) => t("Monthly reports"),
                _ => "recent_orders.sql",
            };
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
            state.update(cx, |state, cx| state.set_value(value, window, cx));
            state
        });
        let event = name.as_ref().map(|input| {
            cx.subscribe_in(input, window, |view, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    view.submit_file_form(window, cx);
                }
            })
        });
        let destination = match change {
            Change::Move(item) => Some(self.destinations(&source, item, window, cx)),
            _ => None,
        };
        self.show(
            Dialog::QueryFile(Form {
                source,
                change,
                title,
                name: name.clone(),
                destination,
                description,
                _event: event,
            }),
            cx,
        );
        name.map_or(focus, |name| name.focus_handle(cx))
            .focus(window, cx);
    }

    pub(super) fn file_command(
        &mut self,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.documents.busy {
            return;
        }
        if !self.writable
            && !matches!(
                command,
                FileCommand::Toggle(..) | FileCommand::Open(..) | FileCommand::Refresh(..)
            )
        {
            return;
        }
        match command {
            FileCommand::Toggle(source, folder) => {
                if !self.documents.open.remove(&(source.clone(), folder)) {
                    self.documents.open.insert((source.clone(), folder));
                    if !self.documents.snapshots.contains_key(&source) {
                        self.access_files(source, Action::List, window, cx);
                    }
                }
                cx.notify();
            }
            FileCommand::Open(source, file) => self.open_document(source, file, window, cx),
            FileCommand::Create(source, folder, tab) => {
                self.file_form(
                    source,
                    Change::Create { folder, tab },
                    ("New query", None),
                    Some(String::new()),
                    window,
                    cx,
                );
            }
            FileCommand::NewFolder(source, parent) => {
                self.file_form(
                    source,
                    Change::Folder(parent),
                    ("New folder", None),
                    Some(String::new()),
                    window,
                    cx,
                );
            }
            FileCommand::Rename(source, entry) => {
                let Some(name) = self.entry_name(&source, entry).map(str::to_owned) else {
                    return;
                };
                self.file_form(
                    source,
                    Change::Rename(entry),
                    ("Rename", None),
                    Some(name),
                    window,
                    cx,
                );
            }
            FileCommand::Move(source, item) => {
                self.file_form(
                    source,
                    Change::Move(item),
                    ("Move to…", None),
                    None,
                    window,
                    cx,
                );
            }
            FileCommand::Trash(source, entry) => {
                let Some(name) = self.entry_name(&source, entry) else {
                    return;
                };
                let description = tf("Move {0} to Trash?", &[name]);
                self.file_form(
                    source,
                    Change::Trash(entry),
                    ("Move to Trash", Some(description)),
                    None,
                    window,
                    cx,
                );
            }
            FileCommand::Refresh(source) => {
                if self.source_tabs(&source).is_empty() {
                    self.documents.open.insert((source.clone(), None));
                    self.access_files(source, Action::List, window, cx);
                } else {
                    self.documents.error = Some(
                        t("Close open query files for this connection before refreshing.").into(),
                    );
                    cx.notify();
                }
            }
            FileCommand::Link(owner) => self.link_queries(owner, window, cx),
            FileCommand::Unlink(source) => {
                self.file_form(
                    source,
                    Change::Unlink,
                    ("Unlink folder", None),
                    None,
                    window,
                    cx,
                );
            }
        }
    }

    fn entry_name(&self, source: &Source, entry: Entry) -> Option<&str> {
        let workspace = self.documents.snapshots.get(source)?;
        match entry.kind {
            Kind::Note => workspace
                .notes
                .iter()
                .find(|note| note.id == entry.id)
                .map(|note| note.title.as_str()),
            Kind::Folder => workspace
                .folders
                .iter()
                .find(|folder| folder.id == entry.id)
                .map(|folder| folder.name.as_str()),
        }
    }

    fn link_queries(&mut self, owner: i64, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t("Link folder…").into()),
        });
        let data = self.data.clone();
        let files = self.documents.files.clone();
        self.documents.busy = true;
        self.documents.error = None;
        cx.spawn_in(window, async move |view, cx| {
            let result = match picked.await {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        cx.background_spawn(async move {
                            files
                                .lock()
                                .map_err(|_| ACCESS)?
                                .link_folder(&data, owner, &path)
                                .map(Some)
                        })
                        .await
                    } else {
                        Ok(None)
                    }
                }
                _ => Ok(None),
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.documents.busy = false;
                match result {
                    Ok(Some(link)) => {
                        let source = Source {
                            owner,
                            link: Some(link.id.clone()),
                        };
                        view.documents.links.insert(owner, link);
                        view.documents.open.insert((Source::local(owner), None));
                        view.documents.open.insert((source.clone(), None));
                        view.access_files(source, Action::List, window, cx);
                    }
                    Ok(None) => {}
                    Err(error) => view.documents.error = Some(error),
                }
                view.settle_query_quit(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn submit_file_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.documents.busy {
            return;
        }
        let Some(Dialog::QueryFile(form)) = &self.dialog else {
            return;
        };
        let source = form.source.clone();
        let name = form.name.as_ref().map_or_else(String::new, |input| {
            input.read(cx).value().trim().to_owned()
        });
        if form.name.is_some() && name.is_empty() {
            return;
        }
        if !matches!(
            form.change,
            Change::Unlink | Change::Discard(_) | Change::DiscardTabs(..)
        ) && self.source_dirty(&source, cx)
        {
            self.documents.error =
                Some(t("Save pending query changes before managing files.").into());
            cx.notify();
            return;
        }
        let action = match form.change.clone() {
            Change::Create { folder, tab } => {
                self.documents.open.insert((source.clone(), None));
                self.documents.open.insert((source.clone(), folder));
                let sql = tab
                    .and_then(|id| self.query(id))
                    .map_or_else(String::new, |query| {
                        query.editor.read(cx).value().to_string()
                    });
                Action::Create { folder, name, sql }
            }
            Change::Folder(parent) => {
                self.documents.open.insert((source.clone(), None));
                self.documents.open.insert((source.clone(), parent));
                Action::Folder {
                    id: None,
                    name,
                    parent,
                }
            }
            Change::Move(item) => {
                let folder = form.destination.as_ref().and_then(|destination| {
                    let index = destination.select.read(cx).selected;
                    destination.ids.get(index).copied().flatten()
                });
                self.documents.open.insert((source.clone(), None));
                self.documents.open.insert((source.clone(), folder));
                Action::Move { item, folder }
            }
            Change::Rename(entry) => {
                let Some(workspace) = self.documents.snapshots.get(&source) else {
                    return;
                };
                match entry.kind {
                    Kind::Note => {
                        let Some(note) = workspace
                            .notes
                            .iter()
                            .find(|note| note.id == entry.id)
                            .cloned()
                        else {
                            return;
                        };
                        let note = self
                            .source_tabs(&source)
                            .iter()
                            .find_map(|id| {
                                let file = self.query(*id)?.file.as_ref()?;
                                (file.note.id == entry.id).then(|| file.note.clone())
                            })
                            .unwrap_or(note);
                        Action::Rename { note, name }
                    }
                    Kind::Folder => {
                        let parent = workspace
                            .folders
                            .iter()
                            .find(|folder| folder.id == entry.id)
                            .and_then(|folder| folder.parent_id);
                        Action::Folder {
                            id: Some(entry.id),
                            name,
                            parent,
                        }
                    }
                }
            }
            Change::Trash(item) => {
                if self.tabs.iter().any(|tab| {
                    self.query(tab.id)
                        .is_some_and(|query| query.running.is_some())
                }) {
                    self.documents.error =
                        Some(t("Finish the running query before moving a file to Trash.").into());
                    cx.notify();
                    return;
                }
                Action::Trash(item)
            }
            Change::Unlink => {
                if !self.source_tabs(&source).is_empty() {
                    self.documents.error =
                        Some(t("Close files from this folder before unlinking it.").into());
                    cx.notify();
                    return;
                }
                let data = self.data.clone();
                let files = self.documents.files.clone();
                self.documents.busy = true;
                cx.spawn_in(window, async move |view, cx| {
                    let work = source.clone();
                    let result = cx
                        .background_spawn(async move {
                            files
                                .lock()
                                .map_err(|_| ACCESS)?
                                .unlink_folder(&data, &work)
                        })
                        .await;
                    let _ = view.update_in(cx, |view, window, cx| {
                        view.documents.busy = false;
                        match result {
                            Ok(()) => {
                                view.documents.links.remove(&source.owner);
                                view.documents.snapshots.remove(&source);
                                view.documents.targets.remove(&source);
                                view.documents.open.retain(|(key, _)| key != &source);
                                view.close_dialog(window, cx);
                            }
                            Err(error) => view.documents.error = Some(error),
                        }
                        view.settle_query_quit(cx);
                        cx.notify();
                    });
                })
                .detach();
                cx.notify();
                return;
            }
            Change::DiscardTabs(ids, keep) => {
                if self.busy
                    || ids.iter().any(|&id| {
                        self.tab_running(id)
                            || self
                                .query(id)
                                .and_then(|query| query.file.as_ref())
                                .is_some_and(|file| file.saving || file.target_pending)
                    })
                {
                    return;
                }
                for &id in &ids {
                    if let Some(query) = self.query_mut(id) {
                        query.file = None;
                    }
                }
                self.close_dialog(window, cx);
                self.finish_close_tabs(ids, keep, cx);
                return;
            }
            Change::Discard(id) => {
                if let Some(query) = self.query_mut(id) {
                    query.file = None;
                }
                self.close_dialog(window, cx);
                self.close_tab(id, cx);
                return;
            }
        };
        self.access_files(source, action, window, cx);
    }

    pub(super) fn file_form_body(
        &self,
        form: &Form,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let pending = self.documents.busy;
        let label = match form.change {
            Change::Trash(_) => "Move to Trash",
            Change::Unlink => "Unlink folder",
            Change::Discard(_) | Change::DiscardTabs(..) => "Close without saving",
            Change::Move(_) => "Move",
            Change::Rename(_) => "Rename",
            Change::Create { .. } | Change::Folder(_) => "Create",
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(form.description.as_ref().map(|description| {
                div()
                    .text_color(rgb(theme.secondary))
                    .child(description.clone())
            }))
            .children(form.name.as_ref().map(|input| {
                let label = if matches!(form.change, Change::Create { .. }) {
                    "Query name"
                } else {
                    "Name"
                };
                crate::ui::form_field(label, input, pending, window, cx, theme)
            }))
            .children(form.destination.as_ref().map(|destination| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(t("Folder"))
                    .child(destination.select.clone())
            }))
            .children(self.documents.error.as_ref().map(|error| {
                div()
                    .text_color(rgb(theme.error))
                    .child(rakit_core::i18n::translate(error))
            }))
            .child(
                crate::ui::dialog_footer(theme)
                    .child(
                        crate::ui::dialog_button(
                            "query-file-cancel",
                            t("Cancel"),
                            crate::ui::Kind::Plain,
                            !pending,
                            theme,
                        )
                        .when(!pending, |cancel| {
                            cancel.on_click(
                                cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                            )
                        }),
                    )
                    .child(
                        crate::ui::dialog_button(
                            "query-file-submit",
                            t(label),
                            if matches!(
                                form.change,
                                Change::Trash(_) | Change::Discard(_) | Change::DiscardTabs(..)
                            ) {
                                crate::ui::Kind::Danger
                            } else {
                                crate::ui::Kind::Primary
                            },
                            !pending,
                            theme,
                        )
                        .when(!pending, |submit| {
                            submit.on_click(
                                cx.listener(|view, _, window, cx| {
                                    view.submit_file_form(window, cx)
                                }),
                            )
                        }),
                    ),
            )
    }

    fn destinations(
        &self,
        source: &Source,
        item: Entry,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Destination {
        let folders = self
            .documents
            .snapshots
            .get(source)
            .map_or(&[][..], |workspace| &workspace.folders);
        let mut destinations = vec![(None, t("Query root").to_owned())];
        for folder in folders {
            let mut names = vec![folder.name.as_str()];
            let mut ancestor = Some(folder.id);
            let mut valid = true;
            while let Some(id) = ancestor {
                if item.kind == Kind::Folder && item.id == id {
                    valid = false;
                    break;
                }
                let Some(parent) = folders
                    .iter()
                    .find(|parent| parent.id == id)
                    .and_then(|folder| folder.parent_id)
                    .and_then(|id| folders.iter().find(|folder| folder.id == id))
                else {
                    break;
                };
                names.push(&parent.name);
                ancestor = Some(parent.id);
            }
            if valid {
                names.reverse();
                destinations.push((Some(folder.id), names.join(" / ")));
            }
        }
        let parent = self
            .documents
            .snapshots
            .get(source)
            .and_then(|workspace| match item.kind {
                Kind::Folder => {
                    workspace
                        .folders
                        .iter()
                        .find(|folder| folder.id == item.id)?
                        .parent_id
                }
                Kind::Note => {
                    workspace
                        .notes
                        .iter()
                        .find(|note| note.id == item.id)?
                        .folder_id
                }
            });
        let selected = destinations
            .iter()
            .position(|(id, _)| *id == parent)
            .unwrap_or(0);
        let (ids, labels): (Vec<_>, Vec<SharedString>) = destinations
            .into_iter()
            .map(|(id, name)| (id, name.into()))
            .unzip();
        let select = cx.new(|cx| {
            let mut dropdown = crate::dropdown::Dropdown::new(Vec::new(), "Folder", 0., cx);
            dropdown.items = labels.into_iter().collect();
            dropdown.selected = selected;
            dropdown
        });
        Destination { select, ids }
    }

    pub(super) fn file_form_title(form: &Form) -> &'static str {
        form.title
    }

    pub(super) fn file_items(&self, source: &Source, entry: Option<Entry>) -> Vec<Item> {
        let command = |command| Command::Files(command);
        let mut items = Vec::new();
        let folder = entry
            .filter(|entry| entry.kind == Kind::Folder)
            .map(|entry| entry.id);
        if entry.is_none() || folder.is_some() {
            items.push(
                Item::new(
                    "New query",
                    command(FileCommand::Create(source.clone(), folder, None)),
                )
                .disabled(!self.writable),
            );
            items.push(
                Item::new(
                    "New folder",
                    command(FileCommand::NewFolder(source.clone(), folder)),
                )
                .disabled(!self.writable),
            );
        }
        if let Some(entry) = entry {
            items.push(
                Item::new(
                    "Rename",
                    command(FileCommand::Rename(source.clone(), entry)),
                )
                .disabled(!self.writable),
            );
            items.push(
                Item::new(
                    "Move to…",
                    command(FileCommand::Move(source.clone(), entry)),
                )
                .disabled(!self.writable),
            );
            items.push(
                Item::new(
                    "Move to Trash",
                    command(FileCommand::Trash(source.clone(), entry)),
                )
                .disabled(!self.writable)
                .separated(),
            );
        } else {
            items.push(Item::new(
                "Refresh",
                command(FileCommand::Refresh(source.clone())),
            ));
            if source.link.is_some() {
                items.push(
                    Item::new(
                        "Unlink folder",
                        command(FileCommand::Unlink(source.clone())),
                    )
                    .disabled(!self.writable),
                );
            } else {
                items.push(
                    Item::new("Link folder…", command(FileCommand::Link(source.owner))).disabled(
                        !self.writable || self.documents.links.contains_key(&source.owner),
                    ),
                );
            }
        }
        items
    }
}

#[cfg(test)]
mod tests {
    use super::{Change, Command, DatabaseView, Dialog, FileCommand, Source};
    use crate::prefs::Prefs;
    use gpui::{AppContext, EntityInputHandler, TestAppContext};
    use rakit_core::{DataDir, database, settings::Settings};
    use std::time::Duration;

    #[gpui::test]
    fn query_files_autosave_and_flush_before_closing(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("demo.db");
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE reports(id INTEGER);")
            .unwrap();
        let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
        let owner = database::save_sqlite(&data, None, &path, Some("Demo")).unwrap();
        let source = Source::local(owner);
        let query_root = data.root().join("queries").join(owner.to_string());
        std::fs::create_dir_all(&query_root).unwrap();
        let report = query_root.join("report.sql");
        std::fs::write(&report, "SELECT 1").unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Settings::default()));
        });
        let mut view = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let database = cx.new(|cx| DatabaseView::new(&data, cx));
            view = Some(database.clone());
            gpui_kit::base::Root::new(database, window, cx)
        });
        let view = view.unwrap();
        cx.executor().allow_parking();
        cx.run_until_parked();
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.command(
                    Command::Files(FileCommand::Toggle(source.clone(), None)),
                    window,
                    cx,
                );
            })
        });
        cx.run_until_parked();
        let file = view.read_with(cx, |view, _| view.documents.snapshots[&source].notes[0].id);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.command(
                    Command::Files(FileCommand::Open(source.clone(), file)),
                    window,
                    cx,
                );
            })
        });
        cx.run_until_parked();
        let editor = view.read_with(cx, |view, _| {
            view.query(view.active.unwrap()).unwrap().editor.clone()
        });
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(Some(0..8), "SELECT 2", window, cx);
            })
        });
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 1");
        cx.executor().advance_clock(Duration::from_millis(600));
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 2");
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(Some(0..8), "SELECT 3", window, cx)
            });
            view.update(cx, |view, cx| {
                view.close_active(cx);
            });
        });
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 3");
        assert!(view.read_with(cx, |view, _| view.active.is_none()));
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.command(
                    Command::Files(FileCommand::Open(source.clone(), file)),
                    window,
                    cx,
                );
            })
        });
        assert_eq!(
            view.read_with(cx, |view, cx| view
                .query(view.active.unwrap())
                .unwrap()
                .editor
                .read(cx)
                .value()
                .to_string()),
            "SELECT 3",
        );
        let editor = view.read_with(cx, |view, _| {
            view.query(view.active.unwrap()).unwrap().editor.clone()
        });
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(Some(0..8), "SELECT 4", window, cx);
            })
        });
        cx.simulate_keystrokes("cmd-s");
        cx.run_until_parked();
        assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 4");

        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(Some(0..8), "SELECT 5", window, cx);
            })
        });
        let wait =
            cx.update(|_, cx| view.update(cx, |view, cx| view.prepare_query_quit(cx).unwrap()));
        cx.run_until_parked();
        assert_eq!(wait.try_recv(), Ok(()));
        assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 5");
        std::fs::write(&report, "SELECT 6").unwrap();
        cx.update(|window, cx| {
            editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(Some(0..8), "SELECT 7", window, cx);
            });
            view.update(cx, |view, cx| {
                view.close_active(cx);
            });
        });
        cx.run_until_parked();
        assert!(view.read_with(cx, |view, _| matches!(
            &view.dialog,
            Some(Dialog::QueryFile(form)) if matches!(form.change, Change::Discard(_))
        )));
        cx.update(|window, cx| view.update(cx, |view, cx| view.submit_file_form(window, cx)));
        assert!(view.read_with(cx, |view, _| view.active.is_none()));
        assert_eq!(std::fs::read_to_string(&report).unwrap(), "SELECT 6");
    }
}
