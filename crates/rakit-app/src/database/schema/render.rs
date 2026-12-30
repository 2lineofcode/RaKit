use super::*;

impl DatabaseView {
    pub fn schema_body(
        &self,
        form: &Schema,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let profile = self
            .profiles
            .iter()
            .find(|entry| entry.id == form.profile)
            .map(|entry| entry.label.as_str())
            .unwrap_or("");
        let target = if let Destination::Postgres { schema, .. } = &form.destination {
            format!("{profile} · {schema}")
        } else if form.table.is_empty() {
            profile.to_owned()
        } else {
            format!("{profile} · {}", form.table)
        };
        let note = |text: String| {
            div()
                .text_size(ui_text(11.))
                .text_color(rgb(theme.muted))
                .child(text)
        };
        let label = |text: &'static str| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .text_color(rgb(theme.secondary))
                .child(t(text))
        };
        let text = |caption, input: &Entity<InputState>, cx: &App| {
            crate::ui::form_field(caption, input, self.busy, window, cx, theme)
        };
        let area = |state, cx: &App| crate::ui::form_area(state, self.busy, window, cx, theme);
        let pick = |caption: &'static str, state: &Choices, cx: &mut App| {
            state.update(cx, |dropdown, _| dropdown.disabled = self.busy);
            crate::ui::dialog_field(t(caption), state.clone(), theme)
        };
        let body = div().flex().flex_col().gap(px(10.));
        match &form.form {
            Form::Table { name, columns, .. } => {
                let mut rows = div()
                    .id("database-create-columns")
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .max_h(px(250.))
                    .overflow_y_scroll();
                for (index, column) in columns.iter().enumerate() {
                    let key = column.id;
                    let toggle = |primary: bool, value: bool, name: &'static str| {
                        let enabled = !self.busy && (primary || !column.primary);
                        crate::ui::chip((name, key), t(name), value, enabled, theme).when(
                            enabled,
                            |chip| {
                                chip.on_click(cx.listener(move |view, _, _, cx| {
                                    if let Some(Dialog::Schema(form)) = &mut view.dialog
                                        && let Form::Table { columns, .. } = &mut form.form
                                        && let Some(column) = columns.get_mut(index)
                                    {
                                        if primary {
                                            column.primary = !value;
                                        } else {
                                            column.required = !value;
                                        }
                                        cx.notify();
                                    }
                                }))
                            },
                        )
                    };
                    let flags = [
                        toggle(true, column.primary, "PK"),
                        toggle(false, column.primary || column.required, "Required"),
                    ];
                    rows =
                        rows.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(div().flex_1().min_w_0().child(
                                    crate::ui::text_field_control(
                                        Input::new(&column.name).disabled(self.busy),
                                        column.name.focus_handle(cx).is_focused(window),
                                        None,
                                        Vec::new(),
                                        theme,
                                    ),
                                ))
                                .child(div().w(px(100.)).child(column.kind.clone()))
                                .children(flags)
                                .when(columns.len() > 1 && !self.busy, |row| {
                                    row.child(
                                        icon_button(
                                            ("database-create-drop-column", key),
                                            "trash",
                                            t("Remove column"),
                                            theme,
                                        )
                                        .on_click(
                                            cx.listener(move |view, _, _, cx| {
                                                if let Some(Dialog::Schema(form)) = &mut view.dialog
                                                    && let Form::Table { columns, .. } =
                                                        &mut form.form
                                                {
                                                    columns.remove(index);
                                                    cx.notify();
                                                }
                                            }),
                                        ),
                                    )
                                }),
                        );
                }
                let full = self.busy || columns.len() >= 64;
                body.child(text("Table name", name, cx)).child(rows).child(
                    crate::ui::dialog_button(
                        "database-create-add-column",
                        t("Add column"),
                        crate::ui::Kind::Plain,
                        !full,
                        theme,
                    )
                    .when(!full, |add| {
                        add.on_click(cx.listener(|view, _, window, cx| {
                            if let Some(Dialog::Schema(form)) = &mut view.dialog
                                && let Form::Table { columns, next, .. } = &mut form.form
                            {
                                columns.push(NewColumn::new(
                                    *next,
                                    matches!(form.destination, Destination::Postgres { .. }),
                                    window,
                                    cx,
                                ));
                                *next += 1;
                                cx.notify();
                            }
                        }))
                    }),
                )
            }
            Form::View { name, query } => body
                .child(note(target))
                .child(text("View name", name, cx))
                .child(label("View query").child(area(query, cx))),
            Form::Edit(edit) => {
                let body = body.child(note(target));
                let action = edit.actions[edit.selected];
                if let Some(preview) = &edit.preview {
                    return body
                        .when(matches!(action, Action::DropColumn), |body| {
                            body.child(note(
                                t("Dropping a column removes its stored values.").into(),
                            ))
                        })
                        .child(
                            div()
                                .id("database-schema-sql")
                                .max_h(px(280.))
                                .overflow_scroll()
                                .p(px(8.))
                                .bg(rgb(theme.panel))
                                .font_family("Menlo")
                                .child(preview.sql().to_owned()),
                        );
                }
                let fields = &edit.fields;
                let check = |name: &'static str, cx: &mut Context<Self>| {
                    crate::ui::checkbox(name, t(name), fields.checked, theme)
                        .on_click(cx.listener(|view, checked: &bool, _, cx| {
                            if let Some(Dialog::Schema(form)) = &mut view.dialog
                                && let Form::Edit(edit) = &mut form.form
                            {
                                edit.fields.checked = *checked;
                                cx.notify();
                            }
                        }))
                        .disabled(self.busy)
                };
                let parts = div().flex().flex_col().gap(px(8.));
                let parts = match action {
                    Action::RenameTable => parts.child(text("Name", &fields.name, cx)),
                    Action::AddColumn => parts
                        .child(text("Name", &fields.name, cx))
                        .child(pick("Data type", &fields.kind, cx))
                        .child(text("Default SQL literal", &fields.default, cx))
                        .child(check("Not Null", cx)),
                    Action::RenameColumn => parts
                        .child(pick("Column", &fields.object, cx))
                        .child(text("New name", &fields.name, cx)),
                    Action::DropColumn => parts.child(pick("Column", &fields.object, cx)),
                    Action::ColumnType => parts
                        .child(pick("Column", &fields.object, cx))
                        .child(pick("Data type", &fields.kind, cx)),
                    Action::ColumnDefault => parts
                        .child(pick("Column", &fields.object, cx))
                        .child(text("Default SQL literal", &fields.default, cx))
                        .child(note(t("Leave blank to drop the default.").into())),
                    Action::ColumnRequired => parts
                        .child(pick("Column", &fields.object, cx))
                        .child(check("Not Null", cx)),
                    Action::TableComment | Action::ColumnComment => parts
                        .when(matches!(action, Action::ColumnComment), |parts| {
                            parts.child(pick("Column", &fields.object, cx))
                        })
                        .child(label("Comment").child(area(&fields.body, cx))),
                    Action::Reference => parts
                        .child(text("New column name", &fields.name, cx))
                        .child(pick("Data type", &fields.kind, cx))
                        .child(text("Referenced table", &fields.target_table, cx))
                        .child(text("Referenced column", &fields.target_column, cx))
                        .child(pick("Update rule", &fields.update, cx))
                        .child(pick("Delete rule", &fields.delete, cx)),
                    Action::SaveForeignKey => parts
                        .child(pick("Replace existing", &fields.object, cx))
                        .child(text("Name for new or renamed object", &fields.name, cx))
                        .child(label("Columns").child(area(&fields.body, cx)))
                        .child(text("Referenced schema", &fields.target_schema, cx))
                        .child(text("Referenced table", &fields.target_table, cx))
                        .child(label("Referenced columns").child(area(&fields.target_columns, cx)))
                        .child(pick("Update rule", &fields.update, cx))
                        .child(pick("Delete rule", &fields.delete, cx)),
                    Action::DropForeignKey => {
                        parts.child(pick("Foreign key name", &fields.object, cx))
                    }
                    Action::SaveIndex => parts
                        .child(pick("Replace existing", &fields.object, cx))
                        .child(text("Name for new or renamed object", &fields.name, cx))
                        .child(label("Columns").child(area(&fields.body, cx)))
                        .child(check("Unique", cx)),
                    Action::DropIndex => parts.child(pick("Index name", &fields.object, cx)),
                    Action::SaveTrigger => parts
                        .child(pick("Replace existing", &fields.object, cx))
                        .child(text("Name for new or renamed object", &fields.name, cx))
                        .child(pick("Timing", &fields.timing, cx))
                        .child(pick("Event", &fields.event, cx))
                        .map(|parts| {
                            if matches!(form.destination, Destination::Postgres { .. }) {
                                parts
                                    .child(text("Function schema", &fields.target_table, cx))
                                    .child(text("Function name", &fields.target_column, cx))
                            } else {
                                parts.child(label("Trigger body").child(area(&fields.body, cx)))
                            }
                        }),
                    Action::DropTrigger => parts.child(pick("Trigger name", &fields.object, cx)),
                };
                body.child(pick("Action", &edit.selector, cx)).child(parts)
            }
        }
    }
}
