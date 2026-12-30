//! Finished command output, moved out of the live grid when the shell prompt returns.

use super::{Colors, colors::color};
use alacritty_terminal::{
    event::EventListener,
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{Term, TermMode, cell::Flags},
    vte::ansi::{Color, NamedColor},
};
use std::{collections::VecDeque, ops::Range, sync::Arc};

const MAX_BLOCKS: usize = 40;
const MAX_LINES: usize = 2_000;
const MAX_BLOCK_BYTES: usize = 250_000;
const MAX_PANE_BYTES: usize = 1_000_000;
const MAX_SPANS: usize = 5_000;

#[derive(Clone)]
pub struct Span {
    pub range: Range<usize>,
    pub fg: Option<u32>,
    pub bg: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub dim: bool,
}

#[derive(Clone, Default)]
pub struct OutputLine {
    pub text: String,
    pub spans: Vec<Span>,
    /// Continues on the next line because of a soft wrap.
    pub wrapped: bool,
}

#[derive(Clone)]
pub struct Block {
    pub id: u64,
    /// Empty for output that was not submitted from the composer.
    pub command: String,
    pub cwd: Option<String>,
    pub remote_session: u64,
    pub exit_status: Option<u8>,
    pub seconds: Option<f64>,
    pub lines: Vec<OutputLine>,
}

impl Block {
    pub fn output(&self) -> String {
        let mut text = String::new();
        for (index, line) in self.lines.iter().enumerate() {
            text.push_str(&line.text);
            if !line.wrapped && index + 1 < self.lines.len() {
                text.push('\n');
            }
        }
        text
    }

    fn bytes(&self) -> usize {
        self.lines.iter().map(|line| line.text.len()).sum()
    }
}

#[derive(Clone, Default)]
pub(crate) struct Blocks {
    list: VecDeque<Arc<Block>>,
    next: u64,
    pub(crate) revision: u64,
}

impl Blocks {
    pub(crate) fn next_id(&self) -> u64 {
        self.next + 1
    }

    pub(crate) fn push(&mut self, mut block: Block) {
        self.next = self.next_id();
        block.id = self.next;
        self.list.push_back(Arc::new(block));
        let mut bytes: usize = self.list.iter().map(|b| b.bytes()).sum();
        while self.list.len() > MAX_BLOCKS || (bytes > MAX_PANE_BYTES && self.list.len() > 1) {
            bytes -= self.list.pop_front().map_or(0, |b| b.bytes());
        }
        self.revision += 1;
    }

    /// Exit status is only known after the prompt frame has been decoded.
    pub(crate) fn finish(&mut self, exit_status: Option<u8>) {
        if let Some(block) = self.list.back_mut().map(Arc::make_mut)
            && block.seconds.is_some()
            && block.exit_status.is_none()
        {
            block.exit_status = exit_status;
            self.revision += 1;
        }
    }

    pub(crate) fn clear(&mut self) {
        self.list.clear();
        self.revision += 1;
    }

    pub(crate) fn snapshot(&self) -> Vec<Arc<Block>> {
        self.list.iter().cloned().collect()
    }
}

/// Copy the primary screen and its history, keeping the newest output within the block limits.
pub(crate) fn capture<T: EventListener>(term: &mut Term<T>, palette: &Colors) -> Vec<OutputLine> {
    if term.mode().contains(TermMode::ALT_SCREEN) {
        return Vec::new();
    }
    let columns = term.columns();
    let first = term.topmost_line().0;
    let end = term.screen_lines() as i32;
    let mut lines = Vec::new();
    let mut bytes = 0;
    for line in (first..end).rev() {
        if lines.len() >= MAX_LINES || bytes >= MAX_BLOCK_BYTES {
            break;
        }
        let mut output = OutputLine {
            wrapped: term.grid()[Point::new(Line(line), Column(columns - 1))]
                .flags
                .contains(Flags::WRAPLINE),
            ..OutputLine::default()
        };
        // Length of the text that is visible, so trailing blank cells can be dropped.
        let mut used = 0;
        for column in 0..columns {
            let cell = &term.grid()[Line(line)][Column(column)];
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let start = output.text.len();
            if cell.flags.contains(Flags::HIDDEN) || cell.c == '\t' {
                output.text.push(' ');
            } else {
                output.text.push(cell.c);
                output.text.extend(cell.zerowidth().into_iter().flatten());
            }
            let explicit = |value: Color| match value {
                Color::Named(NamedColor::Foreground | NamedColor::Background) => None,
                value => Some(color(value, term.colors(), palette)),
            };
            let (mut fg, mut bg) = (explicit(cell.fg), explicit(cell.bg));
            if cell.flags.contains(Flags::INVERSE) {
                (fg, bg) = (
                    Some(bg.unwrap_or(palette.background)),
                    Some(fg.unwrap_or(palette.foreground)),
                );
            }
            let bold = cell.flags.contains(Flags::BOLD);
            let italic = cell.flags.contains(Flags::ITALIC);
            if cell.c != ' ' || bg.is_some() || output.wrapped {
                used = output.text.len();
            }
            let underline = cell.flags.intersects(Flags::ALL_UNDERLINES);
            let dim = cell.flags.contains(Flags::DIM);
            if fg.is_none() && bg.is_none() && !bold && !italic && !underline && !dim {
                continue;
            }
            let full = output.spans.len() >= MAX_SPANS;
            match output.spans.last_mut() {
                Some(span)
                    if span.range.end == start
                        && (span.fg, span.bg, span.bold, span.italic) == (fg, bg, bold, italic)
                        && (span.underline, span.dim) == (underline, dim) =>
                {
                    span.range.end = output.text.len();
                }
                _ if !full => output.spans.push(Span {
                    range: start..output.text.len(),
                    fg,
                    bg,
                    bold,
                    italic,
                    underline,
                    dim,
                }),
                _ => {}
            }
        }
        output.text.truncate(used);
        output.spans.retain_mut(|span| {
            span.range.end = span.range.end.min(used);
            span.range.start < span.range.end
        });
        if lines.is_empty() && output.text.is_empty() {
            continue;
        }
        bytes += output.text.len() + 1;
        lines.push(output);
    }
    term.grid_mut().release_cached_rows(first, end);
    lines.reverse();
    joined(lines)
}

/// Undo the grid's soft wraps, so the view can wrap at its own width.
fn joined(lines: Vec<OutputLine>) -> Vec<OutputLine> {
    let mut joined: Vec<OutputLine> = Vec::with_capacity(lines.len());
    for mut line in lines {
        match joined.last_mut() {
            Some(last) if last.wrapped => {
                let offset = last.text.len();
                last.text.push_str(&line.text);
                last.spans.extend(line.spans.drain(..).map(|mut span| {
                    span.range.start += offset;
                    span.range.end += offset;
                    span
                }));
                last.wrapped = line.wrapped;
            }
            _ => joined.push(line),
        }
    }
    joined
}

/// Empty the primary screen and history while keeping terminal modes.
pub(crate) fn reset<T: EventListener>(term: &mut Term<T>) {
    if term.mode().contains(TermMode::ALT_SCREEN) {
        return;
    }
    let grid = term.grid_mut();
    grid.reset_region(..);
    grid.clear_history();
    grid.cursor.point = Point::new(Line(0), Column(0));
    grid.cursor.input_needs_wrap = false;
    term.selection = None;
}

#[cfg(test)]
mod tests {
    use super::{OutputLine, Span, joined};

    #[test]
    fn soft_wraps_become_one_line() {
        let row = |text: &str, wrapped| OutputLine {
            text: text.into(),
            spans: vec![Span {
                range: 0..1,
                fg: None,
                bg: None,
                bold: true,
                italic: false,
                underline: false,
                dim: false,
            }],
            wrapped,
        };
        let lines = joined(vec![row("ab", true), row("cd", false), row("ef", false)]);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "abcd");
        assert_eq!(lines[0].spans[1].range, 2..3);
    }

    #[test]
    fn long_logical_lines_keep_offsets_across_the_old_size_limit() {
        let text = "a".repeat(8_191) + "日";
        let split = text.len();
        let lines = joined(vec![
            OutputLine {
                text,
                wrapped: true,
                ..OutputLine::default()
            },
            OutputLine {
                text: "本".into(),
                spans: vec![Span {
                    range: 0..3,
                    fg: Some(0x12_34_56),
                    bg: None,
                    bold: false,
                    italic: false,
                    underline: false,
                    dim: false,
                }],
                ..OutputLine::default()
            },
        ]);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].text.ends_with("日本"));
        assert_eq!(lines[0].spans[0].range, split..split + 3);
        assert!(!lines[0].wrapped);
    }
}
