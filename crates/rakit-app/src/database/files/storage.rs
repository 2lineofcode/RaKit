use super::*;

impl DatabaseView {
    pub(super) fn open_document(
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

    pub(super) fn file_snapshot(&mut self, source: &Source, snapshot: Snapshot) -> Option<Note> {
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

    pub(super) fn access_files(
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

    pub(super) fn source_tabs(&self, source: &Source) -> Vec<u64> {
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

    pub(super) fn source_dirty(&self, source: &Source, cx: &App) -> bool {
        self.source_tabs(source).iter().any(|id| {
            self.query(*id).is_some_and(|query| {
                query.file.as_ref().is_some_and(|file| {
                    file.saving || file.target_pending || file.differs_from(query, cx)
                })
            })
        })
    }
}
