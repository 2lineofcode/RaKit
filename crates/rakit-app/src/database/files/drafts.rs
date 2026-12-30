use super::*;

impl DatabaseView {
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

    pub(in crate::database) fn settle_query_quit(&mut self, cx: &mut Context<Self>) {
        if self.documents.quit.is_some()
            && !self.flush_query_drafts(cx)
            && let Some(done) = self.documents.quit.take()
        {
            let _ = done.try_send(());
        }
    }

    pub(super) fn file_edited(&mut self, id: u64, cx: &mut Context<Self>) {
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

    pub(in crate::database) fn request_close_tabs(
        &mut self,
        keep: Option<u64>,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn finish_close_tabs(
        &mut self,
        ids: Vec<u64>,
        keep: Option<u64>,
        cx: &mut Context<Self>,
    ) {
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
    pub(in crate::database) fn save_query_file(
        &mut self,
        id: u64,
        close: bool,
        cx: &mut Context<Self>,
    ) -> bool {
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
}
