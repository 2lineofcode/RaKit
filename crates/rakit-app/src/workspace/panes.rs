//! Split panes: the layout tree, dividers, pane headers and dragging panes around.

mod docks;
mod drag;
mod frame;
mod layout;
mod split;

#[cfg(test)]
mod preview_tests;
#[cfg(test)]
mod tests;

use super::state::{Anchor, Side};
use super::{Axis, Layout, MAX_PER_TAB, Tab, Workspace};
use crate::prefs::ui_text;
use crate::preview::DraggedFileTab;
use crate::ui;
use crate::ui::{HandleLine, resize_handle};
use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use rakit_core::i18n::t;

#[derive(Clone)]
pub(super) struct DragPane(pub EntityId);

#[derive(Clone, Copy)]
pub(super) struct DragDivider {
    node: DividerId,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum DividerId {
    Terminal(u32),
    File(EntityId, Axis),
}

impl Side {
    fn axis(self) -> Axis {
        match self {
            Self::Left | Self::Right => Axis::Horizontal,
            Self::Up | Self::Down => Axis::Vertical,
        }
    }

    fn before(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }
}

/// What releasing a dragged pane does.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum PaneTarget {
    /// Keep the arrangement shown in the panes.
    Panes,
    Tab(u32),
    /// Open the pane as a tab at this position.
    Insert(usize),
}

pub(super) struct PaneDrag {
    source: EntityId,
    origin: u32,
    /// The origin tab's layout as it will be if released now.
    layout: Layout,
    node: u32,
    /// Another tab shown while the pointer is over it.
    pub(super) preview: Option<u32>,
    placement: Option<(EntityId, Side)>,
    pub(super) target: PaneTarget,
}

/// RaKit's drop zones: the dominant direction from the center, which is dead.
fn drop_side(x: f32, y: f32) -> Option<Side> {
    let horizontal = (x - 0.5).abs() >= (y - 0.5).abs();
    let offset = if horizontal { x - 0.5 } else { y - 0.5 };
    if offset.abs() < 0.18 {
        return None;
    }
    Some(match (horizontal, offset < 0.) {
        (true, true) => Side::Left,
        (true, false) => Side::Right,
        (false, true) => Side::Up,
        (false, false) => Side::Down,
    })
}

impl Workspace {
    fn tab_of(&self, pane: EntityId) -> Option<&Tab> {
        self.tabs
            .iter()
            .find(|tab| tab.layout.panes().contains(&pane))
    }

    /// Make a pane of the shown tab the active one without moving the keyboard.
    fn activate_pane(&mut self, pane: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab)
            && tab.active != pane
            && tab.layout.panes().contains(&pane)
        {
            tab.active = pane;
            self.sync_explorer(window, cx);
            cx.notify();
        }
    }

    /// Arrow keys on a pane's move handle swap it with its neighbor.
    fn swap_pane(&mut self, pane: EntityId, horizontal: bool, forward: bool) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab)
            && !tab.maximized
            && let Some(other) = tab.layout.adjacent(pane, horizontal, forward)
        {
            tab.layout.swap(pane, other);
            tab.active = pane;
        }
    }

    /// The panes of the tab on screen, following a drag in progress.
    pub(super) fn panel(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let drag = self.pane_drag.as_ref();
        let preview = drag
            .and_then(|drag| drag.preview)
            .and_then(|id| self.index_of(id));
        let tab = self.tabs.get(preview.unwrap_or(self.active_tab))?;
        let layout = if tab.maximized {
            Layout::Pane(tab.active)
        } else {
            drag.filter(|drag| drag.origin == tab.id)
                .map_or_else(|| tab.layout.clone(), |drag| drag.layout.clone())
        };
        let group = self.explorer.read(cx).preview.clone();
        let frame = Prefs::get(cx).frame_fill(Prefs::get(cx).theme.frame);
        let expanded = group
            .read(cx)
            .visible(cx)
            .find(|s| s.pane.read(cx).expanded)
            .map(|s| (s.dock.id, s.pane.clone()));
        let panel = if let Some((id, pane)) = expanded {
            let card = ui::card(pane, frame).flex_1().into_any_element();
            self.file_target(Anchor::File(id), card, cx)
        } else {
            let terminals = self.render_layout(&layout, window, cx);
            self.docks(Anchor::Root, terminals, cx)
        };
        Some(self.file_target(Anchor::Root, panel, cx))
    }

    fn render_layout(
        &self,
        layout: &Layout,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (axis, node, ratio, first, second) = match layout {
            Layout::Pane(id) => {
                let at = Anchor::Terminal(self.views[id].id);
                let pane = self.pane_frame(*id, window, cx);
                let pane = self.file_target(at, pane, cx);
                return self.docks(at, pane, cx);
            }
            Layout::Split(axis, node, ratio, first, second) => {
                (*axis, *node, *ratio, first, second)
            }
        };
        let first = self.render_layout(first, window, cx);
        let second = self.render_layout(second, window, cx);
        self.render_split(axis, DividerId::Terminal(node), ratio, first, second, cx)
    }
}
