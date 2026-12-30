//! The Markdown editor of a note: Live Preview and Source over one buffer.

mod editing;
mod input;
mod keyboard;
mod lines;
mod outline;
mod pointer;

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
