//! Mouse selection and links in the finished blocks, as RaKit's output behaves.

mod paths;
mod pointer;
#[cfg(test)]
mod tests;
mod tokens;

use super::Pane;
use gpui::{prelude::*, *};
use rakit_terminal::Block;
use std::{ops::Range, path::PathBuf, sync::Arc};
pub(super) use tokens::{double_click, links};

/// A byte in a block. The command precedes the output; ids grow with time, so the
/// derived order is reading order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Pos {
    pub block: u64,
    /// 0 for the command, 1 for the output.
    pub part: u8,
    pub line: usize,
    pub byte: usize,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Selection {
    anchor: Pos,
    head: Pos,
    pub dragging: bool,
}

impl Selection {
    pub(super) fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    fn ends(&self) -> (Pos, Pos) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// The selected bytes of one line of `len` bytes.
    pub(super) fn range(
        &self,
        block: u64,
        part: u8,
        line: usize,
        len: usize,
    ) -> Option<Range<usize>> {
        let (from, to) = self.ends();
        let here = |byte| Pos {
            block,
            part,
            line,
            byte,
        };
        if to <= here(0) || from >= here(len) {
            return None;
        }
        let start = if from > here(0) { from.byte } else { 0 };
        let end = if to < here(len) { to.byte } else { len };
        (start < end).then_some(start..end)
    }
}

/// A file or folder that a word of the output named.
#[derive(Clone)]
pub(super) struct Found {
    pub path: PathBuf,
    pub folder: bool,
    /// The SSH connection that has it; zero is this Mac.
    pub session: u64,
}

fn line_text(block: &Block, part: u8, line: usize) -> &str {
    if part == 0 {
        block.command.lines().nth(line).unwrap_or_default()
    } else {
        block.lines.get(line).map_or("", |line| line.text.as_str())
    }
}

/// The selected text; soft wrapped rows are joined back together.
fn copied(
    blocks: &[Arc<Block>],
    selection: &Selection,
    visible: impl Fn(&Block) -> Vec<usize>,
) -> String {
    let mut text = String::new();
    let mut joined = true;
    for block in blocks {
        let command = (0..block.command.lines().count()).map(|line| (0, line));
        let output = visible(block).into_iter().map(|line| (1, line));
        for (part, line) in command.chain(output) {
            let value = line_text(block, part, line);
            // An empty line has no bytes but still ends a line.
            let range = match selection.range(block.id, part, line, value.len()) {
                Some(range) => range,
                None => {
                    let (from, to) = selection.ends();
                    let here = Pos {
                        block: block.id,
                        part,
                        line,
                        byte: 0,
                    };
                    if !value.is_empty() || here <= from || here >= to {
                        continue;
                    }
                    0..0
                }
            };
            if !joined {
                text.push('\n');
            }
            text.push_str(value.get(range).unwrap_or_default());
            joined = part == 1 && block.lines.get(line).is_some_and(|line| line.wrapped);
        }
    }
    text
}

impl Pane {
    pub(super) fn selected_text(&self) -> Option<String> {
        let selection = self.history.selection.filter(|s| !s.is_empty())?;
        let text = copied(&self.history.blocks, &selection, |block| {
            self.history.visible_lines(block)
        });
        (!text.is_empty()).then_some(text)
    }

    /// Copy the block selection; false when there is none.
    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selected_text() else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    pub(super) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.history.selection.take().is_some() {
            cx.notify();
        }
    }

    /// Select every block, as Cmd+A on the output does.
    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        self.history.selection = None;
        self.history.pick_all();
        cx.notify();
    }
}
