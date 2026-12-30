use super::*;

impl DatabaseView {
    fn dialog_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        if keys.key != "escape"
            && !keys.modifiers.modified()
            && let Some(Dialog::Results { format, .. }) = &mut self.dialog
        {
            match keys.key.as_str() {
                "right" | "down" => *format = format.next(),
                "left" | "up" => *format = format.next().next().next(),
                "enter" if self.dialog_focus.is_focused(window) => {
                    cx.stop_propagation();
                    self.submit_dialog(window, cx);
                    return;
                }
                _ => return,
            }
            self.dialog_focus.focus(window, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if keys.key == "escape" {
            cx.stop_propagation();
            if !self.snippet_cancel(window, cx) {
                self.close_dialog(window, cx);
            }
        }
    }

    pub(in crate::database) fn dialog_layer(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let button = |id: &'static str, label: &'static str, kind: Tone, enabled: bool| {
            dialog_button(id, t(label), kind, enabled, theme)
        };
        let mut width = 500.;
        let mut heading = div().flex().items_center().justify_between().gap(px(14.));
        let glyph = match dialog {
            Dialog::QueryFile(_) => "save",
            Dialog::Snippets(_) => "bookmark",
            Dialog::PostgresPassword { .. } => "key",
            Dialog::Rename { .. } | Dialog::Cell { .. } => "pencil",
            Dialog::Remove { .. } | Dialog::Delete { .. } => "trash",
            Dialog::Filter { .. } => "filter",
            Dialog::Results { .. } => "cloud-download",
            Dialog::SqlAi(_) => "sparkles",
            Dialog::Write { .. } => "play",
            Dialog::Wizard(_) => "database",
            _ => "table",
        };
        let title = |text: String| dialog_title(glyph, text, theme);
        let cancellable = !self.busy || self.connecting();
        let cancel = button("database-dialog-cancel", "Cancel", Tone::Plain, cancellable).when(
            cancellable,
            |cancel| {
                cancel.on_click(cx.listener(|view, _, window, cx| view.close_dialog(window, cx)))
            },
        );
        let submit = |id: &'static str, label: &'static str, kind: Tone, enabled: bool| {
            button(id, label, kind, enabled).when(enabled, |submit| {
                submit.on_click(cx.listener(|view, _, window, cx| view.submit_dialog(window, cx)))
            })
        };
        let mut actions = dialog_footer(theme);
        let body: AnyElement = match dialog {
            Dialog::QueryFile(form) => {
                width = 440.;
                heading = heading.child(title(t(Self::file_form_title(form)).into()));
                self.file_form_body(form, theme, window, cx)
                    .into_any_element()
            }
            Dialog::Snippets(library) => {
                heading = heading
                    .child(title(t("SQL snippets").into()))
                    .child(ui::dialog_close("database-snippets-close", theme).on_click(
                        cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                    ));
                self.snippets_body(library, theme, window, cx)
                    .into_any_element()
            }
            Dialog::SqlAi(dialog) => {
                width = f32::from(window.viewport_size().width - px(28.)).clamp(280., 520.);
                let target = self.label(dialog.profile).unwrap_or_default();
                let engine = dialog.engine_label();
                heading = heading.child(title(t("SQL AI").into())).child(
                    div()
                        .min_w_0()
                        .truncate()
                        .rounded(px(ui::CONTROL_RADIUS))
                        .px(px(8.))
                        .py(px(3.))
                        .bg(rgb(theme.control))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(format!("{target} · {engine}")),
                );
                actions = self.ai_actions(dialog, theme, cx);
                self.ai_body(
                    dialog,
                    theme,
                    (window.viewport_size().height - px(150.)).max(px(120.)),
                    window,
                    cx,
                )
                .into_any_element()
            }
            Dialog::Schema(form) => {
                heading = heading.child(title(t(form.title()).into()));
                actions = actions.child(cancel);
                if form.reviewing() {
                    actions = actions.child(
                        button("database-schema-back", "Back", Tone::Plain, !self.busy).when(
                            !self.busy,
                            |back| {
                                back.on_click(cx.listener(|view, _, _, cx| view.schema_back(cx)))
                            },
                        ),
                    );
                }
                actions = actions.child(submit(
                    "database-schema-submit",
                    form.submit(self.busy),
                    Tone::Primary,
                    !self.busy && form.ready(cx),
                ));
                div()
                    .id("database-schema-body")
                    .max_h((window.viewport_size().height - px(150.)).max(px(120.)))
                    .overflow_y_scroll()
                    .child(self.schema_body(form, theme, window, cx))
                    .into_any_element()
            }
            Dialog::Wizard(wizard) => {
                heading = heading
                    .child(title(
                        t(if wizard.editing() {
                            "Edit connection"
                        } else {
                            "Add Database Connection"
                        })
                        .into(),
                    ))
                    .child(ui::dialog_close("database-wizard-close", theme).on_click(
                        cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                    ));
                self.wizard_body(wizard, theme, window, cx)
                    .into_any_element()
            }
            Dialog::Rename { input, .. } => {
                heading = heading.child(title(t("Rename connection").into()));
                actions = actions.child(cancel).child(submit(
                    "database-dialog-save",
                    "Save",
                    Tone::Primary,
                    !self.busy,
                ));
                ui::form_field("Connection name", input, self.busy, window, cx, theme)
                    .into_any_element()
            }
            Dialog::PostgresPassword {
                label,
                target,
                input,
                remember,
                ..
            } => {
                heading = heading.child(title(tf("Connect to {0}", &[label])));
                actions = actions.child(cancel).child(submit(
                    "database-postgres-connect",
                    "Connect",
                    Tone::Primary,
                    !self.busy,
                ));
                self.password_fields(target, input, *remember, theme, window, cx)
            }
            Dialog::Remove { label, .. } => {
                heading = heading.child(title(t("Remove connection").into()));
                actions = actions.child(cancel).child(submit(
                    "database-dialog-remove",
                    "Remove",
                    Tone::Danger,
                    !self.busy,
                ));
                note(tf("Remove saved connection {0}?", &[label]), theme).into_any_element()
            }
            Dialog::Filter {
                tab,
                column,
                name,
                operator,
                input,
                applied,
                ..
            } => {
                heading = heading.child(title(tf("Filter {0}", &[name])));
                if *applied {
                    let (tab, column) = (*tab, column.clone());
                    actions = actions.child(
                        button(
                            "database-filter-clear",
                            "Clear filter",
                            Tone::Plain,
                            !self.busy,
                        )
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                view.close_dialog(window, cx);
                                view.browse(tab, cx, |grid| {
                                    grid.filters.retain(|entry| entry.column != column);
                                    grid.offset = 0;
                                });
                            },
                        )),
                    );
                }
                actions = actions.child(cancel).child(submit(
                    "database-filter-apply",
                    "Apply filter",
                    Tone::Primary,
                    !self.busy,
                ));
                self.filter_fields(*operator, input, theme, window, cx)
            }
            Dialog::Results { tab, copy, format } => {
                width = 440.;
                let count =
                    crate::database::result::format_count(self.result_count(*tab, cx) as u64);
                heading = heading
                    .child(title(
                        t(if *copy {
                            "Copy results"
                        } else {
                            "Export results"
                        })
                        .into(),
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.secondary))
                            .child(t(if *copy {
                                "Rows to copy"
                            } else {
                                "Rows to export"
                            }))
                            .child(div().text_color(rgb(theme.text)).child(count)),
                    );
                actions = actions.child(cancel).child(submit(
                    "database-results-submit",
                    if *copy { "Copy" } else { "Export" },
                    Tone::Primary,
                    !self.busy,
                ));
                self.format_cards(*format, theme, cx)
            }
            Dialog::Details { number, fields, .. } => {
                heading = heading
                    .child(title(tf(
                        "Row {0}",
                        &[&crate::database::result::format_count(*number as u64)],
                    )))
                    .child(ui::dialog_close("database-details-close", theme).on_click(
                        cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                    ));
                self.detail_fields(fields, theme)
            }
            Dialog::Cell {
                name,
                number,
                input,
                original,
                nullable,
                null,
                ..
            } => {
                heading = heading.child(title(t("Edit cell").into()));
                let next = (!*null).then(|| input.read(cx).value().to_string());
                actions = actions.child(
                    note(
                        t(if cfg!(target_os = "linux") {
                            "Shift+Enter adds a new line · Enter saves"
                        } else {
                            "⇧↵ adds a new line · ↵ saves"
                        })
                        .into(),
                        theme,
                    )
                    .mr_auto(),
                );
                let set_null = nullable.then(|| {
                    ui::chip("database-cell-null", "NULL", *null, !self.busy, theme)
                        .tooltip(|window, cx| ui::tooltip(t("Set to NULL")).build(window, cx))
                        .on_click(cx.listener(|view, _, _, cx| {
                            if let Some(Dialog::Cell { null, .. }) = &mut view.dialog {
                                *null = !*null;
                                cx.notify();
                            }
                        }))
                });
                actions = actions.child(cancel).child(submit(
                    "database-cell-save",
                    if self.busy { "Saving…" } else { "Save" },
                    Tone::Primary,
                    !self.busy && next != *original,
                ));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .min_h(px(ui::COMPACT_HEIGHT))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name.clone()),
                            )
                            .child(note(tf("Row {0}", &[&number.to_string()]), theme))
                            .child(div().flex_1())
                            .children(set_null),
                    )
                    .child(
                        ui::form_area(input, self.busy, window, cx, theme)
                            .font_family("Menlo")
                            .when(*null, |area| area.opacity(0.55)),
                    )
                    .into_any_element()
            }
            Dialog::Row(form) => {
                width = 540.;
                let label = match form.kind {
                    Kind::Add => "Add row",
                    Kind::Edit(_) => "Edit row",
                    Kind::Duplicate(_) => "Duplicate row",
                };
                let target = if form.number == 0 {
                    form.target.table.clone()
                } else {
                    format!(
                        "{} · {}",
                        form.target.table,
                        tf("Row {0}", &[&form.number.to_string()])
                    )
                };
                heading = heading
                    .justify_start()
                    .child(title(t(label).into()))
                    .child(note(target, theme).min_w_0().truncate());
                actions = actions.child(cancel).child(submit(
                    "database-row-submit",
                    if self.busy {
                        "Working…"
                    } else if matches!(form.kind, Kind::Edit(_)) {
                        "Save changes"
                    } else {
                        label
                    },
                    Tone::Primary,
                    !self.busy && form.can_submit(cx),
                ));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .when(matches!(form.kind, Kind::Duplicate(_)), |body| {
                        body.child(note(
                            t("Unchanged fields are copied from the source. Change any values that must be unique.").into(),
                            theme,
                        ))
                    })
                    .child(self.row_fields(form, theme, window, cx))
                    .into_any_element()
            }
            Dialog::Write {
                tab,
                path,
                sql,
                label,
                ..
            } => {
                heading = heading.child(title(t("Run data change").into()));
                actions = actions.child(cancel).child(submit(
                    "database-write-submit",
                    "Apply changes",
                    Tone::Primary,
                    !self.busy,
                ));
                self.write_preview(*tab, path.as_deref(), label, sql, theme)
            }
            Dialog::Delete {
                target,
                rows,
                numbers,
                ..
            } => {
                let table = &target.table;
                heading = heading.child(title(t("Delete rows").into()));
                actions = actions.child(cancel).child(submit(
                    "database-delete-submit",
                    if self.busy {
                        "Working…"
                    } else {
                        "Delete rows"
                    },
                    Tone::Danger,
                    !self.busy,
                ));
                self.delete_preview(table, rows.len(), numbers, theme)
            }
        };
        let surface = dialog_panel(theme)
            .debug_selector(|| "database-dialog".into())
            .track_focus(&self.dialog_focus)
            // Taken before the text area, so no newline is typed first: Enter
            // saves a cell (Shift+Enter breaks the line), ⌘↵ submits a row form.
            .capture_action(cx.listener(|view, action: &Enter, window, cx| {
                let submits = match view.dialog {
                    Some(Dialog::Cell { .. }) => !action.shift,
                    Some(Dialog::Row(_)) => action.secondary,
                    _ => false,
                };
                if submits {
                    cx.stop_propagation();
                    view.submit_dialog(window, cx);
                }
            }))
            .on_key_down(cx.listener(Self::dialog_key))
            .w(px(width))
            .child(heading.when(
                !matches!(
                    dialog,
                    Dialog::Wizard(_) | Dialog::Snippets(_) | Dialog::Details { .. }
                ),
                |heading| {
                    heading.child(ui::dialog_close("database-dialog-close", theme).when(
                        cancellable,
                        |close| {
                            close.on_click(
                                cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                            )
                        },
                    ))
                },
            ))
            .children(
                self.dialog_error
                    .filter(|_| !matches!(dialog, Dialog::Wizard(_)))
                    .map(|error| div().text_color(rgb(theme.error)).child(t(error))),
            )
            .child(body)
            .when(
                !matches!(
                    dialog,
                    Dialog::Details { .. }
                        | Dialog::Wizard(_)
                        | Dialog::Snippets(_)
                        | Dialog::QueryFile(_)
                ),
                |surface| surface.child(actions),
            );
        let size = window.viewport_size();
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    ui::scrim()
                        .relative()
                        .p_0()
                        .id("database-backdrop")
                        .w(size.width)
                        .h(size.height)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                        )
                        .child(
                            // The panel occludes the backdrop. Stopping the press
                            // here would also keep its text from being selected.
                            surface.dialog_in("database-dialog"),
                        ),
                ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
