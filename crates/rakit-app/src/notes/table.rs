//! Live Preview keeps GFM tables as tables and edits them a cell at a time.
//! Ported from RaKit's `table.ts` and `TableWidget.tsx` (3cab6227).

use super::document::Edit;
use super::editor::{NoteEditor, open_link};
use super::rich;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    input::{Input, InputEvent, InputState, Redo, Undo},
    text::TextView,
};
use rakit_core::{i18n::t, theme::Theme};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Table {
    pub rows: Vec<Vec<String>>,
    pub align: Vec<Align>,
}

/// Cells of one row, split at unescaped pipes.
fn cells(line: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut slashes = 0;
    for character in line.chars() {
        if character == '|' && slashes % 2 == 0 {
            parts.push(String::new());
        } else if let Some(cell) = parts.last_mut() {
            cell.push(character);
        }
        slashes = if character == '\\' { slashes + 1 } else { 0 };
    }
    if parts.first().is_some_and(|cell| cell.trim().is_empty()) {
        parts.remove(0);
    }
    if parts.last().is_some_and(|cell| cell.trim().is_empty()) {
        parts.pop();
    }
    parts.iter().map(|cell| cell.trim().to_owned()).collect()
}

pub fn read(source: &str) -> Table {
    let mut lines = source.lines();
    let header = lines.next().map(cells).unwrap_or_default();
    let align: Vec<Align> = lines
        .next()
        .map(cells)
        .unwrap_or_default()
        .iter()
        .map(|cell| match (cell.starts_with(':'), cell.ends_with(':')) {
            (true, true) => Align::Center,
            (_, true) => Align::Right,
            _ => Align::Left,
        })
        .collect();
    let mut rows = vec![header];
    rows.extend(lines.map(cells));
    let width = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    for row in &mut rows {
        row.resize(width, String::new());
    }
    Table { rows, align }
}

/// A literal pipe must stay in its cell.
fn cell_text(text: &str) -> String {
    let mut out = String::new();
    let mut slashes = 0;
    for character in text.chars() {
        match character {
            '\r' => continue,
            '\n' => out.push(' '),
            '|' if slashes % 2 == 0 => out.push_str("\\|"),
            _ => out.push(character),
        }
        slashes = if character == '\\' { slashes + 1 } else { 0 };
    }
    out
}

pub fn markdown(table: &Table) -> String {
    let width = table.rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
    let line = |row: Option<&Vec<String>>| {
        let cells: Vec<String> = (0..width)
            .map(|column| {
                cell_text(
                    row.and_then(|row| row.get(column))
                        .map_or("", String::as_str),
                )
            })
            .collect();
        format!("| {} |", cells.join(" | "))
    };
    let delimiters: Vec<&str> = (0..width)
        .map(|column| match table.align.get(column) {
            Some(Align::Center) => ":---:",
            Some(Align::Right) => "---:",
            _ => ":---",
        })
        .collect();
    let mut lines = vec![
        line(table.rows.first()),
        format!("| {} |", delimiters.join(" | ")),
    ];
    lines.extend(table.rows.iter().skip(1).map(|row| line(Some(row))));
    lines.join("\n")
}

struct Active {
    /// The table's offset in the note.
    start: usize,
    row: usize,
    column: usize,
    input: Entity<InputState>,
    _events: Subscription,
    _blur: Subscription,
}

#[derive(Default)]
pub struct Cells {
    active: Option<Active>,
    last_cell: Option<(usize, usize, usize)>,
}

impl Cells {
    pub fn close(&mut self) {
        self.active = None;
        self.last_cell = None;
    }

    pub fn sync_focus(&mut self, window: &Window, cx: &App) {
        if self
            .active
            .as_ref()
            .is_some_and(|active| !active.input.read(cx).focus_handle(cx).is_focused(window))
        {
            self.active = None;
        }
    }

    pub fn editing(&self) -> bool {
        self.active.is_some()
    }
}

/// The table starting at `start`, with the range it occupies.
fn at(editor: &NoteEditor, start: usize) -> Option<(Range<usize>, Table)> {
    let range = editor.table_range(start)?;
    let table = read(&editor.text()[range.clone()]);
    Some((range, table))
}

fn replace(
    editor: &mut NoteEditor,
    range: Range<usize>,
    table: &Table,
    cx: &mut Context<NoteEditor>,
) {
    let select = editor.selection();
    let insert = markdown(table);
    let end = range.start + insert.len();
    let select = if select.start >= range.end {
        let shift = |at: usize| at - range.end + end;
        shift(select.start)..shift(select.end)
    } else {
        range.start..range.start
    };
    editor.edit(
        Edit {
            range,
            insert,
            select,
        },
        false,
        cx,
    );
}

pub(super) fn open(
    editor: &mut NoteEditor,
    start: usize,
    row: usize,
    column: usize,
    window: &mut Window,
    cx: &mut Context<NoteEditor>,
) {
    let Some((_, table)) = at(editor, start) else {
        return;
    };
    let value = table
        .rows
        .get(row)
        .and_then(|cells| cells.get(column))
        .map(|cell| cell.replace("\\|", "|"))
        .unwrap_or_default();
    let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
    let events = cx.subscribe_in(
        &input,
        window,
        move |editor, input, event, window, cx| match event {
            InputEvent::Change => {
                let Some((range, mut table)) = at(editor, start) else {
                    return;
                };
                let value = input.read(cx).value().to_string();
                if let Some(cell) = table
                    .rows
                    .get_mut(row)
                    .and_then(|cells| cells.get_mut(column))
                {
                    *cell = value;
                    replace(editor, range, &table, cx);
                }
            }
            InputEvent::PressEnter { shift, .. } => {
                step(editor, if *shift { -1 } else { 1 }, true, window, cx)
            }
            _ => {}
        },
    );
    let focus = input.read(cx).focus_handle(cx);
    let id = input.entity_id();
    let blur = cx.on_blur(&focus, window, move |editor, _, cx| {
        if editor
            .table
            .active
            .as_ref()
            .is_some_and(|active| active.input.entity_id() == id)
        {
            editor.table.active = None;
            cx.notify();
        }
    });
    input.update(cx, |input, cx| input.focus(window, cx));
    editor.table.last_cell = Some((start, row, column));
    editor.table.active = Some(Active {
        start,
        row,
        column,
        input,
        _events: events,
        _blur: blur,
    });
    cx.notify();
}

fn select_cell(editor: &NoteEditor, window: &mut Window, cx: &mut Context<NoteEditor>) {
    if let Some(active) = editor.table.active.as_ref() {
        let input = active.input.clone();
        input.update(cx, |input, cx| input.select_all(window, cx));
    }
}

/// Tab moves across, Enter down; past the end they add a row.
pub fn step(
    editor: &mut NoteEditor,
    direction: isize,
    down: bool,
    window: &mut Window,
    cx: &mut Context<NoteEditor>,
) {
    let Some(active) = &editor.table.active else {
        return;
    };
    let (start, row, column) = (active.start, active.row, active.column);
    let Some((range, mut table)) = at(editor, start) else {
        return;
    };
    let width = table.rows[0].len();
    let step = if down { width as isize } else { 1 };
    let index = (row * width + column) as isize + direction * step;
    if index < 0 {
        leave(editor, window, cx);
    } else if index as usize >= table.rows.len() * width {
        table.rows.push(vec![String::new(); width]);
        let rows = table.rows.len();
        replace(editor, range, &table, cx);
        open(
            editor,
            start,
            rows - 1,
            if down { column } else { 0 },
            window,
            cx,
        );
    } else {
        let index = index as usize;
        open(editor, start, index / width, index % width, window, cx);
    }
    if editor.table.editing() {
        select_cell(editor, window, cx);
    }
}

/// Escape returns to the text after the table.
pub fn leave(editor: &mut NoteEditor, window: &mut Window, cx: &mut Context<NoteEditor>) {
    let Some(active) = editor.table.active.take() else {
        return;
    };
    let end = editor
        .table_range(active.start)
        .map_or(editor.text().len(), |range| range.end);
    editor.place(end, window, cx);
}

#[derive(Clone, Copy)]
enum Tool {
    AddRow,
    DeleteRow,
    AddColumn,
    DeleteColumn,
    Align(Align),
}

fn tool(
    editor: &mut NoteEditor,
    start: usize,
    cell: (usize, usize),
    tool: Tool,
    window: &mut Window,
    cx: &mut Context<NoteEditor>,
) {
    let (mut row, mut column) = cell;
    let Some((range, mut table)) = at(editor, start) else {
        return;
    };
    let width = table.rows[0].len();
    table.align.resize(width, Align::Left);
    match tool {
        Tool::AddRow => {
            row += 1;
            table.rows.insert(row, vec![String::new(); width]);
        }
        // The header and the last column stay.
        Tool::DeleteRow if row > 0 => {
            table.rows.remove(row);
            row = row.min(table.rows.len() - 1);
        }
        Tool::AddColumn => {
            column += 1;
            for cells in &mut table.rows {
                cells.insert(column, String::new());
            }
            table.align.insert(column, Align::Left);
        }
        Tool::DeleteColumn if width > 1 => {
            for cells in &mut table.rows {
                cells.remove(column);
            }
            table.align.remove(column);
            column = column.min(width - 2);
        }
        Tool::Align(align) => table.align[column] = align,
        _ => return,
    }
    replace(editor, range, &table, cx);
    open(editor, start, row, column, window, cx);
    select_cell(editor, window, cx);
}

pub fn render(
    editor: &mut NoteEditor,
    range: Range<usize>,
    size: f32,
    theme: Theme,
    _: &mut Window,
    cx: &mut Context<NoteEditor>,
) -> AnyElement {
    let start = range.start;
    let table = read(&editor.text()[range]);
    let active = editor
        .table
        .active
        .as_ref()
        .filter(|active| active.start == start)
        .map(|active| (active.row, active.column, active.input.clone()));
    let extensions = editor.extensions(theme);
    let width = table.rows[0].len();
    let cell = editor
        .table
        .last_cell
        .filter(|(table, _, _)| *table == start)
        .map_or((0, 0), |(_, row, column)| {
            (row.min(table.rows.len() - 1), column.min(width - 1))
        });
    let group: SharedString = format!("note-table-{start}").into();
    let toolbar = (!editor.read_only).then(|| {
        let tools: [(&'static str, Tool); 7] = [
            (t("Add row"), Tool::AddRow),
            (t("Delete row"), Tool::DeleteRow),
            (t("Add column"), Tool::AddColumn),
            (t("Delete column"), Tool::DeleteColumn),
            (t("Align left"), Tool::Align(Align::Left)),
            (t("Align center"), Tool::Align(Align::Center)),
            (t("Align right"), Tool::Align(Align::Right)),
        ];
        div()
            .absolute()
            .left_0()
            .top_0()
            .max_w_full()
            .flex()
            .flex_wrap()
            .gap(px(2.))
            .p(px(4.))
            .rounded(px(4.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .when(active.is_none(), |bar| {
                bar.invisible()
                    .group_hover(group.clone(), |bar| bar.visible())
            })
            .children(
                tools
                    .into_iter()
                    .enumerate()
                    .map(|(index, (label, action))| {
                        let enabled = match action {
                            Tool::DeleteRow => cell.0 > 0,
                            Tool::DeleteColumn => width > 1,
                            _ => true,
                        };
                        div()
                            .id(("table-tool", index))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .text_size(px(11.))
                            .text_color(rgb(theme.secondary))
                            .when(!enabled, |button| button.opacity(0.45))
                            .when(enabled, |button| {
                                button
                                    .cursor_pointer()
                                    .hover(move |item| item.bg(rgb(theme.raised)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |editor, _, window, cx| {
                                            cx.stop_propagation();
                                            window.prevent_default();
                                            tool(editor, start, cell, action, window, cx);
                                        }),
                                    )
                            })
                            .child(label)
                    }),
            )
    });
    let shares = shares(&table.rows);
    let rows: Vec<_> = table
        .rows
        .iter()
        .enumerate()
        .map(|(row, cells)| {
            div()
                .flex()
                .w_full()
                .when(row > 0, |line| {
                    line.border_t_1().border_color(rgb(theme.line))
                })
                .when(row == 0, |line| {
                    line.bg(rgb(theme.panel)).font_weight(FontWeight::BOLD)
                })
                .children(cells.iter().enumerate().map(|(column, cell)| {
                    let align = table.align.get(column).copied().unwrap_or(Align::Left);
                    let input = active
                        .as_ref()
                        .filter(|(r, c, _)| (*r, *c) == (row, column))
                        .map(|(_, _, input)| input.clone());
                    div()
                        .id(("table-cell", start * 4096 + row * 64 + column))
                        .flex_basis(relative(shares[column]))
                        .flex_grow_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .min_h(px(size * 1.6 + 8.))
                        .px(px(8.))
                        .py(px(4.))
                        .flex()
                        .when(column > 0, |cell| {
                            cell.border_l_1().border_color(rgb(theme.line))
                        })
                        .when(align == Align::Center, |cell| cell.justify_center())
                        .when(align == Align::Right, |cell| cell.justify_end())
                        .cursor_text()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |editor, _, window, cx| {
                                cx.stop_propagation();
                                let current = editor.table.active.as_ref().is_some_and(|a| {
                                    (a.start, a.row, a.column) == (start, row, column)
                                });
                                if !current && !editor.read_only {
                                    window.prevent_default();
                                    open(editor, start, row, column, window, cx);
                                }
                            }),
                        )
                        .map(|element| match input {
                            Some(input) => {
                                element.child(Input::new(&input).appearance(false).w_full())
                            }
                            // A flex child keeps its content's width unless it
                            // may shrink, and the text would not wrap.
                            None => element.child(
                                div().min_w_0().child(
                                    TextView::markdown(
                                        ("table-text", start * 4096 + row * 64 + column),
                                        rich::prepare(cell),
                                    )
                                    .markdown_extensions(extensions.clone())
                                    .on_link_click(|url, _, _, cx| open_link(url, cx)),
                                ),
                            ),
                        })
                }))
        })
        .collect();
    div()
        .relative()
        .group(group)
        .w_full()
        .mt(px(-28.))
        .pt(px(32.))
        .pb(px(4.))
        // The note's history covers cell edits.
        .capture_action(cx.listener(|editor, _: &Undo, _, cx| {
            cx.stop_propagation();
            editor.undo_cell(false, cx);
        }))
        .capture_action(cx.listener(|editor, _: &Redo, _, cx| {
            cx.stop_propagation();
            editor.undo_cell(true, cx);
        }))
        .child(
            div()
                .w_full()
                .border_1()
                .border_color(rgb(theme.line))
                .rounded(px(6.))
                .overflow_hidden()
                .children(rows),
        )
        .children(toolbar)
        .into_any_element()
}

/// Each column's part of the table's width, from its longest cell, so a status
/// column stays narrow and a description gets room.
fn shares(rows: &[Vec<String>]) -> Vec<f32> {
    let columns = rows.first().map_or(0, Vec::len);
    let weights: Vec<f32> = (0..columns)
        .map(|column| {
            let longest = rows
                .iter()
                .filter_map(|row| row.get(column))
                .map(|cell| cell.chars().count())
                .max()
                .unwrap_or(0);
            longest.clamp(8, 48) as f32
        })
        .collect();
    let total: f32 = weights.iter().sum();
    weights.into_iter().map(|weight| weight / total).collect()
}

#[cfg(test)]
mod tests {
    use super::{Align, cell_text, markdown, read, shares};

    #[test]
    fn long_columns_get_more_room_than_short_ones() {
        let table = read("| name | s |\n| - | - |\n| a rather long description here | ok |");
        let shares = shares(&table.rows);
        assert!(shares[0] > shares[1] * 2.);
        assert!((shares.iter().sum::<f32>() - 1.).abs() < 0.001);
    }

    #[test]
    fn empty_cells_and_literal_pipes_survive_a_round_trip() {
        let table = read("| a | b\\|c |\n| :--- | ---: |\n|  | `x\\|y` |");
        assert_eq!(table.rows[0], ["a", "b\\|c"]);
        assert_eq!(table.rows[1], ["", "`x\\|y`"]);
        assert_eq!(table.align, [Align::Left, Align::Right]);
        assert_eq!(read(&markdown(&table)), table);
        assert_eq!(cell_text("a|b"), "a\\|b");
    }
}
