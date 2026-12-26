//! The result grid.

use super::{
    Command, Content, DatabaseView,
    menu::Item,
    result::{View, format_count},
};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use crate::ui::{HandleLine, resize_handle};
use gpui::{prelude::*, *};
use gpui_kit::base::{SelectableText, TextSelection};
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

/// Columns drawn beyond each side of the window while scrolling sideways.
const OVERSCAN: f32 = 200.;

/// Whether one line of `text` in the window's font is wider than `room`.
fn overflows(
    text: &SharedString,
    points: f32,
    weight: FontWeight,
    room: f32,
    window: &Window,
) -> bool {
    let size = ui_text(points).to_pixels(window.rem_size());
    // No glyph is this wide, so a short value needs no shaping.
    if text.chars().count() as f32 * f32::from(size) * 1.5 <= room {
        return false;
    }
    let mut font = window.text_style().font();
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    // Shaped lines are cached from frame to frame.
    let line = window
        .text_system()
        .shape_line(text.clone(), size, &[run], None);
    line.width > px(room)
}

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

fn checkbox(id: impl Into<ElementId>, on: bool, partial: bool, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::CheckBox)
        .aria_toggled(if on {
            Toggled::True
        } else if partial {
            Toggled::Mixed
        } else {
            Toggled::False
        })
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
    pub(super) fn cell_items(
        &self,
        id: u64,
        row: usize,
        column: Option<usize>,
        cx: &App,
    ) -> Vec<Item> {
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
            Item::new(
                "Copy cell",
                Command::CopyCell(id, row, column.unwrap_or_default()),
            )
            .disabled(column.is_none()),
            Item::new("Copy row", Command::CopyRow(id, row)),
            Item::new(
                "Edit cell",
                Command::EditCell(id, row, column.unwrap_or_default()),
            )
            .disabled(column.is_none_or(|column| !self.cell_editable(&view, row, column)))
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

    /// Focus the grid on its first shown cell. False when it has no rows.
    pub(super) fn enter_grid(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.grid_view(id, cx) else {
            return false;
        };
        let Some(&(row, _)) = view.rows.first() else {
            return false;
        };
        if view.data.columns.is_empty() {
            return false;
        }
        let across = &view.grid.across;
        across.set_offset(point(px(0.), across.offset().y));
        view.grid.scroll.scroll_to_item(0, ScrollStrategy::Nearest);
        view.grid.focus.focus(window, cx);
        TextSelection::clear(window, cx);
        self.activate(id, Some((row, 0)), cx);
        true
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
        let copy = keys.key.eq_ignore_ascii_case("c")
            && modifiers.platform
            && !modifiers.shift
            && !modifiers.alt
            && !modifiers.control;
        if copy {
            let selected = TextSelection::selected_text(window, cx);
            if !selected.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
                cx.stop_propagation();
                return;
            }
        }
        let Some(view) = self.grid_view(id, cx) else {
            return;
        };
        if !view.grid.focus.is_focused(window) {
            return;
        }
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
            if keys.key == "down" && !modifiers.modified() {
                self.enter_grid(id, window, cx);
                cx.stop_propagation();
            }
            return;
        };
        if copy {
            self.command(Command::CopyCell(id, row, column), window, cx);
            cx.stop_propagation();
            return;
        }
        if modifiers.platform
            || modifiers.control
            || modifiers.alt
            || (modifiers.shift && keys.key != "tab")
        {
            return;
        }
        let at = shown.iter().position(|&entry| entry == row).unwrap_or(0);
        let last = shown.len() - 1;
        let next = match keys.key.as_str() {
            "space" => {
                if !event.is_held {
                    self.select_row(id, Some(row), cx);
                }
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
            // Copying takes a text selection first, which is stale by now.
            TextSelection::clear(window, cx);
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
    ) -> Div {
        let grid = view.grid;
        let busy = self.grid_busy(id);
        if !cx.has_active_drag() {
            grid.resizing.set(None);
        }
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
        // A wheel step can overshoot the end until layout clamps it, which would
        // leave the pinned column in the middle of the table.
        let pinned_x =
            (-grid.across.offset().x).clamp(px(0.), grid.across.max_offset().x.max(px(0.)));
        let control = move |index: usize, left: Pixels| {
            div()
                .id(("database-row-control", index))
                .absolute()
                .top_0()
                .left(left)
                .block_mouse_except_scroll()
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
        let header_control = control(usize::MAX, pinned_x)
            .debug_selector(|| "database-grid-pinned-header".into())
            .bg(rgb(theme.panel))
            .child(
                checkbox("database-select-all", all, chosen > 0, theme)
                    .aria_label(t("Select visible rows"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.grid_busy(id) {
                            return;
                        }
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
                    })),
            );
        let search_index = self.query_engine(id).is_some_and(|engine| {
            engine.search() || engine == rakit_core::database::postgres::Engine::MongoDB
        });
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
            let buttons = if search_index { 0. } else { 44. };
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
        let rows = view.previews();
        let selected = grid.selected.clone();
        let active = grid.active;
        let this = cx.entity().downgrade();
        let focus = grid.focus.clone();
        let cells = widths.clone();
        let scrolled = grid.across.clone();
        // Outside the horizontal scroller, so scrolling right cannot hide it.
        let empty = rows.is_empty().then(|| {
            div()
                .debug_selector(|| "database-grid-empty".into())
                .absolute()
                .top(px(HEAD))
                .left_0()
                .p(px(12.))
                .text_color(rgb(theme.muted))
                .child(t(if view.needle.is_empty() {
                    "No rows"
                } else {
                    "No matching rows on this page"
                }))
        });
        let body: AnyElement = if rows.is_empty() {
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
                        let row_control = control(index, pinned)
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
                                checkbox(("database-select", index), chosen, false, theme)
                                    .aria_label(tf("Select row {0}", &[&row_number]))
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
        };
        let across = grid.across.clone();
        // The header was placed before layout clamped the offset; draw it again
        // if that moved.
        let settle = {
            let across = grid.across.clone();
            canvas(
                move |_, window, _| {
                    if (-across.offset().x).max(px(0.)) != pinned_x {
                        window.request_animation_frame();
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0()
        };
        let scroller = div()
            .id("database-grid")
            .track_focus(&grid.focus)
            .tab_index(0)
            .on_key_down({
                let columns = columns.clone();
                cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape"
                        && let Some(grid) = this.grid_mut(id)
                        && let Some((index, width)) = grid.resizing.take()
                        && cx.stop_active_drag(window)
                    {
                        grid.set_width(&columns, index, width);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    this.grid_key(id, event, window, cx);
                })
            })
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<ColumnResize>, _, cx| {
                    let drag = event.drag(cx);
                    if drag.tab != id || drag.column >= widths.len() {
                        return;
                    }
                    let column = drag.column;
                    let pointer = f32::from(event.event.position.x - event.bounds.left())
                        - f32::from(across.offset().x);
                    let left: f32 = CONTROL + widths[..column].iter().sum::<f32>();
                    if let Some(grid) = this.grid_mut(id) {
                        if grid.resizing.get().is_none() {
                            grid.resizing
                                .set(Some((column, grid.width(&columns, column))));
                        }
                        grid.set_width(&columns, column, pointer - left);
                        cx.notify();
                    }
                }),
            )
            .flex_1()
            .min_h_0()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&grid.across)
            .on_scroll(cx.listener(|_, _, _, cx| cx.notify()))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .h_full()
                    .min_w_full()
                    .w(width)
                    .child(settle)
                    .child(head)
                    .child(
                        div()
                            .id("database-grid-body")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .on_click({
                                let focus = grid.focus.clone();
                                cx.listener(move |view, _, window, cx| {
                                    focus.focus(window, cx);
                                    view.activate(id, None, cx);
                                })
                            })
                            .child(body),
                    ),
            );
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .text_size(ui_text(12.))
            .child(scroller)
            .children(empty)
            .child(crate::ui::scrollbar(
                "database-grid-down",
                &grid.scroll,
                Axis::Vertical,
                HEAD,
            ))
            .child(crate::ui::scrollbar(
                "database-grid-across",
                &grid.across,
                Axis::Horizontal,
                0.,
            ))
    }

    /// The data tab of a grid: toolbar, rows, and status bar.
    pub(super) fn result_view(
        &self,
        id: u64,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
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
                .child(self.result_toolbar(id, &view, theme, window, cx))
                .child(self.result_grid(id, &view, theme, cx))
                .child(self.result_status(id, &view, theme, cx)),
        )
    }
}
