use super::*;

impl DatabaseView {
    pub(super) fn file_form(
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

    pub(in crate::database) fn submit_file_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(in crate::database) fn file_form_body(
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

    pub(in crate::database) fn file_form_title(form: &Form) -> &'static str {
        form.title
    }
}
