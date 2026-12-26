//! The result grid.

use super::{Command, Content, DatabaseView, menu::Item, result::View};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::tooltip::Tooltip;
use rakit_core::{
    database::sqlite,
    i18n::{t, tf},
    theme::Theme,
};
use std::rc::Rc;

/// The column holding the row's box and number.
const CONTROL: f32 = 76.;
const ROW: f32 = 27.;
const HEAD: f32 = 44.;

/// The drag payload of a column's resize handle.
struct ColumnResize {
    tab: u64,
    column: usize,
}

fn checkbox(id: impl Into<ElementId>, on: bool, partial: bool, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(13.))
        .rounded(px(3.))
        .border_1()
        .border_color(rgb(if on || partial {
            theme.accent
        } else {
            theme.control_border
        }))
        .bg(rgb(if on || partial {
            theme.accent
        } else {
            theme.control
        }))
        .cursor_pointer()
        .when(on, |checkbox| {
            checkbox.child(icon("check", 11., theme.accent_contrast))
        })
        .when(!on && partial, |checkbox| {
            checkbox.child(icon("minus", 11., theme.accent_contrast))
        })
}

impl DatabaseView {
    pub(super) fn cell_items(&self, id: u64, row: usize, column: usize, cx: &App) -> Vec<Item> {
        let Some(view) = self.grid_view(id, cx) else {
            return Vec::new();
        };
        let editable = self.row_editable(&view, row);
        let number = view
            .rows
            .iter()
            .find(|entry| entry.0 == row)
            .map_or(row + 1, |entry| entry.1);
        vec![
            Item::new("Copy cell", Command::CopyCell(id, row, column)),
            Item::new("Copy row", Command::CopyRow(id, row)),
            Item::new("Edit cell", Command::EditCell(id, row, column))
                .disabled(!self.cell_editable(&view, row, column))
                .separated(),
            Item::new("Edit row", Command::EditRow(id, row)).disabled(!editable),
            Item::new("Duplicate row", Command::DuplicateRow(id, row))
                .disabled(!self.can_duplicate_row(&view, row)),
            Item::new("Delete row", Command::DeleteRows(id, vec![(row, number)]))
                .disabled(!self.can_delete_row(&view, row))
                .separated(),
        ]
    }

    /// Generated columns, keys, and BLOBs cannot be typed over.
    pub(super) fn cell_editable(&self, view: &View<'_>, row: usize, column: usize) -> bool {
        self.row_editable(view, row)
            && view.page.is_some_and(|page| {
                page.fields
                    .get(column)
                    .is_some_and(|field| !field.generated && !field.primary_key)
                    && page.snapshots[row].as_ref().is_some_and(|snapshot| {
                        !matches!(
                            snapshot.value(&page.fields[column].name),
                            Some(sqlite::edit::Value::Blob(_))
                        )
                    })
            })
    }

    fn activate(&mut self, id: u64, cell: Option<(usize, usize)>, cx: &mut Context<Self>) {
        if let Some(grid) = self.grid_mut(id) {
            grid.active = cell;
            cx.notify();
        }
    }

    fn grid_key(
        &mut self,
        id: u64,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = &event.keystroke;
        let modifiers = keys.modifiers;
        let Some(view) = self.grid_view(id, cx) else {
            return;
        };
        let columns = view.data.columns.len();
        let shown: Vec<usize> = view.rows.iter().map(|row| row.0).collect();
        if shown.is_empty() || columns == 0 {
            return;
        }
        let active = view
            .grid
            .active
            .filter(|(row, column)| shown.contains(row) && *column < columns);
        let Some((row, column)) = active else {
            if keys.key == "down" {
                self.activate(id, Some((shown[0], 0)), cx);
                cx.stop_propagation();
            }
            return;
        };
        if keys.key == "c" && modifiers.platform && !modifiers.shift && !modifiers.alt {
            self.command(Command::CopyCell(id, row, column), window, cx);
            cx.stop_propagation();
            return;
        }
        if modifiers.platform || modifiers.control || modifiers.alt {
            return;
        }
        let at = shown.iter().position(|&entry| entry == row).unwrap_or(0);
        let last = shown.len() - 1;
        let next = match keys.key.as_str() {
            "space" => {
                self.select_row(id, Some(row), cx);
                return cx.stop_propagation();
            }
            "escape" => {
                self.activate(id, None, cx);
                return cx.stop_propagation();
            }
            "enter" | "f2" => {
                self.command(Command::EditCell(id, row, column), window, cx);
                return cx.stop_propagation();
            }
            "up" => Some((at.saturating_sub(1), column)),
            "down" => Some(((at + 1).min(last), column)),
            "left" => Some((at, column.saturating_sub(1))),
            "right" => Some((at, (column + 1).min(columns - 1))),
            "home" => Some((at, 0)),
            "end" => Some((at, columns - 1)),
            "tab" if modifiers.shift => match column.checked_sub(1) {
                Some(column) => Some((at, column)),
                None if at > 0 => Some((at - 1, columns - 1)),
                None => return,
            },
            "tab" if column + 1 < columns => Some((at, column + 1)),
            "tab" if at < last => Some((at + 1, 0)),
            _ => return,
        };
        if let Some((at, column)) = next {
            let grid = view.grid;
            let left = px(CONTROL
                + (0..column)
                    .map(|i| grid.width(&view.data.columns, i))
                    .sum::<f32>());
            let right = left + px(grid.width(&view.data.columns, column));
            let viewport = grid.across.bounds().size.width;
            let position = grid.across.offset();
            let scroll = (-position.x)
                .max(right - viewport)
                .min(left - px(CONTROL))
                .min(grid.across.max_offset().x)
                .max(px(0.));
            grid.across.set_offset(point(-scroll, position.y));
            if let Some(grid) = self.grid_mut(id) {
                grid.active = Some((shown[at], column));
                grid.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
            }
            cx.notify();
        }
        cx.stop_propagation();
    }

    pub(super) fn result_grid(
        &self,
        id: u64,
        view: &View<'_>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let grid = view.grid;
        let columns = view.data.columns.clone();
        let widths: Rc<Vec<f32>> = Rc::new(
            (0..columns.len())
                .map(|index| grid.width(&columns, index))
                .collect(),
        );
        let width = px(CONTROL + widths.iter().sum::<f32>());
        let chosen = view.chosen().len();
        let all = !view.rows.is_empty() && chosen == view.rows.len();
        let shown: Vec<usize> = view.rows.iter().map(|row| row.0).collect();
        let line = rgb(theme.line);
        let pinned_x = -grid.across.offset().x;
        let control = move |index: usize| {
            div()
                .id(("database-row-control", index))
                .absolute()
                .top_0()
                .left(pinned_x)
                .occlude()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .h_full()
                .w(px(CONTROL))
                .px(px(8.))
                .border_r_1()
                .border_color(line)
        };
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
        let header_control = control(usize::MAX)
            .debug_selector(|| "database-grid-pinned-header".into())
            .bg(rgb(theme.panel))
            .child(
                checkbox("database-select-all", all, chosen > 0, theme).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(grid) = this.grid_mut(id) {
                            for index in &shown {
                                if all {
                                    grid.selected.remove(index);
                                } else {
                                    grid.selected.insert(*index);
                                }
                            }
                            cx.notify();
                        }
                    },
                )),
            );
        let search_index = self.query_engine(id).is_some_and(|engine| {
            engine.search() || engine == rakit_core::database::postgres::Engine::MongoDB
        });
        for (index, column) in columns.iter().enumerate() {
            // A query result names columns by position, as labels may repeat.
            let key = if view.page.is_some() {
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
            let name = div()
                .flex()
                .items_center()
                .gap(px(3.))
                .min_w_0()
                .when(info.is_some_and(|info| info.primary_key), |name| {
                    name.child(icon("key", 14., theme.heading))
                })
                .when(info.is_some_and(|info| info.not_null), |name| {
                    name.child(div().flex_none().text_color(rgb(theme.error)).child("*"))
                })
                .child(div().min_w_0().truncate().child(column.clone()));
            let title = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(name)
                .children(info.filter(|info| !info.data_type.is_empty()).map(|info| {
                    div()
                        .truncate()
                        .text_size(ui_text(11.))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(rgb(theme.muted))
                        .child(info.data_type.clone())
                }));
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
            .when(filtered, |button| button.bg(rgb(theme.accent_soft)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_filter(id, filter_key.clone(), label.clone(), window, cx)
            }));
            let handle = div()
                .id(("database-resize", index))
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(5.))
                .cursor_col_resize()
                .hover(|handle| handle.bg(rgb(theme.accent)))
                .on_drag(
                    ColumnResize {
                        tab: id,
                        column: index,
                    },
                    |_, _, _, cx| cx.new(|_| Empty),
                )
                .on_click({
                    let columns = columns.clone();
                    cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if event.click_count() == 2
                            && let Some(grid) = this.grid_mut(id)
                        {
                            grid.set_width(&columns, index, super::result::COLUMN);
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
                    .when(!search_index, |head| head.child(sort).child(filter))
                    .child(handle),
            );
        }
        head = head.child(header_control);
        let rows: Rc<Vec<(usize, usize, Vec<Option<String>>)>> = Rc::new(
            view.rows
                .iter()
                .map(|&(index, number)| (index, number, view.data.rows[index].clone()))
                .collect(),
        );
        let selected = grid.selected.clone();
        let active = grid.active;
        let this = cx.entity().downgrade();
        let focus = grid.focus.clone();
        let cells = widths.clone();
        let body: AnyElement = if rows.is_empty() {
            div()
                .flex_1()
                .p(px(12.))
                .text_color(rgb(theme.muted))
                .child(t(if view.needle.is_empty() {
                    "No rows"
                } else {
                    "No matching rows on this page"
                }))
                .into_any_element()
        } else {
            uniform_list("database-rows", rows.len(), move |range, _, _| {
                range
                    .map(|position| {
                        let (index, number, values) = &rows[position];
                        let (index, number) = (*index, *number);
                        let chosen = selected.contains(&index);
                        let marked = chosen || active.is_some_and(|(row, _)| row == index);
                        let select = this.clone();
                        let details = this.clone();
                        let mut row = div()
                            .relative()
                            .flex()
                            .h(px(ROW))
                            .border_b_1()
                            .border_color(line)
                            .when(position % 2 == 1, |row| row.bg(rgb(theme.panel)))
                            .when(marked, |row| row.bg(rgba((theme.accent << 8) | 0x17)))
                            .child(div().flex_none().w(px(CONTROL)));
                        let row_control = control(index)
                            .bg(rgb(if marked {
                                theme.accent_soft
                            } else {
                                theme.panel
                            }))
                            .text_color(rgb(theme.muted))
                            .child(
                                checkbox(("database-select", index), chosen, false, theme)
                                    .on_click(move |_, _, cx| {
                                        let _ = select.update(cx, |this, cx| {
                                            this.select_row(id, Some(index), cx)
                                        });
                                    }),
                            )
                            .child(
                                div()
                                    .id(("database-number", index))
                                    .flex_1()
                                    .px(px(2.))
                                    .rounded(px(4.))
                                    .cursor_pointer()
                                    .hover(|cell| {
                                        cell.bg(rgb(theme.raised)).text_color(rgb(theme.heading))
                                    })
                                    .child(number.to_string())
                                    .on_click(move |_, window, cx| {
                                        let _ = details.update(cx, |this, cx| {
                                            this.open_details(id, index, number, window, cx)
                                        });
                                    }),
                            );
                        for (column, value) in values.iter().enumerate() {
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
                                    .when_some(value.as_ref(), |cell, value| {
                                        let value: SharedString = value.clone().into();
                                        cell.tooltip(move |window, cx| {
                                            Tooltip::new(value.clone()).build(window, cx)
                                        })
                                    })
                                    .child(div().min_w_0().truncate().map(|text| match value {
                                        Some(value) => text.child(value.replace('\n', " ")),
                                        None => {
                                            text.italic().text_color(rgb(theme.muted)).child("NULL")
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
                                            let items = this.cell_items(id, index, column, cx);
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
            .min_h_0()
            .into_any_element()
        };
        let across = grid.across.clone();
        div()
            .id("database-grid")
            .track_focus(&grid.focus)
            .on_key_down(
                cx.listener(move |this, event, window, cx| this.grid_key(id, event, window, cx)),
            )
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<ColumnResize>, _, cx| {
                    let drag = event.drag(cx);
                    if drag.tab != id {
                        return;
                    }
                    let column = drag.column;
                    let pointer = f32::from(event.event.position.x - event.bounds.left())
                        - f32::from(across.offset().x);
                    let left: f32 = CONTROL + widths[..column].iter().sum::<f32>();
                    if let Some(grid) = this.grid_mut(id) {
                        grid.set_width(&columns, column, pointer - left);
                        cx.notify();
                    }
                }),
            )
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .track_scroll(&grid.across)
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .text_size(ui_text(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .h_full()
                    .min_w_full()
                    .w(width)
                    .child(head)
                    .child(body),
            )
    }

    /// The data tab of a grid: toolbar, rows, and status bar.
    pub(super) fn result_view(&self, id: u64, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        // A query without a result has nothing to show.
        let tab = self.tabs.iter().find(|tab| tab.id == id)?;
        match &tab.content {
            Content::Table(table) if table.page.is_none() && !table.query.has_result() => {
                return None;
            }
            Content::Query(query) if !query.has_result() => return None,
            _ => {}
        }
        let view = self.grid_view(id, cx)?;
        Some(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(self.result_toolbar(id, &view, theme, cx))
                .child(self.result_grid(id, &view, theme, cx))
                .child(self.result_status(id, &view, theme, cx)),
        )
    }
}
