//! Wrapping, virtual rows and animated folding of command output.

use super::*;

impl BlockList {
    /// Wrap to `cols` columns; true when the rows changed.
    pub(in crate::pane) fn wrap(&mut self, cols: usize) -> bool {
        if cols == self.cols {
            return false;
        }
        self.cols = cols;
        self.rebuild();
        true
    }

    pub(in crate::pane) fn rebuild(&mut self) {
        let cols = self.cols;
        self.row_revision = self.row_revision.wrapping_add(1);
        self.rows.clear();
        self.short.clear();
        let asks = &self.asks;
        let asked = |after: Option<u64>| {
            asks.iter()
                .enumerate()
                .filter(move |(_, ask)| ask.after == after)
                .map(|(index, _)| Row::Ask(index))
        };
        self.rows.extend(asked(None));
        for (index, block) in self.blocks.iter().enumerate() {
            self.rows.push(Row::Gap(index));
            self.rows.push(Row::Meta(index));
            if block.command.is_empty() {
                self.rows.push(Row::Command(index, 0, 0));
            }
            for (line, text) in block.command.lines().enumerate() {
                self.rows
                    .extend(breaks(text, cols).map(|start| Row::Command(index, line, start)));
            }
            let filter = self.filters.get(&block.id).filter(|filter| filter.enabled);
            if filter.is_some() {
                // The bar is 50px, or 86px once a narrow pane wraps it.
                let height = if cols > 0 && cols < 66 { 86. } else { 50. };
                let line = self.line.get().max(px(12.));
                let count = (px(height) / line).ceil() as usize;
                self.rows.extend((0..count).map(|_| Row::Filter(index)));
            }
            let fold = self.fold.filter(|fold| fold.id == block.id);
            if fold.is_some() || !self.collapsed.contains(&block.id) {
                let start = self.rows.len();
                let lines = match filter {
                    Some(filter) => filter.lines(block),
                    None => (0..block.lines.len()).collect(),
                };
                if !lines.is_empty() {
                    self.rows.push(Row::OutputGap(index));
                }
                let mut next = 0;
                for line in lines {
                    if line != next {
                        self.rows.push(Row::FilterGap(index));
                    }
                    next = line + 1;
                    let text = &block.lines[line].text;
                    self.rows
                        .extend(breaks(text, cols).map(|start| Row::Output(index, line, start)));
                }
                if let Some(fold) = fold {
                    // Only what fits on screen moves; the rest is out of sight.
                    let whole = self.rows.len() - start;
                    let moving = match self.seen_rows {
                        0 => whole,
                        seen => whole.min(seen),
                    };
                    let shown = fold.shown() * moving as f32;
                    let keep = shown.ceil() as usize;
                    // Following the newest output, its end is what stays in view.
                    if self.away.get() {
                        self.rows.truncate(start + keep);
                    } else {
                        let gap = usize::from(keep > 0 && whole > keep);
                        self.rows.drain(start + gap..start + gap + whole - keep);
                    }
                    let part = shown.fract();
                    if part > 0. && keep > 0 {
                        self.short.insert(self.rows.len() - 1, part);
                    }
                }
            }
            let followed = index + 1 < self.blocks.len() || self.live.is_some();
            if !followed || asked(Some(block.id)).next().is_some() {
                self.rows.push(Row::Tail(index));
            }
            self.rows.extend(asked(Some(block.id)));
        }
        if let Some((command, _)) = &self.live {
            self.rows.push(Row::LiveGap);
            self.rows.push(Row::LiveMeta);
            self.rows
                .extend((0..command.lines().count()).map(Row::LiveCommand));
            self.rows.push(Row::LiveOutputGap);
        }
    }

    pub(in crate::pane) fn expand(&mut self, id: u64) {
        self.fold = None;
        if self.collapsed.remove(&id) {
            self.rebuild();
        }
    }

    pub(super) fn toggle(&mut self, id: u64, animate: bool) {
        let opening = self.collapsed.remove(&id);
        if !opening {
            self.collapsed.insert(id);
        }
        let turn = self.fold.map_or(0, |fold| fold.turn + 1);
        self.fold = animate.then(|| Fold {
            id,
            opening,
            turn,
            since: std::time::Instant::now(),
        });
        self.rebuild();
    }

    /// Move a folding block on by a frame; true while it is still moving.
    pub(super) fn advance_fold(&mut self) -> bool {
        let Some(fold) = self.fold else {
            return false;
        };
        let moving = fold.since.elapsed() < FOLD;
        if !moving {
            self.fold = None;
        }
        self.rebuild();
        moving
    }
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
pub(super) fn row_end(text: &str, start: usize, cols: usize) -> usize {
    let mut used = 0;
    // No character is wider in columns than it is long in bytes, so most lines
    // are known to fit without being read.
    if cols > 0 && text.len() - start > cols {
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
pub(super) fn breaks(text: &str, cols: usize) -> impl Iterator<Item = usize> {
    std::iter::successors(Some(0), move |&start| {
        let end = row_end(text, start, cols);
        (end < text.len()).then_some(end)
    })
}
