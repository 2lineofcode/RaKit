use super::*;

impl DatabaseView {
    fn internal(&self, id: u64) -> bool {
        self.tabs
            .iter()
            .find(|tab| tab.id == id)
            .is_some_and(|tab| self.internal_profile(tab.profile))
    }

    pub(in crate::database) fn result_toolbar(
        &self,
        id: u64,
        view: &View<'_>,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let button = |name: &'static str, glyph: &'static str, label: &'static str| {
            icon_button(name, glyph, t(label), theme).size(px(26.))
        };
        let action = |name: &'static str, glyph: &'static str, label: &'static str, color| {
            crate::ui::action_button(name, glyph, t(label), color, theme)
        };
        let chosen = view.chosen();
        let edit_row = match chosen.as_slice() {
            [(index, _)] => Some(*index),
            // Not a row that the page search hides.
            [] => view
                .grid
                .active
                .map(|(row, _)| row)
                .filter(|row| view.rows.iter().any(|shown| shown.0 == *row)),
            _ => None,
        }
        .filter(|&index| self.row_editable(view, index));
        let deletable = !chosen.is_empty()
            && chosen
                .iter()
                .all(|&(index, _)| self.can_delete_row(view, index));
        let mut bar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .py(px(6.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted))
            .child(
                div()
                    .w(px(220.))
                    .mr(px(4.))
                    .capture_action(cx.listener(move |this, _: &MoveDown, window, cx| {
                        if this.enter_grid(id, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .child(crate::ui::text_field_control(
                        Input::new(&view.grid.search).cleanable(true),
                        view.grid.search.focus_handle(cx).is_focused(window),
                        Some("search"),
                        Vec::new(),
                        theme,
                    )),
            )
            .child(
                button("database-reload", "refresh", "Reload")
                    .when(self.grid_busy(id), |button| button.opacity(0.35))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.grid_busy(id) {
                            this.command(Command::Reload(id), window, cx);
                        }
                    })),
            );
        if self.can_add_row(view) {
            bar = bar.child(
                action("database-add-row", "plus", "Add row", theme.text).on_click(cx.listener(
                    move |this, _, window, cx| this.command(Command::AddRow(id), window, cx),
                )),
            );
        }
        if let Some(index) = edit_row {
            bar = bar.child(
                action("database-edit-row", "pencil", "Edit row", theme.text).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.command(Command::EditRow(id, index), window, cx)
                    }),
                ),
            );
        }
        if deletable {
            let rows: Vec<_> = chosen.clone();
            bar = bar.child(
                action("database-delete-rows", "trash", "Delete rows", theme.error).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.command(Command::DeleteRows(id, rows.clone()), window, cx)
                    }),
                ),
            );
        }
        let empty = view.rows.is_empty() || self.grid_busy(id);
        bar = bar.child(
            action(
                "database-result-actions",
                "cloud-download",
                "Export",
                theme.secondary,
            )
            .when(empty, |button| button.opacity(0.35))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let items = vec![
                    Item::new("Copy results", Command::CopyResults(id)).disabled(empty),
                    Item::new("Export results", Command::ExportResults(id))
                        .disabled(empty || this.result_export.is_some()),
                ];
                this.open_menu(event.position(), items, window, cx);
            })),
        );
        if view.grid.filtered() {
            bar = bar.child(
                action(
                    "database-reset",
                    "discard",
                    "Reset filters and sort",
                    theme.warning,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.browse(id, cx, |grid| {
                        grid.filters.clear();
                        grid.sort = None;
                        grid.offset = 0;
                    })
                })),
            );
        }
        if !chosen.is_empty() {
            let text = if chosen.len() == 1 {
                "{0} row selected"
            } else {
                "{0} rows selected"
            };
            bar = bar.child(
                badge(tf(text, &[&format_count(chosen.len() as u64)]), None, theme).ml(px(6.)),
            );
        }
        if self.internal(id) {
            bar = bar.child(
                div()
                    .id("database-read-only")
                    .tab_index(0)
                    .aria_label(t("RaKit's internal database is read-only here."))
                    .tooltip(|window, cx| {
                        crate::ui::tooltip(t("RaKit's internal database is read-only here."))
                            .build(window, cx)
                    })
                    .child(badge(t("Read-only").to_owned(), Some(theme.warning), theme)),
            );
        }
        bar
    }
}
