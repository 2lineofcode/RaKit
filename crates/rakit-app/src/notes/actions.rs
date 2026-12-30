use super::*;

impl NotesView {
    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
    }

    /// The title being typed, when it differs from the note.
    pub(super) fn title_draft(&self, cx: &App) -> Option<String> {
        let note = self.note()?;
        let value = self.title.read(cx).value().to_string();
        (value != note.title).then_some(value)
    }

    pub(super) fn commit_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    pub(super) fn create(
        &mut self,
        folder: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.create_body(folder, String::new(), window, cx);
    }

    pub(super) fn create_body(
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

    pub(super) fn move_items(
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

    pub(super) fn delete(&mut self, items: Vec<Item>, window: &mut Window, cx: &mut Context<Self>) {
        self.operate(
            Box::new(move |vault| vault.delete(&items).map(Outcome::Workspace)),
            window,
            cx,
        );
    }

    pub(super) fn import_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
}
