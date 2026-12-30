use super::*;

/// A header's name and type, each with a tooltip where it is cut off.
#[derive(IntoElement)]
struct Heading {
    index: usize,
    name: SharedString,
    data_type: Option<SharedString>,
    primary_key: bool,
    not_null: bool,
    /// The width the two lines have.
    room: f32,
    theme: Theme,
}

impl RenderOnce for Heading {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let theme = self.theme;
        let marks = if self.primary_key { 17. } else { 0. } + if self.not_null { 10. } else { 0. };
        let hint = |line: Stateful<Div>, text: SharedString| {
            line.tooltip(move |window, cx| crate::ui::tooltip(text.clone()).build(window, cx))
        };
        let cut = overflows(
            &self.name,
            12.,
            FontWeight::SEMIBOLD,
            self.room - marks,
            window,
        );
        let name = div()
            .id(("database-heading-name", self.index))
            .flex()
            .items_center()
            .gap(px(3.))
            .min_w_0()
            .when(self.primary_key, |name| {
                name.child(icon("key", 14., theme.heading))
            })
            .when(self.not_null, |name| {
                name.child(div().flex_none().text_color(rgb(theme.error)).child("*"))
            })
            .child(div().min_w_0().truncate().child(self.name.clone()))
            .when(cut, |line| hint(line, self.name.clone()));
        let data_type = self.data_type.map(|data_type| {
            let cut = overflows(&data_type, 11., FontWeight::NORMAL, self.room, window);
            div()
                .id(("database-heading-type", self.index))
                .truncate()
                .text_size(ui_text(11.))
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(theme.muted))
                .child(data_type.clone())
                .when(cut, |line| hint(line, data_type))
        });
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(name)
            .children(data_type)
    }
}

impl DatabaseView {
    pub(super) fn grid_header(
        &self,
        id: u64,
        view: &View<'_>,
        theme: Theme,
        widths: &[f32],
        pinned_x: Pixels,
        cx: &mut Context<Self>,
    ) -> Div {
        let grid = view.grid;
        let columns = &view.data.columns;
        let busy = self.grid_busy(id);
        let line = rgb(theme.line);
        let shown = view.rows.clone();
        let chosen = shown
            .iter()
            .filter(|(index, _)| grid.selected.contains(index))
            .count();
        let all = !shown.is_empty() && chosen == shown.len();
        let mut head = div()
            .relative()
            .flex()
            .flex_none()
            .h(px(HEAD))
            .bg(rgb(theme.panel))
            .border_b_1()
            .border_color(line)
            .text_color(rgb(theme.heading))
            .child(div().flex_none().w(px(CONTROL)));
        let header_control = row_control(usize::MAX, pinned_x, theme)
            .debug_selector(|| "database-grid-pinned-header".into())
            .bg(rgb(theme.panel))
            .child(
                crate::ui::select_box("database-select-all", t("Select visible rows"), all, theme)
                    .indeterminate(chosen > 0 && !all)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.grid_busy(id) {
                            return;
                        }
                        if let Some(grid) = this.grid_mut(id) {
                            for (index, _) in shown.iter() {
                                if all {
                                    grid.selected.remove(index);
                                } else {
                                    grid.selected.insert(*index);
                                }
                            }
                            cx.notify();
                        }
                    })),
            );
        for (index, column) in columns.iter().enumerate() {
            // A query result names columns by position, as labels may repeat.
            let key = if !view.column_by_index {
                column.clone()
            } else {
                index.to_string()
            };
            let info = view.column_info(index);
            let sorted = grid
                .sort
                .as_ref()
                .filter(|sort| sort.column == key)
                .map(|sort| sort.descending);
            let filtered = grid.filters.iter().any(|filter| filter.column == key);
            // Padding and border; then the two buttons and their gaps.
            let buttons = 44.;
            let title = Heading {
                index,
                name: column.clone().into(),
                data_type: info
                    .filter(|info| !info.data_type.is_empty())
                    .map(|info| info.data_type.clone().into()),
                primary_key: info.is_some_and(|info| info.primary_key),
                not_null: info.is_some_and(|info| info.not_null),
                room: widths[index] - 19. - buttons,
                theme,
            };
            let sort_key = key.clone();
            let sort = icon_button(
                ("database-sort", index),
                if sorted == Some(true) {
                    "arrow-down"
                } else {
                    "arrow-up"
                },
                tf("Sort {0}", &[column]),
                theme,
            )
            .size(px(20.))
            .when(busy, |button| button.opacity(0.35))
            .when(sorted.is_some(), |button| button.bg(rgb(theme.accent_soft)))
            .on_click(cx.listener(move |this, _, _, cx| {
                let key = sort_key.clone();
                this.browse(id, cx, |grid| {
                    // Ascending, then descending, then the source's own order.
                    grid.sort = match grid.sort.take() {
                        Some(sort) if sort.column == key => {
                            (!sort.descending).then_some(sqlite::Sort {
                                column: key,
                                descending: true,
                            })
                        }
                        _ => Some(sqlite::Sort {
                            column: key,
                            descending: false,
                        }),
                    };
                    grid.offset = 0;
                })
            }));
            let (filter_key, label) = (key.clone(), column.clone());
            let filter = icon_button(
                ("database-filter", index),
                if filtered {
                    "filter-filled"
                } else {
                    "filter-outline"
                },
                tf("Filter {0}", &[column]),
                theme,
            )
            .size(px(20.))
            .when(busy, |button| button.opacity(0.35))
            .when(filtered, |button| button.bg(rgb(theme.accent_soft)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_filter(id, filter_key.clone(), label.clone(), window, cx)
            }));
            let resize_label = SharedString::from(tf("Resize column {0}", &[column]));
            let handle = resize_handle(
                ("database-resize", index),
                Axis::Horizontal,
                HandleLine::End,
                false,
                theme,
            )
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .tab_index(0)
            .aria_label(resize_label.clone())
            .tooltip(move |window, cx| crate::ui::tooltip(resize_label.clone()).build(window, cx))
            .on_key_down({
                let columns = columns.clone();
                cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                    let key = &event.keystroke;
                    if key.modifiers.modified() {
                        return;
                    }
                    let delta = match key.key.as_str() {
                        "left" => -16.,
                        "right" => 16.,
                        _ => return,
                    };
                    if let Some(grid) = view.grid_mut(id) {
                        let width = grid.width(&columns, index) + delta;
                        grid.set_width(&columns, index, width);
                        cx.stop_propagation();
                        cx.notify();
                    }
                })
            })
            .hover(|handle| handle.bg(rgb(theme.accent)))
            .on_drag(
                ColumnResize {
                    tab: id,
                    column: index,
                },
                {
                    let focus = grid.focus.clone();
                    move |_, _, window, cx| {
                        focus.focus(window, cx);
                        cx.new(|_| Empty)
                    }
                },
            )
            .on_click({
                let columns = columns.clone();
                cx.listener(move |this, event: &ClickEvent, _, cx| {
                    if event.click_count() == 2
                        && let Some(grid) = this.grid_mut(id)
                    {
                        grid.set_width(&columns, index, crate::database::result::COLUMN);
                        cx.notify();
                    }
                })
            });
            head = head.child(
                div()
                    .debug_selector(|| format!("database-grid-column-{index}"))
                    .relative()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .h_full()
                    .w(px(widths[index]))
                    .px(px(8.))
                    .border_r_1()
                    .border_color(line)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title)
                    .child(sort)
                    .child(filter)
                    .child(handle),
            );
        }

        head.child(header_control)
    }
}
