//! Command blocks as one virtual list. While a command runs, its heading ends
//! the list and the live grid continues it below, so output never moves views.

use super::{
    Pane,
    block_tools::Filter,
    find::Match,
    select::{Pos, Selection, links},
};
use crate::{
    icons::{icon, icon_button, short_path},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use rakit_core::theme::Theme;
use rakit_terminal::{Block, OutputLine};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::Arc,
    time::Duration,
};

/// Find matches of one line, and which of them is current.
type Marks = Vec<(Range<usize>, bool)>;

#[derive(Clone, Copy)]
enum Row {
    Meta(usize),
    /// Block, line, and the byte where this screen row starts.
    Command(usize, usize, usize),
    Output(usize, usize, usize),
    Gap(usize),
    LiveGap,
    LiveMeta,
    LiveCommand(usize),
}

impl Row {
    /// The finished block this row belongs to; none for the running command.
    fn block(self) -> Option<usize> {
        match self {
            Self::Meta(b) | Self::Command(b, _, _) | Self::Output(b, _, _) | Self::Gap(b) => {
                Some(b)
            }
            Self::LiveGap | Self::LiveMeta | Self::LiveCommand(_) => None,
        }
    }
}

#[derive(Default)]
pub(super) struct BlockList {
    pub(super) blocks: Vec<Arc<Block>>,
    revision: u64,
    collapsed: HashSet<u64>,
    rows: Vec<Row>,
    /// The running command and its context line.
    live: Option<(String, String)>,
    scroll: UniformListScrollHandle,
    /// Find matches by block, command or output, and line.
    marks: HashMap<(u64, bool, usize), Marks>,
    /// The open block menu, where it was opened and the path clicked.
    menu: Option<(u64, Point<Pixels>, Option<std::path::PathBuf>)>,
    /// Text selected across the finished blocks.
    pub(super) selection: Option<Selection>,
    /// The block whose output was just copied.
    copied: Option<u64>,
    selected: Option<u64>,
    /// The block under the pointer, which shows its actions.
    hovered: Option<u64>,
    bookmarks: HashSet<u64>,
    pub(super) filter: Option<Filter>,
    query: String,
    pub(super) sticky_off: bool,
    /// Screen columns; zero until the pane is measured.
    cols: usize,
}

impl BlockList {
    /// Returns whether the finished blocks changed.
    pub(super) fn update(
        &mut self,
        revision: u64,
        blocks: impl FnOnce() -> Vec<Arc<Block>>,
    ) -> bool {
        let changed = revision != self.revision;
        if changed {
            self.revision = revision;
            self.blocks = blocks();
            let blocks = &self.blocks;
            let kept = |id: &u64| blocks.iter().any(|b| b.id == *id);
            self.collapsed.retain(kept);
            self.bookmarks.retain(kept);
            self.selected = self.selected.filter(kept);
            self.filter = self.filter.take().filter(|filter| kept(&filter.block));
            self.marks.clear();
            self.menu = None;
            self.rebuild();
            self.scroll.scroll_to_bottom();
        }
        changed
    }

    /// Wrap to `cols` columns; true when the rows changed.
    pub(super) fn wrap(&mut self, cols: usize) -> bool {
        if cols == self.cols {
            return false;
        }
        self.cols = cols;
        self.rebuild();
        true
    }

    fn rebuild(&mut self) {
        let cols = self.cols;
        self.rows.clear();
        for (index, block) in self.blocks.iter().enumerate() {
            self.rows.push(Row::Gap(index));
            self.rows.push(Row::Meta(index));
            for (line, text) in block.command.lines().enumerate() {
                self.rows
                    .extend(breaks(text, cols).map(|start| Row::Command(index, line, start)));
            }
            if !self.collapsed.contains(&block.id) {
                let filter = self.filter.as_ref().filter(|f| f.block == block.id);
                let lines = match filter {
                    Some(filter) => filter.lines(block, &self.query),
                    None => (0..block.lines.len()).collect(),
                };
                for line in lines {
                    let text = &block.lines[line].text;
                    self.rows
                        .extend(breaks(text, cols).map(|start| Row::Output(index, line, start)));
                }
            }
        }
        if let Some((command, _)) = &self.live {
            self.rows.push(Row::LiveGap);
            self.rows.push(Row::LiveMeta);
            self.rows
                .extend((0..command.lines().count()).map(Row::LiveCommand));
        }
    }

    pub(super) fn set_live(&mut self, live: Option<(String, String)>) {
        let command = |live: &Option<(String, String)>| live.as_ref().map(|l| l.0.clone());
        let changed = command(&self.live) != command(&live);
        self.live = live;
        if changed {
            self.rebuild();
            self.follow();
        }
    }

    /// Keep the newest output in view.
    pub(super) fn follow(&self) {
        self.scroll.scroll_to_bottom();
    }

    pub(super) fn set_filter(&mut self, filter: Option<Filter>, query: &str) {
        self.filter = filter;
        query.clone_into(&mut self.query);
        self.rebuild();
        if let Some(id) = self.filter.as_ref().map(|filter| filter.block) {
            self.scroll_to(id);
        }
    }

    pub(super) fn filtered_text(&self) -> Option<String> {
        let filter = self.filter.as_ref()?;
        let block = self.blocks.iter().find(|b| b.id == filter.block)?;
        let lines = filter.lines(block, &self.query);
        Some(
            lines
                .into_iter()
                .map(|line| block.lines[line].text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    /// The selected block, or the newest one.
    pub(super) fn current(&self) -> Option<u64> {
        self.selected.or_else(|| self.blocks.last().map(|b| b.id))
    }

    fn scroll_to(&self, id: u64) {
        let row = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Meta(block) if self.blocks[*block].id == id));
        if let Some(row) = row {
            self.scroll.scroll_to_item(row, ScrollStrategy::Top);
        }
    }

    pub(super) fn select(&mut self, id: u64) {
        self.selected = Some(id);
        self.scroll_to(id);
    }

    fn selection_style(
        &self,
        block: u64,
        part: u8,
        line: usize,
        len: usize,
        theme: Theme,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let style = HighlightStyle {
            background_color: Some(rgba((theme.accent << 8) | 0x40).into()),
            ..Default::default()
        };
        self.selection
            .and_then(|selection| selection.range(block, part, line, len))
            .map(|range| (range, style))
            .into_iter()
            .collect()
    }

    pub(super) fn selected(&self) -> Option<u64> {
        self.selected
    }

    pub(super) fn set_selected(&mut self, id: u64) {
        self.selected = Some(id);
    }

    /// Output lines on show, which a filter narrows.
    pub(super) fn visible_lines(&self, block: &Block) -> Vec<usize> {
        match self.filter.as_ref().filter(|f| f.block == block.id) {
            Some(filter) => filter.lines(block, &self.query),
            None => (0..block.lines.len()).collect(),
        }
    }

    pub(super) fn clear_selection(&mut self) {
        self.selected = None;
    }

    pub(super) fn select_step(&mut self, forward: bool) {
        let ids: Vec<u64> = self.blocks.iter().map(|b| b.id).collect();
        let current = self
            .selected
            .and_then(|id| ids.iter().position(|item| *item == id));
        let next = match current {
            Some(index) if forward => (index + 1).min(ids.len() - 1),
            Some(index) => index.saturating_sub(1),
            None => ids.len().saturating_sub(1),
        };
        if let Some(id) = ids.get(next) {
            self.select(*id);
        }
    }

    pub(super) fn scroll_to_edge(&mut self, end: bool) {
        let Some(id) = self.current() else {
            return;
        };
        let belongs = |row: &Row| row.block().is_some_and(|b| self.blocks[b].id == id);
        let row = if end {
            self.rows.iter().rposition(belongs)
        } else {
            self.rows.iter().position(belongs)
        };
        if let Some(row) = row {
            let strategy = if end {
                ScrollStrategy::Bottom
            } else {
                ScrollStrategy::Top
            };
            self.scroll.scroll_to_item(row, strategy);
        }
    }

    pub(super) fn bookmarked(&self, id: u64) -> bool {
        self.bookmarks.contains(&id)
    }

    fn toggle_bookmark(&mut self, id: u64) {
        if !self.bookmarks.remove(&id) {
            self.bookmarks.insert(id);
        }
    }

    pub(super) fn jump_bookmark(&mut self, forward: bool) {
        // Block ids grow with time, so they order the bookmarks.
        let from = self.selected.unwrap_or(u64::MAX);
        let ids = self.bookmarks.iter().copied();
        let next = if forward {
            ids.filter(|id| *id > from).min()
        } else {
            ids.filter(|id| *id < from).max()
        };
        if let Some(id) = next {
            self.select(id);
        }
    }

    fn toggle(&mut self, id: u64) {
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
        self.rebuild();
    }

    pub(super) fn clear_search(&mut self) {
        self.marks.clear();
    }

    pub(super) fn set_marks(&mut self, matches: &[Match], current: usize, reveal: bool) {
        self.marks.clear();
        for (index, found) in matches.iter().enumerate() {
            self.marks
                .entry((found.block, found.command, found.line))
                .or_default()
                .push((found.range.clone(), index == current));
        }
        for marks in self.marks.values_mut() {
            marks.sort_by_key(|(range, _)| range.start);
        }
        let Some(found) = matches.get(current).filter(|_| reveal) else {
            return;
        };
        if self.collapsed.remove(&found.block) {
            self.rebuild();
        }
        let row = self.rows.iter().position(|row| match *row {
            Row::Command(b, l, _) => {
                found.command && l == found.line && self.blocks[b].id == found.block
            }
            Row::Output(b, l, _) => {
                !found.command && l == found.line && self.blocks[b].id == found.block
            }
            _ => false,
        });
        if let Some(row) = row {
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
    }
}

/// `(0.055s)`, with the exit code spelled out when the command failed.
fn status(block: &Block) -> String {
    let time = block
        .seconds
        .map_or_else(String::new, |s| format!(" ({s:.3}s)"));
    match block.exit_status {
        Some(0) => time,
        Some(code) => format!("{time} · Exit {code}"),
        None if block.seconds.is_some() => format!("{time} · unknown exit"),
        None => " · shell output".into(),
    }
}

fn mark_styles(
    marks: Option<&Marks>,
    theme: Theme,
) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> {
    marks.into_iter().flatten().map(move |(range, current)| {
        let style = if *current {
            HighlightStyle {
                color: Some(rgb(theme.terminal.background).into()),
                background_color: Some(rgb(theme.accent).into()),
                ..Default::default()
            }
        } else {
            HighlightStyle {
                background_color: Some(rgba((theme.accent << 8) | 0x4d).into()),
                ..Default::default()
            }
        };
        (range.clone(), style)
    })
}

fn output_highlights(
    line: &OutputLine,
    marks: Option<&Marks>,
    chosen: Vec<(Range<usize>, HighlightStyle)>,
    theme: Theme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let spans = line.spans.iter().map(|span| {
        (
            span.range.clone(),
            HighlightStyle {
                color: span.fg.map(|c| rgb(c).into()),
                background_color: span.bg.map(|c| rgb(c).into()),
                font_weight: span.bold.then_some(FontWeight::BOLD),
                font_style: span.italic.then_some(FontStyle::Italic),
                ..Default::default()
            },
        )
    });
    let linked = links(&line.text).into_iter().map(|range| {
        let underline = UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        };
        let style = HighlightStyle {
            underline: Some(underline),
            ..Default::default()
        };
        (range, style)
    });
    let shown = combine_highlights(
        spans.collect::<Vec<_>>(),
        mark_styles(marks, theme).collect::<Vec<_>>(),
    )
    .collect::<Vec<_>>();
    let shown = combine_highlights(shown, linked.collect::<Vec<_>>()).collect::<Vec<_>>();
    combine_highlights(shown, chosen).collect()
}

/// Columns a character takes on screen; an approximation of East Asian width.
fn columns(c: char) -> usize {
    match u32::from(c) {
        0x300..=0x36f | 0x200b..=0x200f | 0xfe00..=0xfe0f => 0,
        0x1100..=0x115f
        | 0x2e80..=0xa4cf
        | 0xac00..=0xd7a3
        | 0xf900..=0xfaff
        | 0xfe30..=0xfe4f
        | 0xff00..=0xff60
        | 0xffe0..=0xffe6
        | 0x1f300..=0x1faff
        | 0x20000..=0x3fffd => 2,
        _ => 1,
    }
}

/// Where the screen row that starts at byte `start` ends.
fn row_end(text: &str, start: usize, cols: usize) -> usize {
    let mut used = 0;
    if cols > 0 {
        for (at, c) in text[start..].char_indices() {
            used += columns(c);
            if used > cols && at > 0 {
                return start + at;
            }
        }
    }
    text.len()
}

/// The start of every screen row of `text`; an empty line still takes one.
fn breaks(text: &str, cols: usize) -> impl Iterator<Item = usize> {
    std::iter::successors(Some(0), move |&start| {
        let end = row_end(text, start, cols);
        (end < text.len()).then_some(end)
    })
}

/// The highlights of one screen row, relative to its start.
fn within(
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    row: &Range<usize>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    highlights
        .into_iter()
        .filter_map(|(range, style)| {
            let start = range.start.max(row.start);
            let end = range.end.min(row.end);
            (start < end).then(|| (start - row.start..end - row.start, style))
        })
        .collect()
}

impl Pane {
    fn block_header(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let sticky_enabled = Prefs::get(cx).settings.sticky_headers;
        let block = self.history.blocks[index].clone();
        let id = block.id;
        let place = block.cwd.as_deref().map(short_path).unwrap_or_default();
        let meta = format!("{place}{}", status(&block));
        // Only the exit code is colored.
        let failure = meta.find("· Exit").map(|at| {
            (
                at + "· ".len()..meta.len(),
                HighlightStyle {
                    color: Some(rgb(theme.error).into()),
                    ..Default::default()
                },
            )
        });
        let shown = self.history.hovered == Some(id) || self.history.selected == Some(id);
        let filtering = self.history.filter.as_ref().is_some_and(|f| f.block == id);
        let sticky_off = self.history.sticky_off;
        let copied = self.history.copied == Some(id);
        let action = |name: &'static str, glyph: &'static str, label: &'static str| {
            icon_button((name, id as usize), glyph, label, theme).size(px(20.))
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(11.))
            .text_color(rgb(theme.muted))
            .child(
                div()
                    .id(("block-fold", id as usize))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .child(StyledText::new(meta).with_highlights(failure))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.selected = Some(id);
                        this.history.toggle(id);
                        cx.notify();
                    })),
            )
            .children(
                self.history
                    .bookmarked(id)
                    .then(|| div().text_color(rgb(theme.accent)).child("◆")),
            )
            .when(shown && sticky_enabled, |row| {
                let label = if sticky_off {
                    "Show sticky header in pane"
                } else {
                    "Hide sticky header in pane"
                };
                row.child(
                    action("block-sticky", "pin", label)
                        .when(sticky_off, |button| button.bg(rgb(theme.accent_soft)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.history.sticky_off = !this.history.sticky_off;
                            cx.notify();
                        })),
                )
            })
            .when(shown || filtering, |row| {
                row.child(
                    action("block-filter", "list-filter", "Filter block output")
                        .when(filtering, |button| button.bg(rgb(theme.accent_soft)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.toggle_filter(id, window, cx)
                        })),
                )
            })
            .when(shown, |row| {
                row.child(
                    action("block-menu", "ellipsis", "Block actions").on_click(cx.listener(
                        move |this, event: &ClickEvent, _, cx| {
                            this.history.selected = Some(id);
                            this.history.menu = Some((id, event.position(), None));
                            cx.notify();
                        },
                    )),
                )
                .child(
                    action(
                        "block-copy",
                        if copied { "check" } else { "copy" },
                        "Copy output",
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.copy_block(id, block.output(), cx)),
                    ),
                )
            })
    }

    /// Copy text of a block and tick its copy button for a moment.
    fn copy_block(&mut self, id: u64, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.history.copied = Some(id);
        cx.notify();
        cx.spawn(async move |pane, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = pane.update(cx, |pane, cx| {
                if pane.history.copied == Some(id) {
                    pane.history.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn block_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, position, ref path) = self.history.menu.clone()?;
        let theme = Prefs::get(cx).theme;
        let sticky_enabled = Prefs::get(cx).settings.sticky_headers;
        let block = self.history.blocks.iter().find(|b| b.id == id)?.clone();
        let command = block.command.clone();
        let output = block.output();
        let both = format!("{command}\n{output}");
        let ready = self.composer_ready() && !command.trim().is_empty();
        let filtering = self.history.filter.as_ref().is_some_and(|f| f.block == id);
        type Run = Box<dyn Fn(&mut Pane, &mut Window, &mut Context<Pane>)>;
        let mut items: Vec<(&'static str, bool, bool, Run)> = Vec::new();
        let mut item = |label, enabled, separated, run: Run| {
            items.push((label, enabled, separated, run));
        };
        let copy = |text: String| -> Run {
            Box::new(move |this, _, cx| this.copy_block(id, text.clone(), cx))
        };
        if let Some(path) = path.clone() {
            let shown = path.clone();
            item(
                "Open file",
                true,
                false,
                Box::new(move |_, _, cx| cx.open_with_system(&path)),
            );
            item(
                "Show in Finder",
                true,
                false,
                Box::new(move |_, _, cx| cx.reveal_path(&shown)),
            );
        }
        let selected = self.selected_text();
        item(
            "Copy selection",
            selected.is_some(),
            false,
            copy(selected.unwrap_or_default()),
        );
        item(
            "Copy command",
            !command.is_empty(),
            false,
            copy(command.clone()),
        );
        item("Copy output", true, false, copy(output));
        item("Copy command and output", true, false, copy(both));
        item(
            if self.history.sticky_off {
                "Show sticky header in pane"
            } else {
                "Hide sticky header in pane"
            },
            sticky_enabled,
            true,
            Box::new(|this, _, _| this.history.sticky_off = !this.history.sticky_off),
        );
        item(
            "Jump to command start",
            true,
            false,
            Box::new(move |this, _, _| this.history.select(id)),
        );
        item(
            "Reuse command",
            ready,
            true,
            Box::new(move |this, window, cx| {
                this.set_draft(&command, window, cx);
                this.composer.focus_handle(cx).focus(window, cx);
            }),
        );
        item(
            if self.history.bookmarked(id) {
                "Remove block bookmark"
            } else {
                "Bookmark block"
            },
            true,
            false,
            Box::new(move |this, _, _| this.history.toggle_bookmark(id)),
        );
        item(
            if filtering {
                "Hide block filter"
            } else {
                "Filter block output"
            },
            true,
            true,
            Box::new(move |this, window, cx| this.toggle_filter(id, window, cx)),
        );
        item(
            "Find in block",
            true,
            false,
            Box::new(move |this, window, cx| this.find_in_block(id, window, cx)),
        );
        let rows = items
            .into_iter()
            .enumerate()
            .map(|(index, (label, enabled, separated, run))| {
                div()
                    .flex()
                    .flex_col()
                    .when(separated, |group| {
                        group.child(div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line)))
                    })
                    .child(
                        div()
                            .id(("block-menu-item", index))
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(4.))
                            .when(!enabled, |row| row.opacity(0.4))
                            .when(enabled, |row| {
                                row.cursor_pointer()
                                    .hover(move |row| row.bg(rgb(theme.accent_soft)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.history.menu = None;
                                        run(this, window, cx);
                                        cx.notify();
                                    }))
                            })
                            .child(label),
                    )
            })
            .collect::<Vec<_>>();
        let menu = div()
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(170.))
            .p(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .shadow(vec![BoxShadow {
                color: rgba(0x00000066).into(),
                offset: point(px(0.), px(8.)),
                blur_radius: px(32.),
                spread_radius: px(0.),
                inset: false,
            }])
            .font_family(".SystemUIFont")
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.history.menu = None;
                cx.notify();
            }))
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(4.))
                    .child(menu),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// Mouse selection over one line of text.
    fn text_row(
        &self,
        row: Stateful<Div>,
        at: Pos,
        layout: TextLayout,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let spot = move |layout: &TextLayout, position: Point<Pixels>| {
            let byte = match layout.index_for_position(position) {
                Ok(byte) | Err(byte) => byte,
            };
            Pos {
                byte: at.byte + byte,
                ..at
            }
        };
        let (moved, released, menu) = (layout.clone(), layout.clone(), layout.clone());
        let id = at.block;
        row.cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.press_text(spot(&layout, event.position), event, cx)
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    this.drag_text(spot(&moved, event.position), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseUpEvent, _, cx| {
                    this.release_text(spot(&released, event.position), event, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let position = event.position;
                    this.history.selected = Some(id);
                    this.history.menu = Some((id, position, None));
                    // The path, if any, joins the menu once it is found.
                    this.with_path(spot(&menu, position), cx, move |this, path, cx| {
                        if let Some(open) = &mut this.history.menu {
                            open.2 = Some(path);
                            cx.notify();
                        }
                    });
                    cx.notify();
                }),
            )
    }

    fn block_row(&self, index: usize, height: Pixels, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Prefs::get(cx).theme;
        let row = self.history.rows[index];
        let Some(block) = row.block().map(|block| &self.history.blocks[block]) else {
            return self.live_row(index, row, height, theme);
        };
        let id = block.id;
        let failed = block.exit_status.is_some_and(|code| code != 0);
        let selected = self.history.selected == Some(id);
        let element = div()
            .id(("block-row", index))
            .h(height)
            .w_full()
            .pl(px(12.))
            .pr(px(14.))
            .border_l_2()
            .border_color(rgba(if matches!(row, Row::Gap(_)) {
                0
            } else if failed {
                (theme.error << 8) | 0xff
            } else if selected {
                (theme.accent << 8) | 0xff
            } else {
                0
            }))
            .whitespace_nowrap()
            .overflow_hidden()
            .when(selected && !matches!(row, Row::Gap(_)), |row| {
                row.bg(rgb(theme.accent_soft))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.history.selected = Some(id);
                cx.notify();
            }))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.history.hovered != Some(id) {
                    this.history.hovered = Some(id);
                    cx.notify();
                }
            }));
        match row {
            // The divider sits in the gap above each block.
            Row::Gap(_) => element
                .pl_0()
                .pr_0()
                .child(div().mt(height / 2.).w_full().h(px(1.)).bg(rgb(theme.line))),
            Row::Meta(block) => element.child(self.block_header(block, cx)),
            Row::Command(block, line, start) => {
                let block = &self.history.blocks[block];
                let text = block
                    .command
                    .lines()
                    .nth(line)
                    .unwrap_or_default()
                    .to_owned();
                let shown = start..row_end(&text, start, self.history.cols);
                let marks = self.history.marks.get(&(id, true, line));
                let chosen = self.history.selection_style(id, 0, line, text.len(), theme);
                let highlights =
                    combine_highlights(mark_styles(marks, theme).collect::<Vec<_>>(), chosen)
                        .collect::<Vec<_>>();
                let styled = StyledText::new(text[shown.clone()].to_owned())
                    .with_highlights(within(highlights, &shown));
                let at = Pos {
                    block: id,
                    part: 0,
                    line,
                    byte: start,
                };
                let element = self.text_row(element, at, styled.layout().clone(), cx);
                let foldable = line == 0 && start == 0 && !block.lines.is_empty();
                let glyph = if self.history.collapsed.contains(&id) {
                    "chevron-right"
                } else {
                    "chevron-down"
                };
                element.child(
                    div()
                        .id(("block-command", index))
                        .group("block-command")
                        .relative()
                        .size_full()
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            // A drag selects; only a plain click folds.
                            if event.click_count() == 1 && this.selected_text().is_none() {
                                this.history.toggle(id);
                                cx.notify();
                            }
                        }))
                        .children(foldable.then(|| {
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .invisible()
                                .group_hover("block-command", |mark| mark.visible())
                                .child(icon(glyph, 14., theme.secondary))
                        }))
                        .child(
                            div()
                                .when(foldable, |text| {
                                    text.group_hover("block-command", |text| text.pl(px(18.)))
                                })
                                .child(styled),
                        ),
                )
            }
            Row::Output(block, line, start) => {
                let value = &self.history.blocks[block].lines[line];
                let shown = start..row_end(&value.text, start, self.history.cols);
                let chosen = self
                    .history
                    .selection_style(id, 1, line, value.text.len(), theme);
                let highlights = output_highlights(
                    value,
                    self.history.marks.get(&(id, false, line)),
                    chosen,
                    theme,
                );
                let styled = StyledText::new(value.text[shown.clone()].to_owned())
                    .with_highlights(within(highlights, &shown));
                let at = Pos {
                    block: id,
                    part: 1,
                    line,
                    byte: start,
                };
                self.text_row(element, at, styled.layout().clone(), cx)
                    .child(styled)
            }
            Row::LiveGap | Row::LiveMeta | Row::LiveCommand(_) => element,
        }
    }

    fn live_row(&self, index: usize, row: Row, height: Pixels, theme: Theme) -> Stateful<Div> {
        let element = div()
            .id(("block-row", index))
            .h(height)
            .w_full()
            .px(px(14.))
            .whitespace_nowrap()
            .overflow_hidden();
        let Some((command, meta)) = &self.history.live else {
            return element;
        };
        match row {
            Row::LiveGap => element
                .px_0()
                .child(div().mt(height / 2.).w_full().h(px(1.)).bg(rgb(theme.line))),
            Row::LiveMeta => element
                .text_size(px(11.))
                .text_color(rgb(theme.muted))
                .child(meta.clone()),
            Row::LiveCommand(line) => {
                element.child(command.lines().nth(line).unwrap_or_default().to_owned())
            }
            _ => element,
        }
    }

    /// `below` is the height of the live grid under the list while a command runs.
    pub(super) fn render_blocks(
        &self,
        line_height: Pixels,
        below: Option<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let sticky_headers = prefs.settings.sticky_headers;
        let family = prefs.settings.font_family.clone();
        let size = prefs.font_size();
        let count = self.history.rows.len();
        // Pin the header of the block whose own header has scrolled above the viewport.
        let offset = self.history.scroll.0.borrow().base_handle.offset().y;
        let first = ((-offset / line_height).max(0.) as usize).min(count.saturating_sub(1));
        let sticky = (sticky_headers && !self.history.sticky_off && offset < px(0.))
            .then(|| self.history.rows.get(first).and_then(|row| row.block()))
            .flatten();
        let list = uniform_list(
            "command-blocks",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| this.block_row(index, line_height, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.history.scroll)
        .w_full()
        .h(line_height * count as f32)
        .max_h_full()
        .min_h_0();
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom(below.unwrap_or_default())
            .occlude()
            .flex()
            .flex_col()
            .justify_end()
            .map(|list| match below {
                // The pane's own background shows through above the live grid.
                Some(_) => list.overflow_hidden(),
                None => list.bg(rgb(theme.terminal.background)).pb(px(8.)).children(
                    crate::background::layer(!self.history.blocks.is_empty(), cx),
                ),
            })
            .id("block-list")
            // The list hides the pane behind it from the mouse, so it takes drops itself.
            .on_drop(cx.listener(Self::drop_external))
            .on_drop(cx.listener(Self::drop_explorer))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let dragging = this.history.selection.is_some_and(|s| s.dragging)
                    && event.pressed_button == Some(MouseButton::Left);
                if !dragging {
                    return;
                }
                let handle = this.history.scroll.0.borrow().base_handle.clone();
                let (bounds, offset) = (handle.bounds(), handle.offset());
                let step = if event.position.y < bounds.top() + line_height {
                    line_height
                } else if event.position.y > bounds.bottom() - line_height {
                    -line_height
                } else {
                    return;
                };
                let lowest = -handle.max_offset().y.abs();
                let y = (offset.y + step).clamp(lowest, px(0.));
                handle.set_offset(point(offset.x, y));
                cx.notify();
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered && this.history.hovered.take().is_some() {
                    cx.notify();
                }
            }))
            .text_color(rgb(theme.terminal.foreground))
            .font_family(family)
            .text_size(size)
            .line_height(line_height)
            .child(list)
            .children(sticky.map(|block| {
                let id = self.history.blocks[block].id;
                let command = self.history.blocks[block]
                    .command
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .px(px(14.))
                    .pb(px(6.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.terminal.background))
                    .child(div().h(line_height).child(self.block_header(block, cx)))
                    .child(div().h(line_height).truncate().child(command))
                    .child(
                        div()
                            .absolute()
                            .bottom(px(-9.))
                            .left_0()
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(
                                icon_button(
                                    "block-jump",
                                    "chevron-up",
                                    "Jump to command start",
                                    theme,
                                )
                                .w(px(28.))
                                .h(px(18.))
                                .border_1()
                                .border_color(rgb(theme.line))
                                .bg(rgb(theme.panel))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.history.select(id);
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
            }))
            .children(self.block_menu(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Not `*`: GPUI's prelude has its own `test`.
    use super::{breaks, row_end};

    #[test]
    fn wraps_by_screen_columns() {
        assert_eq!(breaks("", 4).collect::<Vec<_>>(), [0]);
        assert_eq!(breaks("abcdefghij", 4).collect::<Vec<_>>(), [0, 4, 8]);
        // A wide character never straddles two rows.
        assert_eq!(row_end("abc漢d", 0, 4), 3);
        assert_eq!(breaks("abcd", 0).collect::<Vec<_>>(), [0]);
    }
}
