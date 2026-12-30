//! Block selection, keyboard navigation and bookmarks.

use super::*;

impl BlockList {
    pub(in crate::pane) fn select(&mut self, id: u64) {
        self.pick(id);
        self.scroll_to(id);
    }

    /// Make `id` the only selected block.
    pub(in crate::pane) fn pick(&mut self, id: u64) {
        self.selected = Some(id);
        self.anchor = Some(id);
        self.picked.clear();
        self.picked.insert(id);
    }

    /// A click on a block: Shift takes the range, Cmd adds or removes.
    pub(super) fn click_block(&mut self, id: u64, modifiers: Modifiers) {
        if modifiers.shift {
            self.extend_to(id);
        } else if modifiers.platform {
            if !self.picked.remove(&id) {
                self.picked.insert(id);
            }
            self.anchor = Some(id);
            self.selected = Some(id);
        } else {
            self.pick(id);
        }
    }

    fn extend_to(&mut self, id: u64) {
        let anchor = self.anchor.unwrap_or(id);
        let (from, to) = (anchor.min(id), anchor.max(id));
        self.picked = self
            .blocks
            .iter()
            .map(|block| block.id)
            .filter(|id| (from..=to).contains(id))
            .collect();
        self.anchor = Some(anchor);
        self.selected = Some(id);
    }

    pub(in crate::pane) fn pick_all(&mut self) {
        self.picked = self.blocks.iter().map(|block| block.id).collect();
        self.anchor = self.blocks.first().map(|block| block.id);
        self.selected = self.blocks.last().map(|block| block.id);
    }

    pub(in crate::pane) fn picked(&self) -> &BTreeSet<u64> {
        &self.picked
    }

    pub(in crate::pane) fn deselect(&mut self) {
        self.selected = None;
        self.picked.clear();
    }

    pub(super) fn selection_style(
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

    pub(in crate::pane) fn selected(&self) -> Option<u64> {
        self.selected
    }

    pub(in crate::pane) fn clear_selection(&mut self) {
        self.deselect();
        self.away.set(false);
    }

    /// Cmd+Up: the previous block, starting from the newest.
    pub(in crate::pane) fn select_previous(&mut self) {
        let older = self
            .blocks
            .iter()
            .map(|block| block.id)
            .rfind(|id| self.selected.is_none_or(|selected| *id < selected));
        if let Some(id) = older.or(self.selected) {
            self.pick(id);
            self.reveal(id);
        }
    }

    /// Arrow keys on a block; false once they run past the newest one.
    pub(super) fn arrow(&mut self, up: bool, extend: bool) -> bool {
        let ids = self.blocks.iter().map(|block| block.id);
        let current = self.selected.unwrap_or(u64::MAX);
        let next = if up {
            ids.filter(|id| *id < current).max().or(self.selected)
        } else {
            ids.filter(|id| *id > current).min()
        };
        let Some(id) = next else {
            return false;
        };
        if extend {
            self.extend_to(id);
        } else {
            self.pick(id);
        }
        self.reveal(id);
        true
    }

    pub(in crate::pane) fn bookmarked(&self, id: u64) -> bool {
        self.bookmarks.contains(&id)
    }

    pub(super) fn toggle_bookmark(&mut self, id: u64) {
        if !self.bookmarks.remove(&id) {
            self.bookmarks.insert(id);
        }
    }

    pub(in crate::pane) fn jump_bookmark(&mut self, forward: bool) {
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
}

impl Pane {
    /// Select a block and give the output the keyboard.
    pub(super) fn press_block(
        &mut self,
        id: u64,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.history.click_block(id, modifiers);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// A click on a heading folds the block; on a pinned one it goes to the start.
    pub(super) fn press_heading(&mut self, id: u64, pinned: bool, cx: &mut Context<Self>) {
        if pinned {
            self.history.scroll_to(id);
        } else {
            let animate = !cx.reduce_motion();
            self.history.toggle(id, animate);
        }
        cx.notify();
    }
}
