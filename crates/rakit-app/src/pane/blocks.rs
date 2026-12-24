//! Finished command blocks, drawn over the idle live grid as one virtual list.

use super::Pane;
use crate::prefs::Prefs;
use gpui::{prelude::*, *};
use rakit_terminal::{Block, OutputLine};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Copy)]
enum Row {
    Meta(usize),
    Command(usize, usize),
    Output(usize, usize),
    Gap(usize),
}

impl Row {
    fn block(self) -> usize {
        match self {
            Self::Meta(b) | Self::Command(b, _) | Self::Output(b, _) | Self::Gap(b) => b,
        }
    }
}

#[derive(Default)]
pub(super) struct BlockList {
    pub(super) blocks: Vec<Arc<Block>>,
    revision: u64,
    collapsed: HashSet<u64>,
    rows: Vec<Row>,
    scroll: UniformListScrollHandle,
    found: Option<usize>,
}

impl BlockList {
    pub(super) fn update(&mut self, revision: u64, blocks: impl FnOnce() -> Vec<Arc<Block>>) {
        if revision != self.revision {
            self.revision = revision;
            self.blocks = blocks();
            self.collapsed
                .retain(|id| self.blocks.iter().any(|b| b.id == *id));
            self.found = None;
            self.rebuild();
            self.scroll.scroll_to_bottom();
        }
    }

    fn rebuild(&mut self) {
        self.rows.clear();
        for (index, block) in self.blocks.iter().enumerate() {
            self.rows.push(Row::Meta(index));
            self.rows
                .extend((0..block.command.lines().count()).map(|line| Row::Command(index, line)));
            if !self.collapsed.contains(&block.id) {
                self.rows
                    .extend((0..block.lines.len()).map(|line| Row::Output(index, line)));
            }
            self.rows.push(Row::Gap(index));
        }
    }

    fn toggle(&mut self, id: u64) {
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
        self.found = None;
        self.rebuild();
    }

    pub(super) fn clear_search(&mut self) {
        self.found = None;
    }

    /// Move to the next match; lowercase queries ignore case.
    pub(super) fn find(&mut self, query: &str, backwards: bool) -> bool {
        let fold = !query.chars().any(char::is_uppercase);
        let matches = |text: &str| {
            if fold {
                text.to_lowercase().contains(query)
            } else {
                text.contains(query)
            }
        };
        let count = self.rows.len();
        let start = self
            .found
            .unwrap_or(if backwards { count } else { count - 1 });
        let next = (1..=count)
            .map(|step| {
                if backwards {
                    (start + count - step) % count
                } else {
                    (start + step) % count
                }
            })
            .find(|&index| match self.rows[index] {
                Row::Command(b, l) => self.blocks[b].command.lines().nth(l).is_some_and(matches),
                Row::Output(b, l) => matches(&self.blocks[b].lines[l].text),
                _ => false,
            });
        self.found = next;
        if let Some(index) = next {
            self.scroll.scroll_to_item(index, ScrollStrategy::Center);
        }
        next.is_some()
    }
}

fn status(block: &Block) -> String {
    let time = block
        .seconds
        .map_or_else(String::new, |s| format!(" · {s:.2}s"));
    match block.exit_status {
        Some(0) => format!("✓{time}"),
        Some(code) => format!("✕ {code}{time}"),
        None if block.seconds.is_some() => format!("Unknown{time}"),
        None => "Shell output".into(),
    }
}

fn output_text(line: &OutputLine) -> StyledText {
    let highlights = line.spans.iter().map(|span| {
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
    StyledText::new(line.text.clone()).with_highlights(highlights.collect::<Vec<_>>())
}

impl Pane {
    fn block_header(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let block = self.history.blocks[index].clone();
        let id = block.id;
        let failed = block.exit_status.is_some_and(|code| code != 0);
        let chevron = if self.history.collapsed.contains(&id) {
            "▸ "
        } else {
            "▾ "
        };
        let meta = match &block.cwd {
            Some(cwd) => format!("{chevron}{cwd} · {}", status(&block)),
            None => format!("{chevron}{}", status(&block)),
        };
        let action = |name: &'static str, label: &'static str| {
            div()
                .id((name, id as usize))
                .flex_none()
                .cursor_pointer()
                .px(px(5.))
                .rounded(px(4.))
                .hover(move |item| item.bg(rgb(theme.raised)))
                .child(label)
        };
        let command: SharedString = block.command.clone().into();
        let copy = command.clone();
        let output = block.clone();
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(11.))
            .text_color(rgb(if failed { theme.warning } else { theme.muted }))
            .child(
                div()
                    .id(("block-fold", id as usize))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .child(meta)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.toggle(id);
                        cx.notify();
                    })),
            )
            .when(!command.is_empty(), |row| {
                row.child(
                    action("block-copy-command", "Copy").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()))
                    }),
                )
                .child(action("block-reuse", "Reuse").on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.composer.update(cx, |editor, cx| {
                            editor.replace_all(command.clone(), window, cx)
                        });
                        this.composer_focus(cx).focus(window, cx);
                    },
                )))
            })
            .child(
                action("block-copy-output", "Copy output").on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(output.output()))
                }),
            )
    }

    fn block_row(&self, index: usize, height: Pixels, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let row = div()
            .h(height)
            .w_full()
            .px(px(8.))
            .whitespace_nowrap()
            .overflow_hidden()
            .when(self.history.found == Some(index), |row| {
                row.bg(rgb(theme.accent_soft))
            });
        match self.history.rows[index] {
            Row::Meta(block) => row
                .border_t_1()
                .border_color(rgb(theme.line))
                .child(self.block_header(block, cx)),
            Row::Command(block, line) => row.font_weight(FontWeight::BOLD).child(
                self.history.blocks[block]
                    .command
                    .lines()
                    .nth(line)
                    .unwrap_or_default()
                    .to_owned(),
            ),
            Row::Output(block, line) => {
                row.child(output_text(&self.history.blocks[block].lines[line]))
            }
            Row::Gap(_) => row,
        }
    }

    pub(super) fn render_blocks(&self, line_height: Pixels, cx: &mut Context<Self>) -> AnyElement {
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let sticky_headers = prefs.settings.sticky_headers;
        let family = prefs.settings.font_family.clone();
        let size = prefs.font_size();
        let count = self.history.rows.len();
        // Pin the header of the block whose own header has scrolled above the viewport.
        let offset = self.history.scroll.0.borrow().base_handle.offset().y;
        let first = ((-offset / line_height).max(0.) as usize).min(count.saturating_sub(1));
        let sticky = (sticky_headers && offset < px(0.))
            .then(|| self.history.rows.get(first).map(|row| row.block()))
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
            .size_full()
            .occlude()
            .flex()
            .flex_col()
            .justify_end()
            .bg(rgb(theme.terminal.background))
            .text_color(rgb(theme.terminal.foreground))
            .font_family(family)
            .text_size(size)
            .line_height(line_height)
            .child(list)
            .children(sticky.map(|block| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(line_height)
                    .px(px(8.))
                    .bg(rgb(theme.frame))
                    .child(self.block_header(block, cx))
            }))
            .into_any_element()
    }
}
