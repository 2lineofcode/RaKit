//! Which panes of a tab scroll together. Membership lives on each pane, so it
//! ends with the pane.

use super::Workspace;
use gpui::*;

impl Workspace {
    pub(super) fn set_scroll_linked(
        &mut self,
        pane: EntityId,
        linked: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self.views.get(&pane) {
            view.pane
                .update(cx, |pane, cx| pane.set_scroll_linked(linked, cx));
            cx.notify();
        }
    }

    /// Link every pane of the active tab, or unlink them when any is linked.
    pub(super) fn toggle_scroll_sync(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let panes = tab.layout.panes();
        if panes.len() < 2 {
            return;
        }
        let link = !panes
            .iter()
            .any(|id| self.views[id].pane.read(cx).scroll_linked());
        for id in panes {
            self.set_scroll_linked(id, link, cx);
        }
    }

    /// Repeat one linked pane's scrolling in the others of its tab.
    pub(super) fn forward_scroll(&mut self, source: EntityId, rows: f32, cx: &mut Context<Self>) {
        let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| tab.layout.panes().contains(&source))
        else {
            return;
        };
        for id in tab.layout.panes() {
            if id != source
                && let Some(view) = self.views.get(&id)
            {
                view.pane.update(cx, |pane, cx| pane.apply_scroll(rows, cx));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{SplitRight, SyncScroll, test_support};
    use gpui::{ScrollDelta, ScrollEvent, point, px};

    #[gpui::test]
    fn linked_panes_scroll_together_without_typing_and_stay_linked_only_while_open(
        cx: &mut gpui::TestAppContext,
    ) {
        let (harness, view, cx) = test_support::open(cx);
        cx.dispatch_action(SplitRight);
        test_support::idle(&view, cx);
        let panes = view.read_with(cx, |ws, _| ws.active_panes());
        // Histories of different lengths.
        for (pane, lines) in panes.iter().zip([300, 80]) {
            cx.update(|window, cx| {
                pane.update(cx, |pane, cx| {
                    let target = pane.broadcast_target().unwrap();
                    assert!(pane.broadcast_once(
                        &format!("seq {lines}"),
                        target,
                        false,
                        window,
                        cx
                    ));
                })
            });
        }
        test_support::idle(&view, cx);
        test_support::wait(cx, |cx| {
            panes
                .iter()
                .all(|pane| pane.read_with(cx, |pane, _| pane.block_top().1 > px(200.)))
        });
        let tops = |cx: &mut gpui::VisualTestContext| {
            panes
                .iter()
                .map(|pane| pane.read_with(cx, |pane, _| pane.block_top()))
                .collect::<Vec<_>>()
        };
        let wheel = |pane: usize, dy: f32, cx: &mut gpui::VisualTestContext| {
            let position = panes[pane].read_with(cx, |pane, _| pane.output_center());
            cx.simulate_event(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                ..Default::default()
            });
            cx.run_until_parked();
        };
        let start = tops(cx);
        wheel(0, 90., cx);
        let alone = tops(cx);
        assert_eq!(alone[0].0, start[0].0 - px(90.));
        assert_eq!(alone[1], start[1], "panes are not linked yet");

        cx.dispatch_action(SyncScroll);
        cx.run_until_parked();
        wheel(0, 90., cx);
        let together = tops(cx);
        assert_eq!(together[0].0, alone[0].0 - px(90.));
        assert_eq!(
            together[1].0,
            alone[1].0 - px(90.),
            "same direction and distance"
        );
        wheel(1, -40., cx);
        let back = tops(cx);
        assert_eq!(back[1].0, together[1].0 + px(40.));
        assert_eq!(back[0].0, together[0].0 + px(40.), "no echo back and forth");
        // The shorter history stops at its own start while the longer goes on.
        wheel(0, 1500., cx);
        let far = tops(cx);
        assert_eq!(far[1].0, px(0.));
        assert!(far[0].0 > px(0.));
        // Nothing was sent to either shell.
        view.read_with(cx, |ws, cx| {
            for pane in ws.active_panes() {
                assert!(!pane.read(cx).session_busy());
                assert!(pane.read(cx).last_command().is_some());
            }
        });

        // A closed pane leaves nothing behind.
        view.update_in(cx, |ws, window, cx| {
            let tab = ws.tabs[0].id;
            let pane = ws.tabs[0].layout.panes()[1];
            ws.request_close_in(tab, Some(pane), window, cx);
        });
        cx.run_until_parked();
        view.read_with(cx, |ws, cx| {
            assert_eq!(ws.active_panes().len(), 1);
            assert!(!ws.active_panes()[0].read(cx).scroll_linked());
        });
        harness.close(cx);
    }
}
