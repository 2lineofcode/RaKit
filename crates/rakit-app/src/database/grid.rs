//! The result grid.

mod header;
mod navigation;
mod rows;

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

fn row_control(index: usize, left: Pixels, theme: Theme) -> Stateful<Div> {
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
        .border_color(rgb(theme.line))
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

    pub(super) fn result_grid(
        &self,
        id: u64,
        view: &View<'_>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let grid = view.grid;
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
        // A wheel step can overshoot the end until layout clamps it, which would
        // leave the pinned column in the middle of the table.
        let pinned_x =
            (-grid.across.offset().x).clamp(px(0.), grid.across.max_offset().x.max(px(0.)));

        let head = self.grid_header(id, view, theme, &widths, pinned_x, cx);
        let body = self.grid_rows(id, view, theme, widths.clone(), cx);
        // Outside the horizontal scroller, so scrolling right cannot hide it.
        let empty = view.rows.is_empty().then(|| {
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
        if let Some(plan) = self.plan_view(id, theme, cx) {
            return Some(plan);
        }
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
