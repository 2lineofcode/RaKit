use super::*;

impl NotesView {
    pub(super) fn name_dialog(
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

    pub(super) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        self.focus(window, cx);
        cx.notify();
    }

    pub(super) fn dialog_view(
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
