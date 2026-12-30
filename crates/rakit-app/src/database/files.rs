//! Query files, their explorer actions, and file-backed query tabs.

mod commands;
mod drafts;
mod form;
mod restore;
mod storage;

#[cfg(test)]
mod tests;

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
}
