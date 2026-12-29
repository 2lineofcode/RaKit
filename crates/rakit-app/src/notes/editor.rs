//! The Markdown editor of a note: Live Preview and Source over one buffer.

use super::document::{self, BlockKind, Cut, Document, Edit, Replace, Style};
use super::rich;
use super::table;
use gpui::{prelude::*, *};
use gpui_kit::component::{input::InputState, text::TextView};
use rakit_core::{i18n::t, theme::Theme};
use std::{cell::RefCell, ops::Range, rc::Rc, time::Duration};

pub const CONTEXT: &str = "NoteEditor";
const LIMIT: usize = 65536;
const UNDO_LIMIT: usize = 200;

actions!(note_editor, [Indent, Outdent, Leave]);

pub fn bind(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", Indent, Some(CONTEXT)),
        KeyBinding::new("shift-tab", Outdent, Some(CONTEXT)),
        KeyBinding::new("escape", Leave, Some(CONTEXT)),
    ]);
}

pub enum Event {
    Changed(String),
    Follow(String),
    Command(String),
    TooLarge,
    /// The context menu was requested at this window position.
    Menu(Point<Pixels>),
}

/// Undo, cursor and scroll of one note, kept while another one is open.
#[derive(Default)]
pub struct Session {
    pub text: String,
    selection: Range<usize>,
    undo: Vec<(String, Range<usize>)>,
    redo: Vec<(String, Range<usize>)>,
    scroll: Point<Pixels>,
}

/// Where one source line landed on screen.
struct Row {
    range: Range<usize>,
    bounds: Bounds<Pixels>,
    line: Rc<WrappedLine>,
    line_height: Pixels,
    segments: Rc<Vec<Segment>>,
}

/// A stretch of source and the stretch of displayed text standing for it.
struct Segment {
    source: Range<usize>,
    display: Range<usize>,
    with: Option<Replace>,
}

fn to_display(segments: &[Segment], at: usize) -> usize {
    for segment in segments {
        if at >= segment.source.start && at <= segment.source.end {
            return if segment.with.is_none() {
                segment.display.start + (at - segment.source.start)
            } else if at == segment.source.start {
                segment.display.start
            } else {
                segment.display.end
            };
        }
    }
    segments.last().map_or(0, |segment| segment.display.end)
}

fn to_source(segments: &[Segment], at: usize) -> usize {
    // The later segment wins a shared edge, so the cursor lands after hidden marks.
    for segment in segments.iter().rev() {
        if at >= segment.display.start && at <= segment.display.end {
            return if segment.with.is_none() {
                segment.source.start + (at - segment.display.start)
            } else if at == segment.display.end {
                segment.source.end
            } else {
                segment.source.start
            };
        }
    }
    0
}

pub struct NoteEditor {
    text: String,
    selection: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    undo: Vec<(String, Range<usize>)>,
    redo: Vec<(String, Range<usize>)>,
    /// Where the next typed character joins the previous undo step.
    typing: Option<usize>,
    pub(super) document: Document,
    pub(super) titles: Vec<String>,
    live: bool,
    pub read_only: bool,
    focus: FocusHandle,
    scroll: ScrollHandle,
    rows: Rc<RefCell<Vec<Row>>>,
    goal: Option<Pixels>,
    selecting: bool,
    reveal: bool,
    pub(super) table: table::Cells,
    /// The note's title, scrolling with its text.
    header: Option<(Entity<InputState>, bool)>,
    blink: bool,
    blinking: Option<Task<()>>,
    /// The heading outline is open: hovered, or kept by the pin.
    outline_hovered: bool,
    outline_pinned: bool,
    outline_reveal: crate::motion::Reveal,
}

impl EventEmitter<Event> for NoteEditor {}

impl Session {
    pub fn new(text: String) -> Self {
        Self {
            text,
            ..Self::default()
        }
    }
}

impl NoteEditor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            selection: 0..0,
            reversed: false,
            marked: None,
            undo: Vec::new(),
            redo: Vec::new(),
            typing: None,
            document: Document::default(),
            titles: Vec::new(),
            live: true,
            read_only: false,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            rows: Rc::default(),
            goal: None,
            selecting: false,
            reveal: false,
            table: table::Cells::default(),
            header: None,
            blink: false,
            blinking: None,
            outline_hovered: false,
            outline_pinned: false,
            outline_reveal: Default::default(),
        }
    }

    pub(super) fn set_header(&mut self, title: Entity<InputState>, disabled: bool) {
        self.header = Some((title, disabled));
    }

    fn wiki_prefix(&self) -> Option<&str> {
        if self.read_only || self.marked.is_some() || !self.selection.is_empty() {
            return None;
        }
        let cursor = self.cursor();
        let line = document::line_start(&self.text, cursor)..cursor;
        let (_, prefix) = self.text[line.clone()].rsplit_once("[[")?;
        (!prefix.contains(['[', ']']) && !self.document.line(&line).code).then_some(prefix)
    }

    fn suggestions(&self) -> Vec<String> {
        let Some(prefix) = self.wiki_prefix() else {
            return vec![];
        };
        let needle = prefix.to_lowercase();
        self.titles
            .iter()
            .filter(|title| title.to_lowercase().contains(&needle))
            .take(6)
            .cloned()
            .collect()
    }

    fn complete_link(&mut self, title: &str, cx: &mut Context<Self>) {
        let Some(prefix) = self.wiki_prefix() else {
            return;
        };
        let at = self.cursor();
        let end = at
            + self.text[at..]
                .chars()
                .take(2)
                .take_while(|&c| c == ']')
                .count();
        self.insert(at - prefix.len()..end, &format!("{title}]]"), cx);
    }

    /// Blink the caret for as long as the editor keeps the keyboard.
    fn blink(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blinking.is_some() || !self.focus.is_focused(window) {
            return;
        }
        self.blinking = Some(cx.spawn_in(window, async move |editor, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(530))
                    .await;
                let focused = editor.update_in(cx, |editor, window, cx| {
                    let focused = editor.focus.is_focused(window);
                    editor.blink = focused && !editor.blink;
                    if !focused {
                        editor.blinking = None;
                    }
                    cx.notify();
                    focused
                });
                if !matches!(focused, Ok(true)) {
                    break;
                }
            }
        }));
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn set_live(&mut self, live: bool, cx: &mut Context<Self>) {
        self.live = live;
        self.table.close();
        cx.notify();
    }

    /// Save the current note's state and show another one.
    pub fn open(&mut self, session: Session, cx: &mut Context<Self>) {
        self.text = session.text;
        self.selection = session.selection;
        self.undo = session.undo;
        self.redo = session.redo;
        self.scroll.set_offset(session.scroll);
        self.reversed = false;
        self.marked = None;
        self.typing = None;
        self.table.close();
        self.document = Document::parse(&self.text);
        cx.notify();
    }

    pub fn session(&self) -> Session {
        Session {
            text: self.text.clone(),
            selection: self.selection.clone(),
            undo: self.undo.clone(),
            redo: self.redo.clone(),
            scroll: self.scroll.offset(),
        }
    }

    /// The file changed outside the app; that change is not undoable.
    pub fn refresh(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.text == text {
            return;
        }
        self.text = text.to_owned();
        self.selection = self.floor(self.selection.start)..self.floor(self.selection.end);
        self.undo.clear();
        self.redo.clear();
        self.typing = None;
        self.marked = None;
        self.table.close();
        self.document = Document::parse(&self.text);
        cx.notify();
    }

    fn floor(&self, at: usize) -> usize {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.selection.start
        } else {
            self.selection.end
        }
    }

    fn move_to(&mut self, at: usize, cx: &mut Context<Self>) {
        self.selection = at..at;
        self.reversed = false;
        self.typing = None;
        self.reveal = true;
        self.blink = false;
        cx.notify();
    }

    fn select_to(&mut self, at: usize, cx: &mut Context<Self>) {
        let anchor = if self.reversed {
            self.selection.end
        } else {
            self.selection.start
        };
        self.reversed = at < anchor;
        self.selection = at.min(anchor)..at.max(anchor);
        self.typing = None;
        self.reveal = true;
        cx.notify();
    }

    /// Live Preview tables are edited through their cells, so the text cursor
    /// jumps over them.
    fn past_table(&self, at: usize) -> usize {
        if !self.live {
            return at;
        }
        let table = self.document.blocks.iter().find(|block| {
            block.kind == BlockKind::Table && block.range.start <= at && at <= block.range.end
        });
        match table {
            Some(table) if at >= self.cursor() && table.range.end < self.text.len() => {
                table.range.end + 1
            }
            Some(table) if at < self.cursor() && table.range.start > 0 => table.range.start - 1,
            Some(_) => self.cursor(),
            None => at,
        }
    }

    pub(super) fn restore_cursor(&mut self, cursor: usize, cx: &mut Context<Self>) {
        self.go(self.floor(cursor.min(self.text.len())), false, cx);
    }

    fn go(&mut self, at: usize, extend: bool, cx: &mut Context<Self>) {
        let at = self.past_table(at);
        if extend {
            self.select_to(at, cx);
        } else {
            self.move_to(at, cx);
        }
    }

    pub(super) fn table_range(&self, start: usize) -> Option<Range<usize>> {
        self.document
            .blocks
            .iter()
            .find(|block| block.kind == BlockKind::Table && block.range.start == start)
            .map(|block| block.range.clone())
    }

    pub(super) fn extensions(&self) -> gpui_kit::component::text::MarkdownExtensions {
        crate::preview::markdown_extensions().raw_html(true)
    }

    /// Put the cursor at `at` and take the keyboard back.
    pub(super) fn place(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let at = self.floor(at);
        self.move_to(at, cx);
    }

    pub(super) fn undo_cell(&mut self, redo: bool, cx: &mut Context<Self>) {
        self.history(redo, cx);
    }

    /// The single path that changes the text.
    pub fn edit(&mut self, edit: Edit, typed: bool, cx: &mut Context<Self>) -> bool {
        if self.apply_edit(edit, typed, true, cx) {
            self.marked = None;
            true
        } else {
            false
        }
    }

    fn apply_edit(
        &mut self,
        edit: Edit,
        typed: bool,
        record_undo: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.read_only {
            return false;
        }
        let size = self.text.len() - edit.range.len() + edit.insert.len();
        if size > LIMIT || edit.insert.contains('\0') {
            cx.emit(Event::TooLarge);
            return false;
        }
        let joins = typed && self.typing == Some(edit.range.start) && edit.range.is_empty();
        if record_undo && !joins {
            self.undo.push((self.text.clone(), self.selection.clone()));
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = (typed && !edit.insert.ends_with([' ', '\n']))
            .then_some(edit.range.start + edit.insert.len());
        self.text.replace_range(edit.range, &edit.insert);
        self.selection = edit.select;
        self.reversed = false;
        self.changed(cx);
        true
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.document = Document::parse(&self.text);
        self.goal = None;
        self.reveal = true;
        self.blink = false;
        cx.emit(Event::Changed(self.text.clone()));
        cx.notify();
    }

    fn insert(&mut self, range: Range<usize>, insert: &str, cx: &mut Context<Self>) {
        let cursor = range.start + insert.len();
        self.edit(
            Edit {
                range,
                insert: insert.to_owned(),
                select: cursor..cursor,
            },
            true,
            cx,
        );
    }

    fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some((text, selection)) = from.pop() else {
            return;
        };
        to.push((
            std::mem::replace(&mut self.text, text),
            std::mem::replace(&mut self.selection, selection),
        ));
        self.reversed = false;
        self.typing = None;
        self.marked = None;
        self.table.close();
        self.changed(cx);
    }

    pub fn command(&mut self, action: document::Action, cx: &mut Context<Self>) {
        let edit = document::apply(&self.text, self.selection.clone(), action);
        self.edit(edit, false, cx);
    }

    pub fn cut(&mut self, cx: &mut Context<Self>) {
        self.copy(cx);
        if !self.selection.is_empty() {
            self.insert(self.selection.clone(), "", cx);
        }
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if !self.selection.is_empty() {
            let text = self.text[self.selection.clone()].to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.insert(self.selection.clone(), &text.replace("\r\n", "\n"), cx);
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selection = 0..self.text.len();
        self.reversed = false;
        cx.notify();
    }

    fn previous(&self, at: usize) -> usize {
        self.text[..at]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next(&self, at: usize) -> usize {
        self.text[at..]
            .chars()
            .next()
            .map_or(at, |character| at + character.len_utf8())
    }

    fn word(&self, at: usize, forward: bool) -> usize {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        if forward {
            let rest = &self.text[at..];
            let start = rest.find(word).unwrap_or(rest.len());
            at + start
                + rest[start..]
                    .find(|c| !word(c))
                    .unwrap_or(rest.len() - start)
        } else {
            let head = self.text[..at].trim_end_matches(|c| !word(c));
            head.trim_end_matches(word).len()
        }
    }

    /// Up and Down follow the screen, so wrapped lines and widgets work.
    fn vertical(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let cursor = self.cursor();
        let target = {
            let rows = self.rows.borrow();
            let Some(index) = rows
                .iter()
                .position(|row| row.range.start <= cursor && cursor <= row.range.end)
            else {
                return;
            };
            let row = &rows[index];
            let display = to_display(&row.segments, cursor);
            let position = row
                .line
                .position_for_index(display, row.line_height)
                .unwrap_or_default();
            let x = self.goal.unwrap_or(position.x);
            self.goal = Some(x);
            let y = position.y
                + if down {
                    row.line_height
                } else {
                    -row.line_height
                };
            let inside = y >= px(0.) && y < row.line.size(row.line_height).height;
            if inside {
                index_at(row, point(x, y))
            } else if down {
                // A gap before the next row means a widget sits there.
                let next = self.text.len().min(row.range.end + 1);
                match rows.get(index + 1) {
                    Some(below) if below.range.start == next => index_at(below, point(x, px(0.))),
                    _ => next,
                }
            } else {
                let previous = row.range.start.saturating_sub(1);
                match index.checked_sub(1).map(|index| &rows[index]) {
                    Some(above) if above.range.end == previous => {
                        let y = above.line.size(above.line_height).height - above.line_height;
                        index_at(above, point(x, y))
                    }
                    _ => previous,
                }
            }
        };
        let goal = self.goal;
        self.go(self.floor(target), extend, cx);
        self.goal = goal;
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() || !self.focus.is_focused(window) {
            return;
        }
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        let shift = modifiers.shift;
        let cursor = self.cursor();
        let selection = self.selection.clone();
        let command = modifiers.platform;
        let option = modifiers.alt;
        if modifiers.control && !command && !option {
            if self.control_key(&key.key, shift, cx) {
                cx.stop_propagation();
            }
            return;
        }
        match key.key.as_str() {
            "up" | "down" if option && !command => {
                let down = key.key == "down";
                if let Some(edit) = document::move_lines(&self.text, selection, down, shift) {
                    self.edit(edit, false, cx);
                }
            }
            "[" | "]" if command && !shift => self.indent(key.key == "[", cx),
            "k" if command && shift => {
                let edit = document::delete_lines(&self.text, selection);
                self.edit(edit, false, cx);
            }
            "enter" if command => {
                let edit = document::blank_line(&self.text, cursor);
                self.edit(edit, false, cx);
            }
            "pageup" | "pagedown" => self.page(key.key == "pagedown", shift, cx),
            "left" | "right" => {
                let forward = key.key == "right";
                let at = if command {
                    self.screen_line_edge(cursor, forward)
                } else if option {
                    self.word(cursor, forward)
                } else if !shift && !selection.is_empty() {
                    if forward {
                        selection.end
                    } else {
                        selection.start
                    }
                } else if forward {
                    self.next(cursor)
                } else {
                    self.previous(cursor)
                };
                self.goal = None;
                self.go(at, shift, cx);
            }
            "up" | "down" if command => {
                let at = if key.key == "up" { 0 } else { self.text.len() };
                self.go(at, shift, cx);
            }
            "up" | "down" => self.vertical(key.key == "down", shift, cx),
            "home" => self.go(document::line_start(&self.text, cursor), shift, cx),
            "end" => self.go(document::line_end(&self.text, cursor), shift, cx),
            "backspace" | "delete" => {
                if key.key == "backspace"
                    && !command
                    && !option
                    && let Some(edit) = document::delete_markup(&self.text, selection.clone())
                {
                    self.edit(edit, false, cx);
                    cx.stop_propagation();
                    return;
                }
                let range = if !selection.is_empty() {
                    selection
                } else if key.key == "delete" && option {
                    cursor..self.word(cursor, true)
                } else if key.key == "delete" {
                    cursor..self.next(cursor)
                } else if command {
                    document::line_start(&self.text, cursor)..cursor
                } else if option {
                    self.word(cursor, false)..cursor
                } else {
                    self.previous(cursor)..cursor
                };
                if !range.is_empty() {
                    self.insert(range, "", cx);
                }
            }
            "enter" if !command => {
                let edit = if shift {
                    let cursor = selection.start + 1;
                    Edit {
                        range: selection,
                        insert: "\n".into(),
                        select: cursor..cursor,
                    }
                } else {
                    document::newline(&self.text, selection)
                };
                if self.edit(edit, false, cx)
                    && !shift
                    && let Some(numbers) = document::renumber(&self.text, self.cursor())
                {
                    // One undo step covers the new item and the numbers after it.
                    let at = self.cursor();
                    self.edit(
                        Edit {
                            select: at..at,
                            ..numbers
                        },
                        false,
                        cx,
                    );
                    self.undo.pop();
                }
            }
            "a" if command && !shift => self.select_all(cx),
            "c" if command => self.copy(cx),
            "x" if command => self.cut(cx),
            "v" if command => self.paste_clipboard(cx),
            "z" if command => self.history(shift, cx),
            "i" if command && !shift => self.command(document::Action::Italic, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The Emacs keys macOS text fields also answer to.
    fn control_key(&mut self, key: &str, extend: bool, cx: &mut Context<Self>) -> bool {
        let cursor = self.cursor();
        let end = document::line_end(&self.text, cursor);
        self.goal = None;
        match key {
            "a" => self.go(document::line_start(&self.text, cursor), extend, cx),
            "e" => self.go(end, extend, cx),
            "b" => self.go(self.previous(cursor), extend, cx),
            "f" => self.go(self.next(cursor), extend, cx),
            "p" => self.vertical(false, extend, cx),
            "n" => self.vertical(true, extend, cx),
            "d" | "h" | "k" => {
                let range = match key {
                    _ if !self.selection.is_empty() => self.selection.clone(),
                    "d" => cursor..self.next(cursor),
                    "h" => self.previous(cursor)..cursor,
                    _ if cursor == end => cursor..self.next(cursor),
                    _ => cursor..end,
                };
                if !range.is_empty() {
                    self.insert(range, "", cx);
                }
            }
            _ => return false,
        }
        true
    }

    /// Command+Left/Right stop at the edge of the wrapped line on screen.
    fn screen_line_edge(&self, cursor: usize, forward: bool) -> usize {
        let rows = self.rows.borrow();
        let Some(row) = rows
            .iter()
            .find(|row| row.range.start <= cursor && cursor <= row.range.end)
        else {
            return cursor;
        };
        let y = row
            .line
            .position_for_index(to_display(&row.segments, cursor), row.line_height)
            .map_or(px(0.), |position| position.y);
        let edge = if forward { px(100_000.) } else { px(0.) };
        index_at(row, point(edge, y))
    }

    fn page(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let cursor = self.cursor();
        let target = {
            let rows = self.rows.borrow();
            rows.iter()
                .find(|row| row.range.start <= cursor && cursor <= row.range.end)
                .and_then(|row| {
                    row.line
                        .position_for_index(to_display(&row.segments, cursor), row.line_height)
                })
                .zip(
                    rows.iter()
                        .find(|row| row.range.start <= cursor && cursor <= row.range.end),
                )
                .map(|(position, row)| row.bounds.origin + position)
        };
        let Some(mut target) = target else {
            return;
        };
        let height = self.scroll.bounds().size.height;
        target.y += if down { height } else { -height };
        if let Some(at) = self.hit(target) {
            self.go(at, extend, cx);
        }
    }

    fn indent(&mut self, outdent: bool, cx: &mut Context<Self>) {
        let edit = document::indent(&self.text, self.selection.clone(), outdent);
        self.edit(edit, false, cx);
    }

    /// The source offset under a window position.
    fn hit(&self, position: Point<Pixels>) -> Option<usize> {
        let rows = self.rows.borrow();
        let row = rows
            .iter()
            .find(|row| position.y < row.bounds.bottom())
            .or_else(|| rows.last())?;
        Some(index_at(row, position - row.bounds.origin))
    }

    /// A click on a task's box toggles it without opening the line.
    fn toggle_task(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let range = {
            let rows = self.rows.borrow();
            let found = rows.iter().find_map(|row| {
                if !row.bounds.contains(&position) {
                    return None;
                }
                let local = position - row.bounds.origin;
                row.segments
                    .iter()
                    .find(|segment| {
                        matches!(segment.with, Some(Replace::Task(_)))
                            && row
                                .line
                                .position_for_index(segment.display.end, row.line_height)
                                .is_some_and(|end| {
                                    local.x <= end.x && local.y <= end.y + row.line_height
                                })
                    })
                    .map(|segment| segment.source.clone())
            });
            match found {
                Some(range) => range,
                None => return false,
            }
        };
        let Some(open) = self.text[range.clone()].find('[') else {
            return false;
        };
        let at = range.start + open + 1;
        let done = !self.text[at..].starts_with(' ');
        let select = self.selection.clone();
        self.edit(
            Edit {
                range: at..at + 1,
                insert: if done { " " } else { "x" }.into(),
                select,
            },
            false,
            cx,
        );
        true
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.table.close();
        self.goal = None;
        let right = event.button == MouseButton::Right;
        if !right && self.live && self.toggle_task(event.position, cx) {
            return;
        }
        let Some(at) = self.hit(event.position) else {
            return;
        };
        if right {
            // A click inside the selection keeps it.
            if self.selection.is_empty() || at < self.selection.start || at > self.selection.end {
                self.move_to(at, cx);
            }
            cx.emit(Event::Menu(event.position));
            return;
        }
        if self.live
            && !event.modifiers.shift
            && event.click_count == 1
            && let Some(link) = self.document.wiki.iter().find(|link| link.contains(&at))
        {
            cx.emit(Event::Follow(
                self.text[link.start + 2..link.end - 2].trim().to_owned(),
            ));
            return;
        }
        match event.click_count {
            1 => {
                if event.modifiers.shift {
                    self.select_to(at, cx);
                } else {
                    self.move_to(at, cx);
                }
                self.selecting = true;
            }
            2 => {
                let word = |c: char| c.is_alphanumeric() || c == '_';
                let start = self.text[..at].trim_end_matches(word).len();
                let end = self.text.len() - self.text[at..].trim_start_matches(word).len();
                self.selection = start..end;
                self.reversed = false;
                cx.notify();
            }
            _ => {
                self.selection =
                    document::line_start(&self.text, at)..document::line_end(&self.text, at);
                self.reversed = false;
                cx.notify();
            }
        }
    }

    fn line(
        &self,
        range: Range<usize>,
        size: f32,
        theme: Theme,
        number: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let preview = self.live;
        let info = self.document.line(&range);
        let selection = preview.then_some(&self.selection);
        let (runs, cuts) = self.document.runs(&range, selection);
        let font = if info.code || !preview {
            font("Menlo")
        } else {
            font(".SystemUIFont")
        };
        // RaKit's sizes at the default 14px text: size, line, weight and padding.
        let (scale, leading, weight, top, bottom) = match (preview, info.code, info.heading) {
            (true, true, _) => (12. / 14., 1.85, FontWeight::NORMAL, 0., 0.),
            (true, false, 1) => (2., 1.45, FontWeight::BOLD, 12., 6.),
            (true, false, 2) => (23. / 14., 1.5, FontWeight(650.), 10., 4.),
            (true, false, 3) => (19. / 14., 1.5, FontWeight::SEMIBOLD, 8., 3.),
            (true, false, 4..) => (15. / 14., 1.85, FontWeight(650.), 0., 0.),
            // Room between neighbouring lines of text; a blank line needs none.
            (true, false, 0) if !range.is_empty() => (1., 1.85, FontWeight::NORMAL, 4., 4.),
            _ => (1., 1.85, FontWeight::NORMAL, 0., 0.),
        };
        let size = px(size * scale);
        let line_height = (size * leading).round();
        let mut text = String::new();
        let mut segments = Vec::new();
        let mut styled: Vec<TextRun> = Vec::new();
        let run = |len: usize, style: Style, marker: bool| {
            let color = if style.syntax || style.muted || marker {
                theme.muted
            } else if style.link {
                theme.accent
            } else if info.quote {
                theme.secondary
            } else if info.heading > 0 && preview {
                theme.heading
            } else {
                theme.text
            };
            let mut font = font.clone();
            if style.code && !style.syntax {
                font.family = "Menlo".into();
            }
            if info.heading > 0 && preview {
                font.weight = weight;
            }
            if style.bold {
                font.weight = FontWeight::BOLD;
            }
            if style.italic {
                font.style = FontStyle::Italic;
            }
            TextRun {
                len,
                font,
                color: rgb(color).into(),
                background_color: (style.code && !style.syntax).then(|| rgb(theme.control).into()),
                underline: style.link.then_some(UnderlineStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
                strikethrough: style.strike.then_some(StrikethroughStyle {
                    thickness: px(1.),
                    ..Default::default()
                }),
            }
        };
        let mut at = range.start;
        let push_source = |from: usize,
                           to: usize,
                           text: &mut String,
                           segments: &mut Vec<Segment>,
                           styled: &mut Vec<TextRun>| {
            if from >= to {
                return;
            }
            let start = text.len();
            text.push_str(&self.text[from..to]);
            segments.push(Segment {
                source: from..to,
                display: start..text.len(),
                with: None,
            });
            for (span, style) in &runs {
                let low = span.start.max(from);
                let high = span.end.min(to);
                if low < high {
                    styled.push(run(high - low, *style, false));
                }
            }
        };
        for Cut { range: cut, with } in cuts {
            push_source(at, cut.start, &mut text, &mut segments, &mut styled);
            let shown = match with {
                Replace::Hidden => "",
                Replace::Bullet => "•",
                // Room for the box that `paint` draws, and air before the label.
                Replace::Task(_) => "\u{2003}\u{2005}",
            };
            let start = text.len();
            text.push_str(shown);
            if !shown.is_empty() {
                styled.push(run(shown.len(), Style::default(), true));
            }
            segments.push(Segment {
                source: cut.clone(),
                display: start..text.len(),
                with: Some(with),
            });
            at = cut.end;
        }
        push_source(at, range.end, &mut text, &mut segments, &mut styled);
        if segments.is_empty() {
            segments.push(Segment {
                source: range.clone(),
                display: 0..0,
                with: None,
            });
        }
        let cursor = self.cursor();
        let placeholder = self.text.is_empty();
        if placeholder {
            text = t("Start writing in Markdown…").to_owned();
            styled = vec![run(text.len(), Style::default(), true)];
        }
        let element = LineElement {
            editor: cx.entity(),
            range: range.clone(),
            text: text.into(),
            runs: styled,
            size,
            line_height,
            segments: Rc::new(segments),
            selection: self.selection.clone(),
            caret: (self.selection.is_empty() && range.start <= cursor && cursor <= range.end)
                .then_some(cursor),
            theme,
            blink: self.blink,
        };
        div()
            .relative()
            .w_full()
            .when(info.quote && preview, |line| {
                line.border_l_2()
                    .border_color(rgb(theme.accent))
                    .pl(px(14.))
            })
            .when(info.code && preview, |line| {
                line.bg(rgb(theme.panel)).px(px(12.))
            })
            .pt(px(top))
            .pb(px(bottom))
            // A rule under the two largest headings.
            .when(preview && matches!(info.heading, 1 | 2), |line| {
                line.pb(px(bottom + 4.))
                    .mb(px(6.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
            })
            .when(!range.is_empty(), |line| {
                line.child(line_number(number, px(top), line_height, theme))
            })
            .when(
                info.rule && preview && !text_selected(&self.selection, &range),
                |line| {
                    line.min_h(px(22.)).child(
                        div()
                            .absolute()
                            .top(relative(0.5))
                            .left_0()
                            .w_full()
                            .h(px(1.))
                            .bg(rgb(theme.line)),
                    )
                },
            )
            .child(element)
            .into_any_element()
    }

    fn widget(
        &mut self,
        block: document::Block,
        index: usize,
        size: f32,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if block.kind == BlockKind::Table {
            return table::render(self, block.range, size, theme, window, cx);
        }
        let source = rich::prepare(&self.text[block.range.clone()]);
        let start = block.range.start;
        div()
            .id(("note-block", index))
            .w_full()
            .py(px(4.))
            .cursor_text()
            .child(
                TextView::markdown(("note-widget", index), source)
                    .markdown_extensions(self.extensions())
                    .on_link_click(|url, _, _, cx| open_link(url, cx)),
            )
            .children(
                self.document
                    .shells
                    .binary_search_by_key(&start, |(at, _)| *at)
                    .ok()
                    .map(|index| {
                        let command = self.document.shells[index].1.clone();
                        crate::ui::button(("note-runbook", index), t("Send to terminal"), theme)
                            .tab_index(0)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(Event::Command(command.clone()))
                            }))
                    }),
            )
            // A double click opens the source, so links stay clickable.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |editor, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        window.focus(&editor.focus, cx);
                        editor.move_to(start, cx);
                    }
                }),
            )
            .into_any_element()
    }

    pub fn render_body(
        &mut self,
        size: f32,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let blocks: Vec<document::Block> = if self.live {
            self.document.widgets(&self.selection).cloned().collect()
        } else {
            Vec::new()
        };
        self.rows.borrow_mut().clear();
        let mut body = div().flex().flex_col().w_full();
        let mut blocks = blocks.into_iter().peekable();
        let mut at = 0;
        let mut index = 0;
        let mut number = 1;
        let mut counted = 0;
        loop {
            let start = at.min(self.text.len());
            number += self.text.as_bytes()[counted..start]
                .iter()
                .filter(|byte| **byte == b'\n')
                .count();
            counted = start;
            if let Some(block) = blocks.peek()
                && block.range.start <= at
            {
                let block = blocks.next().unwrap_or_else(|| unreachable!());
                let end = block.range.end;
                body = body.child(self.widget(block, index, size, theme, window, cx));
                index += 1;
                if end >= self.text.len() {
                    break;
                }
                at = end + 1;
                continue;
            }
            let end = document::line_end(&self.text, at);
            body = body.child(self.line(at..end, size, theme, number, cx));
            if end >= self.text.len() {
                break;
            }
            at = end + 1;
        }
        body
    }
}

/// The source line number in the left margin of the text column.
fn line_number(number: usize, top: Pixels, height: Pixels, theme: Theme) -> Div {
    div()
        .absolute()
        .top(top)
        .left(px(-44.))
        .w(px(32.))
        .h(height)
        .flex()
        .items_center()
        .justify_end()
        .font_family("Menlo")
        .text_size(crate::prefs::ui_text(11.))
        .text_color(rgba((theme.muted << 8) | 0x99))
        .child(number.to_string())
}

impl NoteEditor {
    /// Scroll a heading to the top of the page, leaving the cursor alone.
    fn scroll_to_heading(&mut self, at: usize, cx: &mut Context<Self>) {
        let top = self
            .rows
            .borrow()
            .iter()
            .find(|row| row.range.start == at)
            .map(|row| row.bounds.top());
        if let Some(top) = top {
            let mut offset = self.scroll.offset();
            offset.y = (offset.y + self.scroll.bounds().top() + px(24.) - top).min(px(0.));
            self.scroll.set_offset(offset);
            cx.notify();
        }
    }

    /// Short marks at the left edge, one per heading, that open into the list of
    /// headings. Reads the rows of the last frame to find the current one.
    fn outline(&mut self, theme: Theme, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.outline_reveal
            .set(self.outline_hovered || self.outline_pinned);
        let headings = self.document.headings();
        if headings.len() < 2 {
            return None;
        }
        let edge = self.scroll.bounds().top() + px(48.);
        let seen = self
            .rows
            .borrow()
            .iter()
            .find(|row| row.bounds.bottom() > edge)
            .map_or(0, |row| row.range.start);
        let current = headings
            .iter()
            .rposition(|(range, _)| range.start <= seen)
            .unwrap_or(0);
        let mark = move |index: usize, depth: u8| {
            let active = index == current;
            let width = match depth {
                _ if active => 14.,
                1 => 11.,
                _ => 8.,
            };
            div()
                .flex_none()
                .w(px(width))
                .h(px(1.5))
                .rounded_full()
                .bg(rgb(if active {
                    theme.accent
                } else {
                    theme.control_border
                }))
        };
        let content = if self.outline_reveal.present() {
            let rows = headings.iter().enumerate().map(|(index, (range, depth))| {
                let title = self.text[range.clone()]
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .trim_start_matches('#')
                    .trim()
                    .replace(['*', '`'], "");
                let at = range.start;
                crate::ui::list_row(("note-outline-row", index), false, theme)
                    .h(px(26.))
                    .px(px(8.))
                    .gap(px(8.))
                    .child(div().w(px(16.)).flex_none().child(mark(index, *depth)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .pl(px(12. * f32::from(depth.saturating_sub(1))))
                            .when(index == current, |title| {
                                title
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.heading))
                            })
                            .child(title),
                    )
                    .on_click(cx.listener(move |editor, _, _, cx| {
                        editor.scroll_to_heading(at, cx);
                    }))
            });
            let pinned = self.outline_pinned;
            let panel = div()
                .flex()
                .flex_col()
                .rounded(px(crate::ui::CARD_RADIUS))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.surface))
                .child(
                    div().flex().justify_end().px(px(4.)).pt(px(4.)).child(
                        crate::icons::icon_button(
                            "note-outline-pin",
                            "pin",
                            t("Pin outline"),
                            theme,
                        )
                        .size(px(crate::ui::COMPACT_HEIGHT))
                        .when(pinned, |pin| pin.bg(rgb(theme.control)))
                        .on_click(cx.listener(|editor, _, _, cx| {
                            editor.outline_pinned = !editor.outline_pinned;
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    div()
                        .id("note-outline-list")
                        .max_h(px(420.))
                        .overflow_y_scroll()
                        .px(px(4.))
                        .pb(px(4.))
                        .children(rows),
                );
            self.outline_reveal.wrap(panel, px(280.), 0.)
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .p(px(6.))
                .children(
                    headings
                        .iter()
                        .take(28)
                        .enumerate()
                        .map(|(index, (_, depth))| mark(index, *depth)),
                )
                .into_any_element()
        };
        Some(
            div()
                .id("note-outline")
                .absolute()
                .top(px(24.))
                .left(px(6.))
                // Keeps the pointer inside while the list is still narrow.
                .min_w(px(28.))
                .occlude()
                .cursor_default()
                .text_size(crate::prefs::ui_text(12.))
                .text_color(rgb(theme.secondary))
                .on_hover(cx.listener(|editor, hovered, _, cx| {
                    editor.outline_hovered = *hovered;
                    cx.notify();
                }))
                .child(content),
        )
    }
}

fn text_selected(selection: &Range<usize>, line: &Range<usize>) -> bool {
    selection.start <= line.end && selection.end >= line.start
}

/// RaKit opens only web links from a note.
pub fn open_link(url: &str, cx: &mut App) {
    if let Ok(url) = rakit_core::notes::external_url(url) {
        cx.open_url(url);
    }
}

fn index_at(row: &Row, local: Point<Pixels>) -> usize {
    let y = local
        .y
        .max(px(0.))
        .min(row.line.size(row.line_height).height - px(1.));
    let display = row
        .line
        .closest_index_for_position(point(local.x.max(px(0.)), y), row.line_height)
        .unwrap_or_else(|index| index);
    to_source(&row.segments, display).clamp(row.range.start, row.range.end)
}

impl Render for NoteEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = crate::prefs::Prefs::get(cx);
        let theme = prefs.theme;
        let size = f32::from(if prefs.settings.notes_match_terminal {
            prefs.settings.font_size
        } else {
            prefs.settings.notes_font_size
        });
        self.table.sync_focus(window, cx);
        self.blink(window, cx);
        // Before the body clears the rows of the last frame.
        let outline = self.outline(theme, cx);
        let body = self.render_body(size, theme, window, cx);
        let header = self
            .header
            .clone()
            .map(|(title, disabled)| super::title_field(&title, disabled, theme));
        let focus = self.focus.clone();
        let entity = cx.entity();
        let rows = self.rows.clone();
        let scroll = self.scroll.clone();
        let reveal = std::mem::take(&mut self.reveal);
        let cursor = self.cursor();
        let page = div()
            .id("note-editor")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .cursor_text()
            .text_size(px(size))
            .on_key_down(cx.listener(Self::key))
            .on_action(cx.listener(|editor, _: &Indent, window, cx| {
                if !editor.table.editing() && !editor.focus.is_focused(window) {
                    cx.propagate();
                    window.focus_next(cx);
                } else if editor.table.editing() {
                    table::step(editor, 1, false, window, cx);
                } else if let Some(title) = editor.suggestions().first() {
                    editor.complete_link(title, cx);
                } else {
                    editor.indent(false, cx);
                }
            }))
            .on_action(cx.listener(|editor, _: &Outdent, window, cx| {
                if !editor.table.editing() && !editor.focus.is_focused(window) {
                    cx.propagate();
                    window.focus_prev(cx);
                } else if editor.table.editing() {
                    table::step(editor, -1, false, window, cx);
                } else {
                    editor.indent(true, cx);
                }
            }))
            // Escape leaves a table cell; in the text, Escape then Tab moves on.
            .on_action(cx.listener(|editor, _: &Leave, window, cx| {
                if editor.table.editing() {
                    table::leave(editor, window, cx);
                } else {
                    window.focus_next(cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(|editor, event: &MouseMoveEvent, _, cx| {
                if editor.selecting
                    && event.dragging()
                    && let Some(at) = editor.hit(event.position)
                {
                    let view = editor.scroll.bounds();
                    let mut offset = editor.scroll.offset();
                    if event.position.y < view.top() + px(24.) {
                        offset.y = (offset.y + px(12.)).min(px(0.));
                        editor.scroll.set_offset(offset);
                    } else if event.position.y > view.bottom() - px(24.) {
                        offset.y -= px(12.);
                        editor.scroll.set_offset(offset);
                    }
                    editor.select_to(at, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|editor, _, _, _| editor.selecting = false),
            )
            .child(
                super::column(window)
                    .children(header)
                    .child(body.min_h(px(240.)).pb(px(100.))),
            )
            // Registered once per frame, after every line has been placed.
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        if !reveal {
                            return;
                        }
                        // Keep the cursor inside the viewport.
                        let view = scroll.bounds();
                        if let Some(row) = rows
                            .borrow()
                            .iter()
                            .find(|row| row.range.start <= cursor && cursor <= row.range.end)
                        {
                            let display = to_display(&row.segments, cursor);
                            let y = row.bounds.top()
                                + row
                                    .line
                                    .position_for_index(display, row.line_height)
                                    .map_or(px(0.), |position| position.y);
                            let mut offset = scroll.offset();
                            if y < view.top() {
                                offset.y += view.top() - y;
                            } else if y + row.line_height > view.bottom() {
                                offset.y -= y + row.line_height - view.bottom();
                            } else {
                                return;
                            }
                            scroll.set_offset(offset);
                            window.refresh();
                        }
                    },
                )
                .absolute()
                .size_0(),
            );
        let suggestions = if self.focus.is_focused(window) {
            self.suggestions()
        } else {
            Vec::new()
        };
        div()
            .relative()
            .size_full()
            .child(page)
            .children(outline)
            .when(!suggestions.is_empty(), |page| {
                page.child(
                    crate::ui::popup(theme)
                        .absolute()
                        .left(px(12.))
                        .bottom(px(12.))
                        .p(px(4.))
                        .children(suggestions.into_iter().enumerate().map(|(i, title)| {
                            crate::ui::list_row(("wiki-suggestion", i), i == 0, theme)
                                .px(px(8.))
                                .py(px(4.))
                                .child(title.clone())
                                .on_click(cx.listener(move |editor, _, window, cx| {
                                    editor.complete_link(&title, cx);
                                    window.focus(&editor.focus, cx);
                                }))
                        })),
                )
            })
    }
}

impl NoteEditor {
    fn offset_to_utf16(&self, at: usize) -> usize {
        self.text[..at].encode_utf16().count()
    }

    fn offset_from_utf16(&self, at: usize) -> usize {
        let mut units = 0;
        for (index, character) in self.text.char_indices() {
            if units >= at {
                return index;
            }
            units += character.len_utf16();
        }
        self.text.len()
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }
}

impl EntityInputHandler for NoteEditor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range);
        *adjusted = Some(self.range_to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selection),
            reversed: self.reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.range_from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        let composing = self.marked.is_some();
        let cursor = range.start + text.len();
        if self.apply_edit(
            Edit {
                range,
                insert: text.to_owned(),
                select: cursor..cursor,
            },
            !composing,
            !composing,
            cx,
        ) {
            self.marked = None;
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.range_from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection.clone());
        let start = range.start;
        let inner = selected.map_or(text.len()..text.len(), |selected| {
            let byte = |units: usize| {
                let mut count = 0;
                for (index, character) in text.char_indices() {
                    if count >= units {
                        return index;
                    }
                    count += character.len_utf16();
                }
                text.len()
            };
            byte(selected.start)..byte(selected.end)
        });
        let composing = self.marked.is_some();
        let edit = Edit {
            range,
            insert: text.to_owned(),
            select: start + inner.start..start + inner.end,
        };
        // Only the first marked edit records the state before the composition.
        if self.apply_edit(edit, false, !composing, cx) {
            self.marked = (!text.is_empty()).then_some(start..start + text.len());
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        element: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let at = self.offset_from_utf16(range.start);
        let rows = self.rows.borrow();
        let Some(row) = rows
            .iter()
            .find(|row| row.range.start <= at && at <= row.range.end)
        else {
            return Some(element);
        };
        let position = row
            .line
            .position_for_index(to_display(&row.segments, at), row.line_height)
            .unwrap_or_default();
        Some(Bounds::new(
            row.bounds.origin + position,
            size(px(1.), row.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.hit(point).map(|at| self.offset_to_utf16(at))
    }
}

/// The checkbox of a task, centered on its line.
fn task_box(
    origin: Point<Pixels>,
    line_height: Pixels,
    size_px: Pixels,
    done: bool,
    theme: Theme,
    window: &mut Window,
) {
    let side = (size_px * 1.05).round();
    let at = origin + point(px(0.), ((line_height - side) / 2.).round());
    window.paint_quad(quad(
        Bounds::new(at, size(side, side)),
        px(4.),
        rgb(if done {
            theme.accent
        } else {
            theme.terminal.background
        }),
        px(1.5),
        rgb(if done {
            theme.accent
        } else {
            theme.control_border
        }),
        BorderStyle::Solid,
    ));
    if done {
        let mut check = PathBuilder::stroke(px(1.8));
        check.move_to(at + point(side * 0.24, side * 0.52));
        check.line_to(at + point(side * 0.43, side * 0.70));
        check.line_to(at + point(side * 0.77, side * 0.32));
        if let Ok(path) = check.build() {
            window.paint_path(path, rgb(theme.accent_contrast));
        }
    }
}

struct LineElement {
    editor: Entity<NoteEditor>,
    range: Range<usize>,
    text: SharedString,
    runs: Vec<TextRun>,
    size: Pixels,
    line_height: Pixels,
    segments: Rc<Vec<Segment>>,
    selection: Range<usize>,
    caret: Option<usize>,
    theme: Theme,
    blink: bool,
}

impl Element for LineElement {
    type RequestLayoutState = Rc<RefCell<Option<Rc<WrappedLine>>>>;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let shaped: Self::RequestLayoutState = Rc::default();
        let measured = shaped.clone();
        let text = self.text.clone();
        let runs = self.runs.clone();
        let (size_px, line_height) = (self.size, self.line_height);
        let mut style = Style_::default();
        style.size.width = relative(1.).into();
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let line = window
                .text_system()
                .shape_text(text.clone(), size_px, &runs, width, None)
                .ok()
                .and_then(|mut lines| (!lines.is_empty()).then(|| lines.remove(0)));
            let measured_size = line
                .as_ref()
                .map_or(size(px(0.), line_height), |line| line.size(line_height));
            *measured.borrow_mut() = line.map(Rc::new);
            size(width.unwrap_or(measured_size.width), measured_size.height)
        });
        (id, shaped)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaped: &mut Self::RequestLayoutState,
        _: &mut Window,
        cx: &mut App,
    ) {
        if let Some(line) = shaped.borrow().clone() {
            self.editor.read(cx).rows.borrow_mut().push(Row {
                range: self.range.clone(),
                bounds,
                line,
                line_height: self.line_height,
                segments: self.segments.clone(),
            });
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaped: &mut Self::RequestLayoutState,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(line) = shaped.borrow().clone() else {
            return;
        };
        let height = self.line_height;
        for segment in self.segments.iter() {
            if let Some(Replace::Task(done)) = segment.with {
                let at = line
                    .position_for_index(segment.display.start, height)
                    .unwrap_or_default();
                task_box(
                    bounds.origin + at,
                    height,
                    self.size,
                    done,
                    self.theme,
                    window,
                );
            }
        }
        let position = |at: usize| {
            line.position_for_index(to_display(&self.segments, at), height)
                .unwrap_or_default()
        };
        let from = self.selection.start.max(self.range.start);
        let to = self.selection.end.min(self.range.end);
        let newline = self.selection.end > self.range.end && self.selection.start <= self.range.end;
        if !self.selection.is_empty() && (from < to || newline) {
            let start = position(from.min(self.range.end));
            let mut end = position(to.max(from.min(self.range.end)));
            if newline {
                end.x += px(6.);
            }
            let color = rgb(self.theme.accent_soft);
            let mut y = start.y;
            while y <= end.y {
                let left = if y == start.y { start.x } else { px(0.) };
                let right = if y == end.y { end.x } else { bounds.size.width };
                window.paint_quad(fill(
                    Bounds::new(
                        bounds.origin + point(left, y),
                        size((right - left).max(px(0.)), height),
                    ),
                    color,
                ));
                y += height;
            }
        }
        let _ = line.paint_background(bounds.origin, height, TextAlign::Left, None, window, cx);
        let _ = line.paint(bounds.origin, height, TextAlign::Left, None, window, cx);
        if let Some(caret) = self.caret
            && !self.blink
            && self.editor.read(cx).focus.is_focused(window)
        {
            window.paint_quad(fill(
                Bounds::new(bounds.origin + position(caret), size(px(1.5), height)),
                rgb(self.theme.cursor),
            ));
        }
    }
}

type Style_ = gpui::Style;
