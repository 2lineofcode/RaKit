use super::*;

fn can_generate_uuid(name: &str, data_type: &str) -> bool {
    let data_type = data_type.trim().to_ascii_lowercase();
    if data_type == "uuid" {
        return true;
    }
    if !name.eq_ignore_ascii_case("id") && !name.eq_ignore_ascii_case("uuid") {
        return false;
    }
    if matches!(
        data_type.as_str(),
        "text" | "clob" | "varchar" | "nvarchar" | "character varying"
    ) {
        return true;
    }
    let Some((kind, length)) = data_type
        .strip_suffix(')')
        .and_then(|value| value.split_once('('))
    else {
        return false;
    };
    let length = length.trim();
    matches!(
        kind.trim_end(),
        "varchar" | "nvarchar" | "character varying" | "char" | "character" | "nchar"
    ) && length.bytes().all(|digit| digit.is_ascii_digit())
        && length.parse::<usize>().is_ok_and(|length| length >= 36)
}

impl DatabaseView {
    pub(in crate::database) fn open_details(
        &mut self,
        tab: u64,
        row: usize,
        number: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.grid_view(tab, cx) else {
            return;
        };
        let Some(values) = view.data.rows.get(row) else {
            return;
        };
        let fields = view
            .data
            .columns
            .iter()
            .cloned()
            .zip(values.iter().cloned())
            .collect();
        self.show_focused(
            Dialog::Details {
                tab,
                number,
                fields,
            },
            window,
            cx,
        );
    }

    pub(in crate::database) fn open_cell(
        &mut self,
        tab: u64,
        row: usize,
        column: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.grid_view(tab, cx) else {
            return;
        };
        if !self.cell_editable(&view, row, column) {
            return;
        }
        let Some(page) = view.page else { return };
        let Some(snapshot) = page.snapshots.get(row).cloned().flatten() else {
            return;
        };
        let Some(target) = self.edit_target(tab) else {
            return;
        };
        let field = &page.fields[column];
        let (name, nullable) = (field.name.clone(), !field.not_null);
        let value = snapshot.value(&name);
        let original = match value {
            Some(edit::Value::Null) | None => None,
            value => Some(value_text(value)),
        };
        let number = view
            .rows
            .iter()
            .find(|entry| entry.0 == row)
            .map_or(row + 1, |entry| entry.1);
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 16)
                .placeholder(crate::database::edit::value_hint(&field.declared))
        });
        let text = original.clone().unwrap_or_default();
        input.update(cx, |input, cx| input.set_value(text, window, cx));
        let events = cx.subscribe(&input, |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(Dialog::Cell { null, .. }) = &mut view.dialog
            {
                *null = false;
                cx.notify();
            }
        });
        input.focus_handle(cx).focus(window, cx);
        self.show(
            Dialog::Cell {
                tab,
                target,
                name,
                number,
                input,
                null: original.is_none(),
                original,
                snapshot,
                nullable,
                _events: events,
            },
            cx,
        );
    }

    pub(in crate::database) fn open_delete(
        &mut self,
        tab: u64,
        chosen: &[(usize, usize)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.grid_view(tab, cx) else {
            return;
        };
        if !chosen
            .iter()
            .all(|&(index, _)| self.can_delete_row(&view, index))
        {
            return;
        }
        let Some(page) = view.page else { return };
        let rows: Option<Vec<_>> = chosen
            .iter()
            .map(|&(index, _)| page.snapshots.get(index).cloned().flatten())
            .collect();
        let Some(rows) = rows.filter(|rows| !rows.is_empty()) else {
            return;
        };
        let Some(target) = self.edit_target(tab) else {
            return;
        };
        let dialog = Dialog::Delete {
            tab,
            target,
            rows,
            numbers: chosen.iter().map(|row| row.1).collect(),
        };
        self.show_focused(dialog, window, cx);
    }

    pub(super) fn row_fields(
        &self,
        form: &Form,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut fields = div()
            .id("database-row-fields")
            .flex()
            .flex_col()
            .gap(px(12.))
            .max_h((window.viewport_size().height - px(230.)).clamp(px(120.), px(460.)))
            .overflow_y_scroll()
            .p(px(2.));
        for (index, field) in form.fields.iter().enumerate() {
            let changed = field.overridden();
            let mut head = div()
                .flex()
                .items_center()
                .gap(px(6.))
                .min_h(px(ui::COMPACT_HEIGHT))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.heading))
                        .child(field.name.clone()),
                )
                .when(field.required, |head| {
                    head.child(div().text_color(rgb(theme.error)).child("*"))
                })
                .child(
                    div()
                        .flex_none()
                        .text_size(ui_text(10.))
                        .text_color(rgb(theme.muted))
                        .child(field.declared.clone()),
                )
                .child(div().flex_1());
            if !field.required && changed {
                head = head.child(
                    icon_button(
                        ("database-revert", index),
                        "discard",
                        t("Reset value"),
                        theme,
                    )
                    .size(px(ui::COMPACT_HEIGHT))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(Dialog::Row(form)) = &mut view.dialog {
                            form.reset(index, window, cx);
                            cx.notify();
                        }
                    })),
                );
            }
            if can_generate_uuid(&field.name, &field.declared) {
                head = head.child(
                    icon_button(
                        ("database-uuid", index),
                        "sparkles",
                        tf("Generate UUID for {0}", &[&field.name]),
                        theme,
                    )
                    .size(px(ui::COMPACT_HEIGHT))
                    .when(!self.busy, |button| {
                        button.on_click(cx.listener(move |view, _, window, cx| {
                            if let Some(Dialog::Row(form)) = &mut view.dialog
                                && let Some(field) = form.fields.get_mut(index)
                            {
                                let id = uuid::Uuid::new_v4().to_string();
                                field
                                    .input
                                    .update(cx, |input, cx| input.set_value(id, window, cx));
                                field.input.focus_handle(cx).focus(window, cx);
                                field.touched = true;
                                field.missing = false;
                                field.null = false;
                                cx.notify();
                            }
                        }))
                    }),
                );
            }
            if field.nullable {
                head = head.child(
                    ui::chip(
                        ("database-null", index),
                        "NULL",
                        field.null,
                        !self.busy,
                        theme,
                    )
                    .when(!self.busy, |chip| {
                        chip.on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(Dialog::Row(form)) = &mut view.dialog
                                && let Some(field) = form.fields.get_mut(index)
                            {
                                // The text is kept: turning NULL off restores it.
                                field.null = !field.null;
                                cx.notify();
                            }
                        }))
                    }),
                );
            }
            fields = fields.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(4.))
                    .child(head)
                    .child(
                        ui::text_area_control(
                            Textarea::new(&field.input)
                                .aria_label(field.name.clone())
                                .small()
                                .disabled(self.busy),
                            field.input.focus_handle(cx).is_focused(window),
                            theme,
                        )
                        .font_family("Menlo"),
                    )
                    .when(field.missing, |field| {
                        field.child(
                            div()
                                .text_color(rgb(theme.error))
                                .child(t("Enter a value.")),
                        )
                    }),
            );
        }
        fields
    }

    pub(super) fn detail_fields(
        &self,
        fields: &[(String, Option<String>)],
        theme: Theme,
    ) -> AnyElement {
        let mut list = div()
            .id("database-details")
            .flex()
            .flex_col()
            .max_h(px(420.))
            .overflow_y_scroll()
            .px(px(2.));
        for (index, (name, value)) in fields.iter().enumerate() {
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(10.))
                    .py(px(5.))
                    .when(index > 0, |line| {
                        line.border_t_1().border_color(rgb(theme.line))
                    })
                    .child(
                        div()
                            .w(relative(0.32))
                            .flex_none()
                            .text_color(rgb(theme.secondary))
                            .child(name.clone()),
                    )
                    .child(div().flex_1().min_w_0().map(|cell| {
                        match value {
                            Some(value) => cell
                                .debug_selector(move || format!("database-detail-value-{index}"))
                                .child(Label::new(value.clone()).selectable(true)),
                            None => cell
                                .italic()
                                .text_color(rgb(theme.muted))
                                .child(Label::new("NULL").selectable(true)),
                        }
                    })),
            );
        }
        list.into_any_element()
    }
}
