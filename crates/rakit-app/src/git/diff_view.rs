//! The side by side diff of Git Changes. Each side holds only its own lines, and curves
//! in the middle connect the blocks that changed.

mod hunks;
mod lines;
mod render;
mod syntax;

#[cfg(test)]
mod tests;

use super::diff_rows::{self, ChangeKind, Row};
use super::{GitPanel, send};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use rakit_core::i18n::{t, tf};
use rakit_core::theme::Theme;
use rakit_terminal::git;
use std::sync::{Arc, atomic::AtomicBool};
use std::{cell::Cell, collections::HashMap, ops::Range, rc::Rc};
pub(super) use syntax::{Syntax, highlight, highlight_plain, styles};

pub(super) const LINE: Pixels = px(20.);
const NUMBER: Pixels = px(46.);
const BRIDGE: Pixels = px(34.);
const RULER: Pixels = px(10.);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Context,
    /// The unchanged lines a patch leaves out.
    Gap,
    Change(ChangeKind),
}

/// A run of lines in scroll order. A side with fewer lines waits for the other.
#[derive(Clone, Copy, Debug)]
struct Segment {
    at: usize,
    start: [usize; 2],
    len: [usize; 2],
    kind: Kind,
}

impl Segment {
    fn height(&self) -> usize {
        self.len[0].max(self.len[1])
    }
}

#[derive(Default)]
pub(super) struct Doc {
    /// Row indexes of the original and the changed side.
    sides: [Vec<usize>; 2],
    segments: Vec<Segment>,
    total: usize,
    labels: HashMap<usize, SharedString>,
    /// The row of each hunk header, in patch order.
    hunks: Vec<usize>,
    /// Where each run of touching changes starts, in scroll lines.
    changes: Vec<usize>,
    added: usize,
    removed: usize,
}

impl Doc {
    /// `whole` says the rows already reach the end of the file.
    pub(super) fn new(rows: &[Row], whole: bool) -> Self {
        let mut doc = Doc::default();
        let mut blocks = diff_rows::blocks(rows).into_iter().peekable();
        let mut hunks = diff_rows::hunks(rows).into_iter().peekable();
        // The first changed-side line after the previous hunk.
        let mut next = 1;
        let mut index = 0;
        while index < rows.len() {
            if let Some((range, kind)) = blocks.next_if(|(range, _)| range.start == index) {
                let old = kind != ChangeKind::Insert;
                let new = kind != ChangeKind::Delete;
                let count = range.len();
                doc.push(
                    Kind::Change(kind),
                    range.clone(),
                    [if old { count } else { 0 }, if new { count } else { 0 }],
                );
                doc.removed += if old { count } else { 0 };
                doc.added += if new { count } else { 0 };
                index = range.end;
                continue;
            }
            match &rows[index] {
                Row::Hunk(text) => {
                    let label = match hunks.next_if(|(row, _)| *row == index) {
                        Some((_, hunk)) => {
                            // A side with no lines names the line before it.
                            let first = hunk.new_start + u32::from(hunk.lines == 0);
                            let skipped = first.saturating_sub(next);
                            let context = text.splitn(3, "@@").nth(2).unwrap_or_default().trim();
                            let mut label = if skipped == 0 {
                                String::new()
                            } else {
                                format!("↕  {}", tf("{0} unchanged lines", &[&skipped.to_string()]))
                            };
                            if first == 1 && context.is_empty() {
                                label.push_str(t("Start of file"));
                            }
                            if !context.is_empty() {
                                if !label.is_empty() {
                                    label.push_str("  ·  ");
                                }
                                label.push_str(context);
                            }
                            label
                        }
                        None => text.clone(),
                    };
                    if text.starts_with("@@ ") {
                        doc.hunks.push(index);
                    }
                    doc.labels.insert(index, label.into());
                    doc.push(Kind::Gap, index..index + 1, [1, 1]);
                }
                Row::Lines(_, new) => {
                    next = new.as_ref().map_or(next, |cell| cell.line + 1);
                    doc.push(Kind::Context, index..index + 1, [1, 1]);
                }
            }
            if let Row::Lines(_, Some(cell)) = &rows[index] {
                next = cell.line + 1;
            }
            index += 1;
        }
        // Git gives three lines after the last change unless the file ends first.
        let trailing = rows
            .iter()
            .rev()
            .take_while(|row| matches!(row, Row::Lines(Some(old), Some(_)) if !old.changed))
            .count();
        if !whole && trailing >= 3 {
            doc.labels.insert(
                rows.len(),
                format!("↕  {}", t("Show the rest of the file")).into(),
            );
            doc.push(Kind::Gap, rows.len()..rows.len() + 1, [1, 1]);
        }
        doc
    }

    fn push(&mut self, kind: Kind, rows: Range<usize>, len: [usize; 2]) {
        for side in 0..2 {
            if len[side] > 0 {
                self.sides[side].extend(rows.clone());
            }
        }
        let height = len[0].max(len[1]);
        let changed = matches!(kind, Kind::Change(_));
        let touches = self
            .segments
            .last()
            .is_some_and(|last| matches!(last.kind, Kind::Change(_)));
        if changed && !touches {
            self.changes.push(self.total);
        }
        match self.segments.last_mut() {
            Some(last) if kind == Kind::Context && last.kind == Kind::Context => {
                last.len = [last.len[0] + len[0], last.len[1] + len[1]];
            }
            _ => self.segments.push(Segment {
                at: self.total,
                start: [self.sides[0].len() - len[0], self.sides[1].len() - len[1]],
                len,
                kind,
            }),
        }
        self.total += height;
    }

    /// The line of `side` that sits at scroll line `at`.
    fn line_at(&self, side: usize, at: f32) -> f32 {
        if at >= self.total as f32 {
            return self.sides[side].len() as f32 + (at - self.total as f32);
        }
        let index = self
            .segments
            .partition_point(|segment| segment.at as f32 <= at)
            .saturating_sub(1);
        self.segments.get(index).map_or(0., |segment| {
            segment.start[side] as f32 + (at - segment.at as f32).min(segment.len[side] as f32)
        })
    }

    /// Each side's pixel offset. They line up a third of the way down the view.
    fn offsets(&self, y: Pixels, height: Pixels) -> [Pixels; 2] {
        let anchor = y.min(height / 3.);
        let at = (y + anchor) / LINE;
        [0, 1].map(|side| (LINE * self.line_at(side, at) - anchor).max(px(0.)))
    }

    /// The scroll position that brings a change a third of the way down.
    fn target(&self, change: usize, height: Pixels) -> Pixels {
        let top = LINE * self.changes[change] as f32;
        if top <= height * (2. / 3.) {
            top / 2.
        } else {
            top - height / 3.
        }
    }

    fn current(&self, y: Pixels, height: Pixels) -> usize {
        let at = (y + y.min(height / 3.) + LINE / 2.) / LINE;
        self.changes
            .partition_point(|start| *start as f32 <= at)
            .saturating_sub(1)
    }
}

fn alpha(color: u32, alpha: u32) -> Rgba {
    rgba((color << 8) | alpha)
}

fn color(kind: Kind, theme: Theme) -> u32 {
    let (edit, addition, removal) = theme.diff_colors();
    match kind {
        Kind::Change(ChangeKind::Edit) => edit,
        Kind::Change(ChangeKind::Insert) => addition,
        Kind::Change(ChangeKind::Delete) => removal,
        Kind::Context | Kind::Gap => theme.muted,
    }
}

struct Frame {
    rows: Arc<Option<Vec<Row>>>,
    doc: Arc<Doc>,
    syntax: Arc<Syntax>,
    places: Vec<(usize, send::Place, bool)>,
    /// What the hunk bars offer: "Stage hunk", "Unstage hunk" or nothing.
    stage: Option<&'static str>,
    offsets: [Pixels; 2],
    height: Pixels,
    x: Pixels,
    advance: Pixels,
    widest: Rc<Cell<Pixels>>,
}

impl GitPanel {
    fn diff_max(&self) -> Pixels {
        (LINE * self.diff.total as f32 - self.diff_height.get()).max(px(0.))
    }

    /// The change on show, counted from 0.
    pub(super) fn diff_position(&self) -> usize {
        self.diff_change
            .unwrap_or_else(|| self.diff.current(self.diff_y, self.diff_height.get()))
    }

    pub(super) fn step_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.diff.changes.is_empty() {
            return;
        }
        let current = self.diff_position();
        let next = if forward {
            (current + 1).min(self.diff.changes.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        self.diff_change = Some(next);
        let to = self
            .diff
            .target(next, self.diff_height.get())
            .min(self.diff_max());
        if cx.reduce_motion() {
            self.diff_y = to;
        } else {
            self.diff_glide = Some((self.diff_y, to, cx.background_executor().now()));
        }
        cx.notify();
    }

    /// Position, added and removed lines of the diff on show.
    pub(super) fn diff_counts(&self) -> (usize, usize, usize) {
        (self.diff.changes.len(), self.diff.added, self.diff.removed)
    }
}
