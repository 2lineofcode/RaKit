//! Zen Mode: the terminals without the application chrome around them.
//!
//! Nothing about the layout or panel settings changes while it is on, so leaving
//! it restores them by rendering them again. Maximize Pane and full screen are
//! independent and keep working.

use super::{TITLE_HEIGHT, ToggleZen, Workspace};
use crate::{prefs::Prefs, ui};
use gpui::{prelude::*, *};
use rakit_core::i18n::t;

/// What had the keyboard when Zen Mode started.
pub(super) struct Zen {
    focus: Option<FocusHandle>,
    pane: Option<EntityId>,
}

impl Workspace {
    fn active_pane_id(&self) -> Option<EntityId> {
        self.tabs.get(self.active_tab).map(|tab| tab.active)
    }

    pub(super) fn toggle_zen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.zen.is_some() {
            return self.leave_zen(window, cx);
        }
        let focus = window.focused(cx);
        // Zen Mode is about the terminals, so a page in front of them closes.
        self.close_dashboard(window, cx);
        self.close_docker(window, cx);
        self.close_monitor(window, cx);
        self.close_network(window, cx);
        self.close_notes(window, cx);
        self.close_database(window, cx);
        self.hide_ssh(window, cx);
        self.menu = None;
        self.zen = Some(Zen {
            focus,
            pane: self.active_pane_id(),
        });
        self.focus_active(window, cx);
        cx.notify();
    }

    pub(super) fn leave_zen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(zen) = self.zen.take() else {
            return;
        };
        // Focus returns where it was, such as the Explorer, unless the user has
        // since moved to another terminal.
        match zen.focus {
            Some(focus) if zen.pane == self.active_pane_id() => focus.focus(window, cx),
            _ => self.focus_active(window, cx),
        }
        cx.notify();
    }

    /// The only chrome of Zen Mode: a place to drag the window and the way out.
    pub(super) fn zen_bar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let hint = ui::shortcut_hint(
            t("Exit Zen Mode"),
            &ToggleZen,
            super::TERMINAL_CONTEXT,
            window,
            cx,
        );
        div()
            .h(px(TITLE_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .px(px(ui::GAP))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .on_mouse_down(MouseButton::Left, |event, window, _| {
                        if event.click_count > 1 {
                            window.titlebar_double_click();
                        } else {
                            window.start_window_move();
                        }
                    }),
            )
            .child(
                ui::button("exit-zen", hint, theme)
                    .debug_selector(|| "exit-zen".into())
                    .tab_index(0)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, cx| this.leave_zen(window, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Maximize, SplitRight, ToggleExplorer, ToggleZen, test_support};

    #[gpui::test]
    fn zen_hides_chrome_and_restores_layout_panels_and_maximization(cx: &mut gpui::TestAppContext) {
        let (harness, view, cx) = test_support::open(cx);
        cx.dispatch_action(SplitRight);
        test_support::idle(&view, cx);
        cx.dispatch_action(ToggleExplorer);
        cx.run_until_parked();
        let state = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |ws, _| {
                (
                    ws.zen.is_some(),
                    ws.explorer_visible,
                    ws.tabs[0].maximized,
                    ws.tabs[0].layout.panes().len(),
                )
            })
        };
        let before = state(cx);
        assert_eq!(before, (false, true, false, 2));

        cx.simulate_keystrokes("cmd-alt-z");
        cx.run_until_parked();
        assert_eq!(state(cx), (true, true, false, 2), "panel settings are kept");
        assert!(cx.debug_bounds("exit-zen").is_some());
        assert!(cx.debug_bounds("explorer-card").is_none());
        // The composer of the active pane takes the keyboard.
        cx.update(|window, cx| {
            let ws = view.read(cx);
            assert!(
                ws.active_panes()[1]
                    .read(cx)
                    .composer_focus(cx)
                    .is_focused(window)
            );
        });
        // Maximize Pane works inside Zen Mode and survives leaving it.
        cx.dispatch_action(Maximize);
        cx.run_until_parked();
        assert_eq!(state(cx), (true, true, true, 2));

        let exit = cx.debug_bounds("exit-zen").unwrap().center();
        cx.simulate_click(exit, Default::default());
        cx.run_until_parked();
        assert_eq!(state(cx), (false, true, true, 2));
        assert!(cx.debug_bounds("exit-zen").is_none());
        assert!(cx.debug_bounds("explorer-card").is_some());

        // Asking for a hidden panel leaves Zen Mode and shows it.
        cx.dispatch_action(ToggleZen);
        cx.run_until_parked();
        cx.dispatch_action(ToggleExplorer);
        cx.run_until_parked();
        assert_eq!(state(cx), (false, true, true, 2));
        harness.close(cx);
    }
}
