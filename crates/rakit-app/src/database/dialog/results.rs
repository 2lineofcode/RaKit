use super::*;

const OPERATORS: [(Operator, &str); 4] = [
    (Operator::Contains, "Contains"),
    (Operator::Equals, "Equals"),
    (Operator::IsNull, "Is NULL"),
    (Operator::IsNotNull, "Is not NULL"),
];

const FORMATS: [(export::Format, &str); 4] = [
    (export::Format::Csv, "Comma-separated values"),
    (export::Format::Tsv, "Tab-separated values for spreadsheets"),
    (export::Format::Json, "Structured data"),
    (export::Format::Markdown, "Table for docs and notes"),
];

impl DatabaseView {
    pub(in crate::database) fn open_filter(
        &mut self,
        tab: u64,
        column: String,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.grid_busy(tab) {
            return;
        }
        let Some(grid) = self.grid_mut(tab) else {
            return;
        };
        let applied = grid
            .filters
            .iter()
            .find(|filter| filter.column == column)
            .cloned();
        if applied.is_none() && grid.filters.len() >= sqlite::MAX_FILTERS {
            return;
        }
        let hint = self
            .grid_view(tab, cx)
            .and_then(|view| {
                let index = if view.column_by_index {
                    column.parse().ok()?
                } else {
                    view.data
                        .columns
                        .iter()
                        .position(|label| label == &column)?
                };
                Some(crate::database::edit::value_hint(
                    &view.column_info(index)?.data_type,
                ))
            })
            .unwrap_or_else(|| t("e.g. pending"));
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        if let Some(filter) = &applied {
            let value = filter.value.clone();
            input.update(cx, |input, cx| input.insert(value, window, cx));
        }
        let events = Self::submit_on_enter(&input, window, cx);
        input.focus_handle(cx).focus(window, cx);
        self.show(
            Dialog::Filter {
                tab,
                column,
                name,
                operator: applied
                    .as_ref()
                    .map_or(Operator::Contains, |filter| filter.operator),
                input,
                applied: applied.is_some(),
                _events: events,
            },
            cx,
        );
    }

    pub(in crate::database) fn open_results(
        &mut self,
        tab: u64,
        copy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.grid_busy(tab) || self.result_count(tab, cx) == 0 {
            return;
        }
        let format = export::Format::Csv;
        self.show_focused(Dialog::Results { tab, copy, format }, window, cx);
    }

    pub(super) fn format_cards(
        &self,
        format: export::Format,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut cards = div().flex().flex_wrap().gap(px(8.));
        for (index, &(option, description)) in FORMATS.iter().enumerate() {
            let checked = option == format;
            cards = cards.child(
                ui::choice_card(
                    ("database-format", index),
                    "file",
                    option.label(),
                    t(description),
                    checked,
                    theme,
                )
                .w(px(195.))
                .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    if key.modifiers.modified() {
                        return;
                    }
                    if matches!(key.key.as_str(), "space" | "enter")
                        && let Some(Dialog::Results { format, .. }) = &mut view.dialog
                    {
                        *format = option;
                        if key.key == "enter" {
                            view.submit_dialog(window, cx);
                        } else {
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }
                }))
                .on_click(cx.listener(move |view, _, _, cx| {
                    if let Some(Dialog::Results { format, .. }) = &mut view.dialog {
                        *format = option;
                        cx.notify();
                    }
                })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(note(t("Format").into(), theme))
            .child(cards)
            .into_any_element()
    }

    pub(super) fn filter_fields(
        &self,
        operator: Operator,
        input: &Entity<InputState>,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = OPERATORS
            .iter()
            .find(|entry| entry.0 == operator)
            .map_or("Contains", |entry| entry.1);
        let select = ui::value_button("database-operator", t(selected), false, theme)
            .w_full()
            .tab_index(0)
            .on_click(cx.listener(|view, event: &ClickEvent, window, cx| {
                let items = OPERATORS
                    .iter()
                    .map(|&(operator, label)| Item::new(label, Command::Operator(operator)))
                    .collect();
                view.open_menu(event.position(), items, window, cx);
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(field_label("Operator", theme).child(select))
            .when(operator.needs_value(), |body| {
                body.child(ui::form_field("Value", input, self.busy, window, cx, theme))
            })
            .into_any_element()
    }
}
