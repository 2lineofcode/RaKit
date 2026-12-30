use super::*;

impl DatabaseView {
    pub(super) fn grid_rows(
        &self,
        id: u64,
        view: &View<'_>,
        theme: Theme,
        cells: Rc<Vec<f32>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let grid = view.grid;
        let line = rgb(theme.line);
        let rows = view.previews();
        let selected = grid.selected.clone();
        let active = grid.active;
        let this = cx.entity().downgrade();
        let focus = grid.focus.clone();
        let scrolled = grid.across.clone();
        if rows.is_empty() {
            div().flex_1().into_any_element()
        } else {
            let mut list = uniform_list("database-rows", rows.len(), move |range, window, _| {
                // Layout has clamped the offset by now.
                let pinned = (-scrolled.offset().x).max(px(0.));
                // Columns outside the window are drawn as empty space.
                let limit = f32::from(scrolled.max_offset().x).max(0.);
                let from = (-f32::from(scrolled.offset().x)).clamp(0., limit) - OVERSCAN;
                let to = from + f32::from(window.viewport_size().width) + 2. * OVERSCAN;
                range
                    .map(|position| {
                        let (index, number, values) = &rows[position];
                        let (index, number) = (*index, *number);
                        let row_number = format_count(number as u64);
                        let chosen = selected.contains(&index);
                        let marked = chosen || active.is_some_and(|(row, _)| row == index);
                        let select = this.clone();
                        let details = this.clone();
                        let row_menu = this.clone();
                        let mut row = div()
                            .relative()
                            .flex()
                            .h(px(ROW))
                            .border_b_1()
                            .border_color(line)
                            .when(position % 2 == 1, |row| row.bg(rgb(theme.panel)))
                            .when(marked, |row| row.bg(rgba((theme.accent << 8) | 0x17)))
                            .child(div().flex_none().w(px(CONTROL)));
                        let row_control = row_control(index, pinned, theme)
                            .bg(rgb(if marked {
                                theme.accent_soft
                            } else {
                                theme.panel
                            }))
                            .text_color(rgb(theme.muted))
                            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                                let _ = row_menu.update(cx, |view, cx| {
                                    if view.grid_busy(id) {
                                        return;
                                    }
                                    let items = view.cell_items(id, index, None, cx);
                                    view.open_menu(event.position, items, window, cx);
                                });
                            })
                            .child(
                                crate::ui::select_box(
                                    ("database-select", index),
                                    tf("Select row {0}", &[&row_number]),
                                    chosen,
                                    theme,
                                )
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let _ = select.update(cx, |this, cx| {
                                        this.select_row(id, Some(index), cx)
                                    });
                                }),
                            )
                            .child(
                                div()
                                    .id(("database-number", index))
                                    .role(Role::Button)
                                    .aria_label(tf("View row {0}", &[&row_number]))
                                    .tab_index(0)
                                    .focus_visible(|cell| cell.bg(rgb(theme.accent_soft)))
                                    .flex_1()
                                    .px(px(2.))
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .hover(|cell| {
                                        cell.bg(rgb(theme.raised)).text_color(rgb(theme.heading))
                                    })
                                    .child(row_number)
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        let _ = details.update(cx, |this, cx| {
                                            this.open_details(id, index, number, window, cx)
                                        });
                                    }),
                            );
                        let mut left = CONTROL;
                        for (column, value) in values.iter().enumerate() {
                            let start = left;
                            left += cells[column];
                            if left < from || start > to {
                                row = row.child(div().flex_none().w(px(cells[column])));
                                continue;
                            }
                            let current = active == Some((index, column));
                            let (click, menu, focus) = (this.clone(), this.clone(), focus.clone());
                            row = row.child(
                                div()
                                    .id(("database-cell", index * 128 + column))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .h_full()
                                    .w(px(cells[column]))
                                    .px(px(7.))
                                    .border_1()
                                    .border_color(if current {
                                        rgb(theme.accent).into()
                                    } else {
                                        gpui::transparent_black()
                                    })
                                    .when(current, |cell| cell.bg(rgb(theme.accent_soft)))
                                    // A tooltip only where the value does not fit.
                                    .when_some(
                                        value
                                            .as_ref()
                                            .filter(|(line, full)| {
                                                line != full
                                                    || overflows(
                                                        line,
                                                        12.,
                                                        FontWeight::NORMAL,
                                                        cells[column] - 16.,
                                                        window,
                                                    )
                                            })
                                            .map(|(_, full)| full.clone()),
                                        |cell, value| {
                                            cell.tooltip(move |window, cx| {
                                                crate::ui::tooltip(value.clone()).build(window, cx)
                                            })
                                        },
                                    )
                                    .child(div().min_w_0().truncate().map(|text| {
                                        match value {
                                            Some((line, _)) => text.child(
                                                SelectableText::new("text", line.clone())
                                                    .in_paint_order(),
                                            ),
                                            None => text
                                                .italic()
                                                .text_color(rgb(theme.muted))
                                                .child("NULL"),
                                        }
                                    }))
                                    // The right border of the column.
                                    .relative()
                                    .child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .bottom_0()
                                            .right(px(-1.))
                                            .w(px(1.))
                                            .bg(line),
                                    )
                                    .on_click(move |event, window, cx| {
                                        cx.stop_propagation();
                                        focus.focus(window, cx);
                                        let _ = click.update(cx, |this, cx| {
                                            this.activate(id, Some((index, column)), cx);
                                            if event.click_count() == 2 {
                                                this.command(
                                                    Command::EditCell(id, index, column),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        });
                                    })
                                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                                        let _ = menu.update(cx, |this, cx| {
                                            this.activate(id, Some((index, column)), cx);
                                            let items =
                                                this.cell_items(id, index, Some(column), cx);
                                            this.open_menu(event.position, items, window, cx);
                                        });
                                    }),
                            );
                        }
                        row.child(row_control)
                    })
                    .collect()
            })
            .track_scroll(&grid.scroll)
            .flex_1()
            .min_h_0();
            // The list has no builder for this.
            list.style().restrict_scroll_to_axis = Some(true);
            list.into_any_element()
        }
    }
}
