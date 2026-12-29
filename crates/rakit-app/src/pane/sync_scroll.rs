//! Scrolling several panes of a tab together. Only what is on screen moves:
//! nothing is written to any PTY. A pane reports the user's own wheel and
//! trackpad movement, never a movement applied to it, so there is no echo.

use super::Pane;
use gpui::{prelude::*, *};

/// The user scrolled by this many rows; positive goes towards older output.
pub struct Scrolled(pub f32);

impl EventEmitter<Scrolled> for Pane {}

impl Pane {
    /// Whether this pane's scrolling is RaKit's to move. A full-screen program,
    /// or one that tracks the mouse, owns the wheel.
    pub(crate) fn can_sync_scroll(&self) -> bool {
        !self.terminal.alternate_screen() && !self.terminal.mouse_tracking()
    }

    pub(crate) fn scroll_linked(&self) -> bool {
        self.scroll_linked
    }

    pub(crate) fn set_scroll_linked(&mut self, linked: bool, cx: &mut Context<Self>) {
        if self.scroll_linked != linked {
            self.scroll_linked = linked;
            self.synced_remainder = 0.;
            cx.notify();
        }
    }

    /// Report a movement of the wheel to the rest of the group.
    pub(super) fn report_scroll(&mut self, rows: f32, cx: &mut Context<Self>) {
        if self.scroll_linked && rows != 0. && self.can_sync_scroll() {
            cx.emit(Scrolled(rows));
        }
    }

    /// Wheel over the finished blocks, which the block list moves itself.
    pub(super) fn blocks_wheel(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        // GPUI's list moves a wheel notch by 20 px lines, not by terminal rows.
        // Report the distance it really moves so the other panes keep up.
        let rows = event.delta.pixel_delta(px(20.)).y / self.line;
        self.report_scroll(rows, cx);
    }

    /// Move by another pane's movement. A shorter history stops at its own end.
    pub(crate) fn apply_scroll(&mut self, rows: f32, cx: &mut Context<Self>) {
        if !self.scroll_linked || !self.can_sync_scroll() {
            return;
        }
        if self.showing_blocks() {
            self.history.scroll_by(-self.line * rows);
        } else {
            self.synced_remainder += rows;
            let whole = self.synced_remainder.trunc();
            if whole != 0. {
                self.synced_remainder -= whole;
                self.terminal.scroll_lines(whole as i32);
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
impl Pane {
    /// The block list's offset from its start, and how far it can go.
    pub(crate) fn block_top(&self) -> (Pixels, Pixels) {
        self.history.scroll_position()
    }

    pub(crate) fn output_center(&self) -> Point<Pixels> {
        self.history.viewport().center()
    }
}
