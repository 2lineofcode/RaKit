//! Scroll geometry, anchors and animated jumps in the virtual list.

use super::*;

pub(super) struct BlockScroll {
    pub(super) list: ListState,
    bounds: RefCell<Vec<Pixels>>,
    layout: Cell<Option<(u64, Pixels, bool)>>,
    pending: Cell<Option<(usize, ScrollStrategy)>>,
}

impl Default for BlockScroll {
    fn default() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Bottom, px(180.)),
            bounds: RefCell::new(vec![px(0.)]),
            layout: Cell::default(),
            pending: Cell::default(),
        }
    }
}

impl BlockScroll {
    pub(super) fn sync(
        &self,
        rows: &[Row],
        asks: &[crate::pane::ai::Entry],
        short: &HashMap<usize, f32>,
        revision: u64,
        line: Pixels,
        sticky: bool,
    ) {
        let key = (revision, line, sticky);
        if self.layout.replace(Some(key)) != Some(key) {
            let mut bounds = self.bounds.borrow_mut();
            bounds.clear();
            bounds.push(px(0.));
            let mut y = px(0.);
            bounds.extend(rows.iter().enumerate().map(|(at, row)| {
                let height = match row {
                    Row::Ask(index) => asks
                        .get(*index)
                        .map(|ask| ask.height)
                        .filter(|height| *height > px(0.))
                        .unwrap_or(line * 4.),
                    _ => row.height(line, sticky),
                };
                y += height * short.get(&at).copied().unwrap_or(1.);
                y
            }));
            let count = self.list.item_count();
            if count != rows.len() {
                let anchor = self.list.logical_scroll_top();
                self.list.reset(rows.len());
                self.list.scroll_to(anchor);
            } else {
                self.list.remeasure();
            }
        }
        if let Some((row, strategy)) = self.pending.take() {
            let (start, end) = self.span(row, row);
            let viewport = self.list.viewport_bounds().size.height;
            let top = match strategy {
                ScrollStrategy::Bottom => end - viewport,
                ScrollStrategy::Center => (start + end - viewport) / 2.,
                _ => start,
            };
            self.scroll_to(top);
        }
    }

    pub(super) fn span(&self, start: usize, end: usize) -> (Pixels, Pixels) {
        let bounds = self.bounds.borrow();
        let total = *bounds.last().unwrap_or(&px(0.));
        (
            bounds.get(start).copied().unwrap_or(total),
            bounds.get(end.saturating_add(1)).copied().unwrap_or(total),
        )
    }

    pub(super) fn content_height(&self) -> Pixels {
        self.bounds.borrow().last().copied().unwrap_or_default()
    }

    fn max_top(&self) -> Pixels {
        (self.content_height() - self.list.viewport_bounds().size.height).max(px(0.))
    }

    pub(super) fn top(&self) -> Pixels {
        let offset = self.list.logical_scroll_top();
        (self.span(offset.item_ix, offset.item_ix).0 + offset.offset_in_item).min(self.max_top())
    }

    pub(super) fn row_at(&self, top: Pixels) -> ListOffset {
        let bounds = self.bounds.borrow();
        let item_ix = bounds.partition_point(|&y| y <= top).saturating_sub(1);
        ListOffset {
            item_ix,
            offset_in_item: top - bounds[item_ix],
        }
    }

    pub(super) fn scroll_to(&self, top: Pixels) {
        self.list
            .scroll_to(self.row_at(top.clamp(px(0.), self.max_top())));
    }

    pub(super) fn scroll_to_item(&self, row: usize, strategy: ScrollStrategy) {
        self.pending.set(Some((row, strategy)));
    }

    pub(super) fn scroll_to_bottom(&self) {
        self.pending.set(None);
        self.list.scroll_to_end();
    }

    pub(super) fn at_bottom(&self) -> bool {
        self.top() + self.list.viewport_bounds().size.height + px(1.) >= self.content_height()
    }
}

/// A click on a jump button scrolls there instead of cutting to it.
#[derive(Clone, Copy)]
pub(super) struct Glide {
    /// The block to put at the top, or the bottom of the list.
    pub(super) to: Option<u64>,
    /// Where it started, taken from the first frame.
    from: Option<Pixels>,
    since: std::time::Instant,
}

const GLIDE: std::time::Duration = std::time::Duration::from_millis(280);

impl BlockList {
    /// Keep the newest output in view.
    pub(in crate::pane) fn follow(&self) {
        if !self.away.get() {
            self.scroll.scroll_to_bottom();
        }
    }

    /// Scroll smoothly to a block's first line, or to the bottom.
    pub(super) fn glide(&mut self, to: Option<u64>, still: bool) {
        match (still, to) {
            (true, Some(id)) => self.scroll_to(id),
            (true, None) => self.jump_to_bottom(),
            (false, _) => {
                // Following the output would cut the movement short.
                self.away.set(true);
                self.glide = Some(Glide {
                    to,
                    from: None,
                    since: std::time::Instant::now(),
                });
            }
        }
    }

    /// Move one frame along the glide. Returns whether another is due.
    pub(super) fn advance_glide(&mut self) -> bool {
        let Some(mut glide) = self.glide else {
            return false;
        };
        let row = match glide.to {
            Some(id) => self
                .rows
                .iter()
                .position(|row| matches!(row, Row::Meta(block) if self.blocks[*block].id == id)),
            None => None,
        };
        if glide.to.is_some() && row.is_none() {
            self.glide = None;
            return false;
        }
        let max = self.scroll.max_top();
        let target = row.map_or(max, |row| self.scroll.span(row, row).0.min(max));
        // A long way is mostly skipped, so the glide stays readable.
        let reach = self.scroll.list.viewport_bounds().size.height * 1.5;
        let from = *glide
            .from
            .get_or_insert_with(|| self.scroll.top().clamp(target - reach, target + reach));
        let delta = glide.since.elapsed().as_secs_f32() / GLIDE.as_secs_f32();
        if delta < 1. {
            self.scroll
                .scroll_to(from + (target - from) * ease_out_quint()(delta));
            self.glide = Some(glide);
            return true;
        }
        self.glide = None;
        match row {
            Some(row) => self.scroll.scroll_to_item(row, ScrollStrategy::Top),
            None => self.jump_to_bottom(),
        }
        true
    }

    #[cfg(test)]
    pub(in crate::pane) fn scroll_position(&self) -> (Pixels, Pixels) {
        (self.scroll.top(), self.scroll.max_top())
    }

    #[cfg(test)]
    pub(in crate::pane) fn viewport(&self) -> Bounds<Pixels> {
        self.scroll.list.viewport_bounds()
    }

    /// Move the list as a linked pane moved, stopping at either end.
    pub(in crate::pane) fn scroll_by(&mut self, delta: Pixels) {
        self.glide = None;
        let top = self.scroll.top() + delta;
        if top >= self.scroll.max_top() {
            self.jump_to_bottom();
        } else {
            self.away.set(true);
            self.scroll.scroll_to(top);
        }
    }

    pub(in crate::pane) fn jump_to_bottom(&self) {
        self.away.set(false);
        self.scroll.scroll_to_bottom();
    }

    pub(super) fn at_bottom(&self) -> bool {
        self.scroll.at_bottom()
    }

    /// Put the block's first line at the top.
    pub(super) fn scroll_to(&self, id: u64) {
        let row = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::Meta(block) if self.blocks[*block].id == id));
        if let Some(row) = row {
            self.away.set(true);
            self.scroll.scroll_to_item(row, ScrollStrategy::Top);
        }
    }

    /// Scroll no further than it takes to show the block.
    pub(super) fn reveal(&self, id: u64) {
        let belongs = |row: &Row| row.block().is_some_and(|b| self.blocks[b].id == id);
        let (Some(first), Some(last)) = (
            self.rows.iter().position(belongs),
            self.rows.iter().rposition(belongs),
        ) else {
            return;
        };
        let top = self.scroll.top();
        let height = self.scroll.list.viewport_bounds().size.height;
        let (start, end) = self.scroll.span(first, last);
        if start >= top && end <= top + height {
            return;
        }
        self.away.set(true);
        if start < top || end - start > height {
            self.scroll.scroll_to_item(first, ScrollStrategy::Top);
        } else {
            self.scroll.scroll_to_item(last, ScrollStrategy::Bottom);
        }
    }

    pub(in crate::pane) fn scroll_to_edge(&mut self, end: bool) {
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
            self.away.set(true);
            self.scroll.scroll_to_item(row, strategy);
        }
    }

    /// Put the running command's heading at the top.
    pub(in crate::pane) fn scroll_to_live(&self) {
        let row = self
            .rows
            .iter()
            .position(|row| matches!(row, Row::LiveMeta));
        if let Some(row) = row {
            self.away.set(true);
            self.scroll.scroll_to_item(row, ScrollStrategy::Top);
        }
    }
}
