//! Title bar, tab strip (horizontal or vertical), tab menu, app menu and rename.

mod item;
mod menu;
mod rail;
mod rename;
mod strip;

#[cfg(test)]
mod tests;

use super::{
    CloseTab, OpenAgentDashboard, OpenDatabase, OpenDocker, OpenNetwork, OpenNotes, OpenSsh,
    OpenSystemMonitor, Page, Tab, Workspace,
    panes::{DragPane, PaneTarget},
};
use crate::motion::{Motion, timing};
use crate::prefs::ui_text;
use crate::ui;
use crate::{
    icons::{icon, icon_button, short_home, short_path},
    pane::Pane,
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use rakit_core::i18n::t;
use rakit_core::theme::{ACCENTS, Theme};
use rakit_terminal::AgentStatus;
use std::time::Duration;

pub(super) const TITLE_HEIGHT: f32 = 40.;

#[derive(Clone)]
pub(super) struct DragTab {
    id: u32,
    pinned: bool,
}

/// The label that follows the pointer.
pub(super) struct Ghost(pub SharedString);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        div()
            .px_2()
            .py_1()
            .rounded(px(6.))
            .bg(rgb(theme.raised))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.text))
            .child(self.0.clone())
    }
}

pub(super) struct Rename {
    tab: u32,
    input: Entity<InputState>,
    _events: Subscription,
}

/// An open popup menu and its keyboard highlight.
pub(super) struct Menu {
    /// The tab the menu is for; the app menu has none.
    tab: Option<(u32, Point<Pixels>)>,
    highlight: usize,
    focus: FocusHandle,
}

/// Default width of the expanded vertical tab rail.
pub(super) const RAIL_WIDTH: f32 = 200.;
const RAIL_RANGE: (f32, f32) = (150., 360.);
const RAIL_COLLAPSED: f32 = 44.;
/// A vertical tab has room for a name and where it is.
const RAIL_ROW_HEIGHT: f32 = 40.;

pub(super) fn rail_width(width: f32) -> f32 {
    width.clamp(RAIL_RANGE.0, RAIL_RANGE.1)
}

/// Pinned tabs always lead; the sort keeps the order within each group.
fn lead_with_pinned<T>(tabs: &mut [T], pinned: impl Fn(&T) -> bool) {
    tabs.sort_by_key(|tab| !pinned(tab));
}

fn move_item<T>(items: &mut Vec<T>, from: usize, to: usize) {
    let item = items.remove(from);
    items.insert(to.min(items.len()), item);
}

/// The pane's folder as shown in titles; the server's one over SSH.
pub(super) fn folder_label(pane: &Pane) -> Option<String> {
    let shell = pane.shell_context();
    if pane.in_ssh() {
        shell
            .remote_cwd
            .map(|cwd| short_home(&cwd, &shell.remote_catalog.home))
    } else {
        shell.cwd.map(|cwd| short_path(&cwd))
    }
}

impl Workspace {
    fn cwd_label(&self, tab: &Tab, cx: &App) -> Option<String> {
        folder_label(self.views[&tab.active].pane.read(cx))
    }

    /// The logo of the agent in this tab, the active pane first, and the most urgent status.
    fn tab_agent(&self, tab: &Tab, cx: &App) -> (Option<&'static str>, Option<AgentStatus>) {
        let mut panes = tab.layout.panes();
        panes.sort_by_key(|pane| *pane != tab.active);
        let agents: Vec<_> = panes
            .iter()
            .filter_map(|pane| self.views[pane].pane.read(cx).tab_agent())
            .collect();
        let urgency = |status: &AgentStatus| match status {
            AgentStatus::Blocked => 0,
            AgentStatus::Working => 1,
            AgentStatus::Failed => 2,
            AgentStatus::Done => 3,
            AgentStatus::Cancelled => 4,
        };
        (
            // Agents without a logo keep the usual icon.
            agents
                .iter()
                .map(|(logo, _)| *logo)
                .find(|logo| *logo != "terminal"),
            agents
                .iter()
                .filter_map(|(_, status)| *status)
                .min_by_key(urgency),
        )
    }

    pub(super) fn title(&self, tab: &Tab, cx: &App) -> String {
        tab.name
            .clone()
            .or_else(|| self.cwd_label(tab, cx))
            .or_else(|| {
                self.views[&tab.active]
                    .ssh
                    .as_ref()
                    .filter(|host| !host.label.is_empty())
                    .map(|host| host.label.clone())
            })
            .unwrap_or_else(|| "~".into())
    }

    pub(super) fn index_of(&self, tab: u32) -> Option<usize> {
        self.tabs.iter().position(|item| item.id == tab)
    }

    /// Keep the active tab selected while `change` reorders the list.
    fn reorder(&mut self, change: impl FnOnce(&mut Vec<Tab>)) {
        let active = self.tabs.get(self.active_tab).map(|tab| tab.id);
        change(&mut self.tabs);
        lead_with_pinned(&mut self.tabs, |tab| tab.pinned);
        if let Some(index) = active.and_then(|id| self.index_of(id)) {
            self.active_tab = index;
        }
    }

    fn move_tab(&mut self, from: u32, to: u32, cx: &mut Context<Self>) {
        let (Some(from), Some(to)) = (self.index_of(from), self.index_of(to)) else {
            return;
        };
        if self.tabs[from].pinned != self.tabs[to].pinned {
            return;
        }
        self.reorder(|tabs| move_item(tabs, from, to));
        cx.notify();
    }

    /// The window's title bar: Explorer toggle, tabs, "+" and the app menu.
    pub(super) fn title_bar(&self, vertical: bool, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let explorer = self.explorer_visible;
        let menu_open = self.menu.as_ref().is_some_and(|menu| menu.tab.is_none());
        let terminal = self.page == Page::Terminal;
        let secondary = !terminal;
        let tabs = (terminal && !vertical).then(|| self.tab_list(false, false, cx));
        let plus = (terminal && !vertical).then(|| self.new_tab_button(window, cx).ml(px(2.)));
        div()
            .relative()
            .h(px(TITLE_HEIGHT))
            .when_some(
                theme.title_bar.filter(|&color| color != theme.frame),
                |bar, color| bar.bg(Prefs::get(cx).frame_fill(color)),
            )
            .flex_none()
            .flex()
            .items_center()
            // Full screen and Quake have no traffic lights to clear.
            .pl(px(
                if cfg!(target_os = "linux")
                    || window.is_fullscreen()
                    || crate::quake::is_presented(window)
                {
                    0.
                } else {
                    82.
                },
            ))
            .pr(px(8.))
            .children(terminal.then(|| {
                ui::icon_toggle(
                    "toggle-explorer",
                    if explorer {
                        "panel-left-open"
                    } else {
                        "panel-left"
                    },
                    ui::shortcut_hint(
                        t("Toggle Explorer"),
                        &super::ToggleExplorer,
                        super::TERMINAL_CONTEXT,
                        window,
                        cx,
                    ),
                    explorer,
                    theme,
                )
                .ml(px(ui::GAP))
                .mr(px(8.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| this.toggle_explorer(window, cx)))
            }))
            .children(tabs)
            .children(plus)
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
            .children(secondary.then(|| {
                icon_button("back-to-terminal", "x", "Back to Terminal", theme)
                    .when_some(
                        self.monitor.as_ref().filter(|_| self.page == Page::Monitor),
                        |button, (monitor, _)| button.track_focus(&monitor.read(cx).return_focus),
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.switch_page(Page::Terminal, window, cx);
                    }))
            }))
            .children(terminal.then(|| {
                icon_button(
                    "app-menu",
                    "apps",
                    ui::shortcut_hint(
                        t("Workspace menu"),
                        &super::OpenWorkspaceMenu,
                        super::TERMINAL_CONTEXT,
                        window,
                        cx,
                    ),
                    theme,
                )
                .when(menu_open, |trigger| trigger.bg(rgb(theme.accent_soft)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| this.toggle_app_menu(window, cx)))
            }))
    }
}
