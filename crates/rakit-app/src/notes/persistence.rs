use super::*;

impl NotesView {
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

    pub(super) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn put(&mut self, note: Note, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn edit_body(&mut self, body: String, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn flush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.debounce = None;
        self.failed = false;
        self.run(window, cx);
    }

    pub(super) fn operate(
        &mut self,
        operation: Operation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
}
