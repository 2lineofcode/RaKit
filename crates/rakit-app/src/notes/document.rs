//! What Live Preview shows for a Markdown note, and the Markdown editing
//! commands, ported from RaKit's `livePreview.ts` and `editorMenu.ts` (3cab6227).

mod formatting;
mod lines;
mod parse;
#[cfg(test)]
mod tests;

pub use formatting::{Action, apply};
pub use lines::{blank_line, delete_lines, delete_markup, indent, move_lines, newline, renumber};
use std::ops::Range;

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    /// Markdown punctuation that stays visible while its line is edited.
    pub syntax: bool,
    /// Image alt text and list numbers are dimmed.
    pub muted: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Replace {
    Hidden,
    Bullet,
    Task(bool),
}

/// A source range that a preview line shows differently.
#[derive(Clone, PartialEq, Debug)]
pub struct Cut {
    pub range: Range<usize>,
    pub with: Replace,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BlockKind {
    Table,
    /// Shown rendered until the cursor enters it.
    Rendered,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Block {
    pub range: Range<usize>,
    pub kind: BlockKind,
}

#[derive(Default)]
pub struct Document {
    spans: Vec<(Range<usize>, Style)>,
    /// Punctuation with the line range that reveals it again.
    marks: Vec<(Range<usize>, Range<usize>, Replace)>,
    max_inline_len: usize,
    pub blocks: Vec<Block>,
    pub wiki: Vec<Range<usize>>,
    pub shells: Vec<(usize, String)>,
    headings: Vec<(Range<usize>, u8)>,
    quotes: Vec<Range<usize>>,
    code: Vec<Range<usize>>,
    rules: Vec<Range<usize>>,
}

#[derive(Default, PartialEq, Debug)]
pub struct Line {
    pub heading: u8,
    pub quote: bool,
    pub code: bool,
    pub rule: bool,
}

pub fn parse_options() -> markdown::ParseOptions {
    let mut options = markdown::ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    options
}

pub fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |end| end + 1)
}

pub fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |end| at + end)
}

fn intersects(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start <= b.end && a.end >= b.start
}

impl Document {
    /// Every heading with its first line's range and level.
    pub fn headings(&self) -> &[(Range<usize>, u8)] {
        &self.headings
    }

    /// The blocks drawn as widgets: tables always, the others while the
    /// selection is elsewhere.
    pub fn widgets<'a>(
        &'a self,
        selection: &'a Range<usize>,
    ) -> impl Iterator<Item = &'a Block> + 'a {
        self.blocks.iter().filter(move |block| {
            block.kind == BlockKind::Table || !intersects(&block.range, selection)
        })
    }

    pub fn line(&self, line: &Range<usize>) -> Line {
        let within = |ranges: &[Range<usize>]| {
            ranges
                .iter()
                .any(|range| range.start <= line.start && line.end <= range.end)
        };
        Line {
            heading: self
                .headings
                .iter()
                .find(|(range, _)| range.start <= line.start && line.end <= range.end)
                .map_or(0, |(_, depth)| *depth),
            quote: within(&self.quotes),
            code: within(&self.code),
            rule: within(&self.rules),
        }
    }

    /// Styled runs and replacements for one source line. In preview, lines the
    /// selection touches show their punctuation.
    pub fn runs(
        &self,
        line: &Range<usize>,
        selection: Option<&Range<usize>>,
    ) -> (Vec<(Range<usize>, Style)>, Vec<Cut>) {
        let mut cuts = Vec::new();
        let mut syntax = Vec::new();
        // Nested styles can start on earlier lines and end in a different order.
        let earliest = line.start.saturating_sub(self.max_inline_len);
        let marks = &self.marks[self.marks.partition_point(|(r, _, _)| r.start < earliest)
            ..self.marks.partition_point(|(r, _, _)| r.start < line.end)];
        let spans = &self.spans[self.spans.partition_point(|(r, _)| r.start < earliest)
            ..self.spans.partition_point(|(r, _)| r.start < line.end)];
        for (range, reveal, with) in marks {
            if range.end <= line.start || range.start >= line.end {
                continue;
            }
            let range = range.start.max(line.start)..range.end.min(line.end);
            match selection {
                Some(selection) if !intersects(reveal, selection) => {
                    cuts.push(Cut { range, with: *with })
                }
                _ => syntax.push(range),
            }
        }
        cuts.sort_by_key(|cut| cut.range.start);
        cuts.dedup_by(|next, previous| next.range.start < previous.range.end);
        let mut edges = vec![line.start, line.end];
        for range in spans.iter().map(|(range, _)| range).chain(&syntax) {
            for edge in [range.start, range.end] {
                if edge > line.start && edge < line.end {
                    edges.push(edge);
                }
            }
        }
        edges.sort_unstable();
        edges.dedup();
        let runs = edges
            .windows(2)
            .map(|pair| {
                let covers = |range: &Range<usize>| range.start <= pair[0] && pair[1] <= range.end;
                let mut style = Style {
                    syntax: syntax.iter().any(covers),
                    ..Style::default()
                };
                for (_, span) in spans.iter().filter(|(range, _)| covers(range)) {
                    style.bold |= span.bold;
                    style.italic |= span.italic;
                    style.strike |= span.strike;
                    style.code |= span.code;
                    style.link |= span.link;
                    style.muted |= span.muted;
                }
                (pair[0]..pair[1], style)
            })
            .collect();
        (runs, cuts)
    }
}

/// Replace `range` with `insert`, then select `select`.
#[derive(Debug, PartialEq)]
pub struct Edit {
    pub range: Range<usize>,
    pub insert: String,
    pub select: Range<usize>,
}

/// Fence each selected command separately, including commands that contain Markdown.
pub fn runbook(commands: &[String]) -> Option<String> {
    let mut body = String::new();
    for command in commands {
        if !rakit_core::history::storable(command) {
            return None;
        }
        let longest = command
            .split(|ch| ch != '`')
            .map(str::len)
            .max()
            .unwrap_or_default();
        let fence = "`".repeat((longest + 1).max(3));
        body.push_str(&format!("{fence}sh\n{command}\n{fence}\n\n"));
        if body.len() > 65536 {
            return None;
        }
    }
    (!body.is_empty()).then_some(body)
}
