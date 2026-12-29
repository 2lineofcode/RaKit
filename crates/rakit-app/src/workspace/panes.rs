//! Split panes: the layout tree, dividers, pane headers and dragging panes around.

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

/// A divider drag shows no label.
struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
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

impl Layout {
    fn swap(&mut self, a: EntityId, b: EntityId) {
        match self {
            Self::Pane(id) if *id == a => *id = b,
            Self::Pane(id) if *id == b => *id = a,
            Self::Pane(_) => {}
            Self::Split(.., first, second) => {
                first.swap(a, b);
                second.swap(a, b);
            }
        }
    }

    fn beside(&self, axis: Axis, left: EntityId, right: EntityId) -> bool {
        let Self::Split(own, .., first, second) = self else {
            return false;
        };
        (*own == axis
            && matches!(**first, Self::Pane(id) if id == left)
            && matches!(**second, Self::Pane(id) if id == right))
            || first.beside(axis, left, right)
            || second.beside(axis, left, right)
    }

    /// Put `source` on one side of `target`; both are already in this tree.
    fn move_pane(&mut self, source: EntityId, target: EntityId, side: Side, node: u32) {
        let panes = self.panes();
        if source == target || !panes.contains(&source) || !panes.contains(&target) {
            return;
        }
        let (left, right) = if side.before() {
            (source, target)
        } else {
            (target, source)
        };
        if self.beside(side.axis(), left, right) {
            return;
        }
        if let Some(mut next) = self.remove(&[source]) {
            next.place(target, source, side.before(), side.axis(), node);
            *self = next;
        }
    }

    /// The closest pane in one direction that shares an edge span with `source`.
    pub(super) fn adjacent(
        &self,
        source: EntityId,
        horizontal: bool,
        forward: bool,
    ) -> Option<EntityId> {
        let mut panes = Vec::new();
        self.geometry(Bounds::new(point(0., 0.), size(1., 1.)), &mut panes);
        let project = |r: Bounds<f32>| {
            if horizontal {
                (r.origin.x, r.size.width, r.origin.y, r.size.height)
            } else {
                (r.origin.y, r.size.height, r.origin.x, r.size.width)
            }
        };
        let (_, current) = panes.iter().find(|(id, _)| *id == source)?;
        let (origin, span, cross, cross_span) = project(*current);
        panes
            .into_iter()
            .filter_map(|(id, rect)| {
                if id == source {
                    return None;
                }
                let (candidate, length, side, side_length) = project(rect);
                let gap = if forward {
                    candidate - origin - span
                } else {
                    origin - candidate - length
                };
                let overlap = (side + side_length).min(cross + cross_span) - side.max(cross);
                (gap >= -1e-6 && overlap > 1e-6).then_some((
                    id,
                    gap,
                    (side + side_length / 2. - cross - cross_span / 2.).abs(),
                ))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)))
            .map(|(id, _, _)| id)
    }

    fn geometry(&self, rect: Bounds<f32>, panes: &mut Vec<(EntityId, Bounds<f32>)>) {
        match self {
            Self::Pane(id) => panes.push((*id, rect)),
            Self::Split(axis, _, ratio, first, second) => {
                let (mut a, mut b) = (rect, rect);
                match axis {
                    Axis::Horizontal => {
                        a.size.width *= *ratio;
                        b.size.width -= a.size.width;
                        b.origin.x += a.size.width;
                    }
                    Axis::Vertical => {
                        a.size.height *= *ratio;
                        b.size.height -= a.size.height;
                        b.origin.y += a.size.height;
                    }
                }
                first.geometry(a, panes);
                second.geometry(b, panes);
            }
        }
    }

    fn ratio_mut(&mut self, node: u32) -> Option<&mut f32> {
        match self {
            Self::Pane(_) => None,
            Self::Split(_, id, ratio, first, second) => {
                if *id == node {
                    Some(ratio)
                } else {
                    first.ratio_mut(node).or_else(|| second.ratio_mut(node))
                }
            }
        }
    }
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

    /// Start tracking on the first move, and forget the last drop target on each.
    pub(super) fn pane_dragged(&mut self, source: EntityId) {
        if self.pane_drag.as_ref().is_none_or(|d| d.source != source) {
            let Some((origin, layout)) =
                self.tab_of(source).map(|tab| (tab.id, tab.layout.clone()))
            else {
                return;
            };
            let node = self.id();
            self.pane_drag = Some(PaneDrag {
                source,
                origin,
                layout,
                node,
                preview: None,
                placement: None,
                target: PaneTarget::Panes,
            });
        }
        if let Some(drag) = &mut self.pane_drag {
            drag.target = PaneTarget::Panes;
            drag.placement = None;
        }
    }

    /// The pointer is over a tab: its edges insert a new tab, its middle merges.
    pub(super) fn pane_over_tab(&mut self, tab: u32, offset: f32) {
        let Some(index) = self.index_of(tab) else {
            return;
        };
        let room = self.tabs[index].layout.panes().len() < MAX_PER_TAB;
        let Some(drag) = &mut self.pane_drag else {
            return;
        };
        drag.target = if offset < 0.25 {
            PaneTarget::Insert(index)
        } else if offset >= 0.75 {
            PaneTarget::Insert(index + 1)
        } else {
            PaneTarget::Tab(tab)
        };
        drag.preview =
            (drag.target == PaneTarget::Tab(tab) && tab != drag.origin && room).then_some(tab);
    }

    pub(super) fn pane_over_end(&mut self) {
        let end = self.tabs.len();
        if let Some(drag) = &mut self.pane_drag {
            drag.target = PaneTarget::Insert(end);
            drag.preview = None;
        }
    }

    fn pane_over_pane(&mut self, pane: EntityId, x: f32, y: f32) {
        let Some(drag) = &mut self.pane_drag else {
            return;
        };
        let Some(side) = drop_side(x, y) else {
            return;
        };
        if pane == drag.source {
            return;
        }
        if drag.preview.is_some() {
            drag.placement = Some((pane, side));
        } else {
            drag.layout.move_pane(drag.source, pane, side, drag.node);
        }
    }

    pub(super) fn finish_pane_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.pane_drag.take() else {
            return;
        };
        let source = drag.source;
        let Some(origin) = self.index_of(drag.origin) else {
            return;
        };
        if self.tabs[origin].maximized {
            return;
        }
        match drag.target {
            PaneTarget::Tab(tab) if tab != drag.origin => {
                self.drop_pane_on_tab(source, tab, window, cx)
            }
            PaneTarget::Insert(index) => self.drop_pane_at(source, index, window, cx),
            _ => match drag.placement {
                Some((target, side)) if drag.preview.is_some() => {
                    self.drop_pane(source, target, side, window, cx)
                }
                _ => {
                    let tab = &mut self.tabs[origin];
                    if tab.layout != drag.layout && tab.layout.panes().contains(&source) {
                        tab.layout = drag.layout;
                        tab.active = source;
                    }
                    self.focus(source, window, cx);
                }
            },
        }
        cx.notify();
    }

    /// Escape during a drag puts everything back.
    pub(super) fn cancel_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !cx.has_active_drag()
            || !self.file_drag
                && self.pane_drag.is_none()
                && self.divider.is_none()
                && self.tab_drag.is_none()
        {
            return false;
        }
        self.pane_drag = None;
        self.tab_drag = None;
        self.file_drag = false;
        self.file_zone = None;
        if let Some((node, ratio)) = self.divider.take() {
            self.resize_split(node, ratio, cx);
        }
        cx.stop_active_drag(window);
        cx.notify();
        true
    }

    /// Detach a pane from its tab, dropping the tab when it was the last one.
    fn take_pane(&mut self, pane: EntityId) -> bool {
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.layout.panes().contains(&pane))
        else {
            return false;
        };
        let tab = &mut self.tabs[index];
        match tab.layout.remove(&[pane]) {
            Some(layout) => {
                if tab.active == pane {
                    tab.active = layout.panes()[0];
                }
                tab.layout = layout;
                tab.maximized = false;
            }
            None => {
                self.tabs.remove(index);
                if self.active_tab > index {
                    self.active_tab -= 1;
                }
                self.active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
            }
        }
        true
    }

    /// Put `pane` on one side of `target`, which lives in another tab.
    fn drop_pane(
        &mut self,
        pane: EntityId,
        target: EntityId,
        side: Side,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(destination) = self.tab_of(target) else {
            return;
        };
        let panes = destination.layout.panes();
        let destination = destination.id;
        if pane == target || panes.contains(&pane) || panes.len() >= MAX_PER_TAB {
            return;
        }
        if !self.take_pane(pane) {
            return;
        }
        let Some(index) = self.index_of(destination) else {
            return;
        };
        let node = self.id();
        let tab = &mut self.tabs[index];
        tab.layout
            .place(target, pane, side.before(), side.axis(), node);
        tab.active = pane;
        tab.maximized = false;
        self.active_tab = index;
        self.focus(pane, window, cx);
    }

    /// Dropping on a tab puts the pane at the left of that tab.
    fn drop_pane_on_tab(
        &mut self,
        pane: EntityId,
        tab: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.index_of(tab) else {
            return;
        };
        let panes = self.tabs[index].layout.panes();
        if panes.contains(&pane) || panes.len() >= MAX_PER_TAB || !self.take_pane(pane) {
            return;
        }
        let Some(index) = self.index_of(tab) else {
            return;
        };
        let node = self.id();
        let tab = &mut self.tabs[index];
        tab.layout = Layout::Split(
            Axis::Horizontal,
            node,
            0.5,
            Box::new(Layout::Pane(pane)),
            Box::new(tab.layout.clone()),
        );
        tab.active = pane;
        tab.maximized = false;
        self.active_tab = index;
        self.focus(pane, window, cx);
    }

    /// Open `pane` as the tab at `index`; a lone pane moves its whole tab there.
    fn drop_pane_at(
        &mut self,
        pane: EntityId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(from) = self
            .tabs
            .iter()
            .position(|tab| tab.layout.panes().contains(&pane))
        else {
            return;
        };
        if self.tabs[from].layout.panes().len() == 1 {
            let tab = self.tabs.remove(from);
            let pinned = self.tabs.iter().filter(|tab| tab.pinned).count();
            let to = if index > from { index - 1 } else { index };
            let to = if tab.pinned {
                to.min(pinned)
            } else {
                to.max(pinned)
            };
            let to = to.min(self.tabs.len());
            self.tabs.insert(to, tab);
            self.active_tab = to;
        } else {
            if !self.take_pane(pane) {
                return;
            }
            let id = self.id();
            let pinned = self.tabs.iter().filter(|tab| tab.pinned).count();
            let to = index.max(pinned).min(self.tabs.len());
            self.tabs.insert(
                to,
                Tab {
                    id,
                    name: None,
                    pinned: false,
                    color: None,
                    layout: Layout::Pane(pane),
                    active: pane,
                    maximized: false,
                },
            );
            self.active_tab = to;
        }
        self.focus(pane, window, cx);
    }

    /// The panes of the tab on screen, following a drag in progress.
    pub(super) fn panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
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
            let terminals = self.render_layout(&layout, cx);
            self.docks(Anchor::Root, terminals, cx)
        };
        Some(self.file_target(Anchor::Root, panel, cx))
    }

    fn docks(&self, at: Anchor, mut content: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let group = self.explorer.read(cx).preview.clone();
        let tab = &self.tabs[self.active_tab];
        let mut slots: Vec<_> = group
            .read(cx)
            .visible(cx)
            .filter(|slot| {
                let anchor = match slot.dock.at {
                    Anchor::Terminal(id)
                        if tab.maximized
                            || !tab
                                .layout
                                .panes()
                                .iter()
                                .any(|pane| self.views[pane].id == id) =>
                    {
                        Anchor::Root
                    }
                    Anchor::File(id) if !group.read(cx).visible(cx).any(|s| s.dock.id == id) => {
                        Anchor::Root
                    }
                    anchor => anchor,
                };
                anchor == at
            })
            .map(|s| (s.dock, s.pane.clone()))
            .collect();
        // Outer-edge drops wrap the entire workspace. Leaf drops sit nearest their target.
        if at != Anchor::Root {
            slots.reverse();
        }
        for (dock, pane) in slots {
            let id = pane.entity_id();
            let target = Anchor::File(dock.id);
            let frame = Prefs::get(cx).frame_fill(Prefs::get(cx).theme.frame);
            let card = ui::card(pane.clone(), frame).flex_1().into_any_element();
            let card = self.file_target(target, card, cx);
            let card = self.docks(target, card, cx);
            let axis = dock.side.axis();
            let share = pane.read(cx).share;
            let (first, second, ratio) = if dock.side.before() {
                (card, content, share)
            } else {
                (content, card, 1. - share)
            };
            content = self.render_split(axis, DividerId::File(id, axis), ratio, first, second, cx);
        }
        content
    }

    fn file_target(&self, at: Anchor, content: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let group = self.explorer.read(cx).preview.clone();
        let pane = group
            .read(cx)
            .slots
            .iter()
            .find(|s| Anchor::File(s.dock.id) == at)
            .map(|s| s.pane.entity_id());
        let accent = Prefs::get(cx).theme.accent;
        let zone = self
            .file_zone
            .filter(|(target, _)| *target == at)
            .map(|(_, side)| {
                div()
                    .absolute()
                    .inset_0()
                    .map(|d| match side {
                        Some(Side::Left) => d.right(relative(0.5)),
                        Some(Side::Right) => d.left(relative(0.5)),
                        Some(Side::Up) => d.bottom(relative(0.5)),
                        Some(Side::Down) => d.top(relative(0.5)),
                        None => d,
                    })
                    .rounded(px(ui::CARD_RADIUS))
                    .border_2()
                    .border_color(rgb(accent))
                    .bg(rgba((accent << 8) | 0x35))
            });
        div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .debug_selector(move || format!("dock-{at:?}"))
            .when_some(pane, |d, id| {
                d.capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
                    let group = this.explorer.read(cx).preview.clone();
                    group.update(cx, |g, cx| g.activate(id, cx));
                }))
            })
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DraggedFileTab>, _, cx| {
                    let pos = event.event.position;
                    if !event.bounds.contains(&pos)
                        || matches!(this.file_zone, Some((Anchor::Root, _)))
                    {
                        return;
                    }
                    let drag = event.drag(cx);
                    let offset = pos - event.bounds.origin;
                    let size = event.bounds.size;
                    let side = if at == Anchor::Root {
                        let edge = px(16.);
                        if offset.y < edge && !drag.whole {
                            return;
                        }
                        if offset.x < edge {
                            Some(Side::Left)
                        } else if size.width - offset.x < edge {
                            Some(Side::Right)
                        } else if offset.y < edge {
                            Some(Side::Up)
                        } else if size.height - offset.y < edge {
                            Some(Side::Down)
                        } else {
                            return;
                        }
                    } else if pane.is_some() && offset.y < px(40.) && !drag.whole {
                        None
                    } else {
                        drop_side(offset.x / size.width, offset.y / size.height)
                    };
                    if side.is_none() && (pane.is_none() || drag.whole) {
                        return;
                    }
                    if pane == Some(drag.owner) && drag.whole {
                        return;
                    }
                    this.file_zone = Some((at, side));
                }),
            )
            .child(content)
            .children(zone)
            .when(at == Anchor::Root && self.file_drag, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .cursor_grabbing()
                        .on_drop(cx.listener(move |this, drag: &DraggedFileTab, window, cx| {
                            this.file_drag = false;
                            if let Some((at, side)) = this.file_zone.take() {
                                group.update(cx, |g, cx| g.drop_file(drag, at, side, window, cx));
                            }
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    fn resize_split(&mut self, node: DividerId, ratio: f32, cx: &mut Context<Self>) {
        match node {
            DividerId::Terminal(node) => {
                if let Some(r) = self
                    .tabs
                    .get_mut(self.active_tab)
                    .and_then(|tab| tab.layout.ratio_mut(node))
                {
                    *r = ratio;
                }
            }
            DividerId::File(id, _) => {
                let group = self.explorer.read(cx).preview.clone();
                if let Some(slot) = group
                    .read(cx)
                    .slots
                    .iter()
                    .find(|s| s.pane.entity_id() == id)
                {
                    let share = if slot.dock.side.before() {
                        ratio
                    } else {
                        1. - ratio
                    };
                    slot.pane.clone().update(cx, |pane, _| pane.share = share);
                }
            }
        }
        cx.notify();
    }

    /// While something is dragged the terminals must not see the pointer.
    pub(super) fn drag_shield(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let divider = self.divider.and_then(|(node, _)| {
            let mut layout = self.tabs.get(self.active_tab)?.layout.clone();
            match node {
                DividerId::Terminal(id) => layout.axis_of(id),
                DividerId::File(_, axis) => Some(axis),
            }
        });
        if self.pane_drag.is_none() && divider.is_none() || !cx.has_active_drag() {
            return None;
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .map(|shield| match divider {
                    Some(Axis::Horizontal) => shield.cursor_col_resize(),
                    Some(Axis::Vertical) => shield.cursor_row_resize(),
                    None => shield.cursor_grabbing(),
                })
                .on_drop(
                    cx.listener(|this, _: &DragPane, window, cx| this.finish_pane_drag(window, cx)),
                )
                .on_drop(cx.listener(|_, _: &DragDivider, _, cx| cx.notify()))
                .into_any_element(),
        )
    }

    fn render_layout(&self, layout: &Layout, cx: &mut Context<Self>) -> AnyElement {
        let (axis, node, ratio, first, second) = match layout {
            Layout::Pane(id) => {
                let at = Anchor::Terminal(self.views[id].id);
                let pane = self.pane_frame(*id, cx);
                let pane = self.file_target(at, pane, cx);
                return self.docks(at, pane, cx);
            }
            Layout::Split(axis, node, ratio, first, second) => {
                (*axis, *node, *ratio, first, second)
            }
        };
        let first = self.render_layout(first, cx);
        let second = self.render_layout(second, cx);
        self.render_split(axis, DividerId::Terminal(node), ratio, first, second, cx)
    }

    fn render_split(
        &self,
        axis: Axis,
        node: DividerId,
        ratio: f32,
        first: AnyElement,
        second: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Prefs::get(cx).theme;
        let horizontal = matches!(axis, Axis::Horizontal);
        let part = |share: f32, child: AnyElement| {
            let mut part = div()
                .flex()
                .flex_col()
                .flex_basis(px(0.))
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(child);
            part.style().flex_grow = Some(share);
            part
        };
        let dragging = self.divider.is_some_and(|(id, _)| id == node);
        let axis = if horizontal {
            gpui::Axis::Horizontal
        } else {
            gpui::Axis::Vertical
        };
        let divider = resize_handle(
            match node {
                DividerId::Terminal(id) => ElementId::from(("divider", id as usize)),
                DividerId::File(id, _) => ElementId::from(("preview-divider", id)),
            },
            axis,
            HandleLine::Gap,
            dragging,
            theme,
        )
        .absolute()
        // A press on the divider must not reach the terminals beside it.
        .occlude()
        .map(|divider| {
            if horizontal {
                divider
                    .top_0()
                    .bottom_0()
                    .left(relative(ratio))
                    .ml(px(-2.5))
            } else {
                divider.left_0().right_0().top(relative(ratio)).mt(px(-2.5))
            }
        })
        .on_drag(DragDivider { node }, |_, _, _, cx| cx.new(|_| Blank))
        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
            if let DividerId::File(id, _) = node
                && event.click_count() == 2
            {
                let group = this.explorer.read(cx).preview.clone();
                if let Some(slot) = group
                    .read(cx)
                    .slots
                    .iter()
                    .find(|s| s.pane.entity_id() == id)
                {
                    slot.pane.clone().update(cx, |pane, cx| {
                        pane.share = crate::preview::SHARE;
                        cx.notify();
                    });
                }
            }
        }))
        .tab_stop(true)
        .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
            let key = &event.keystroke;
            if key.modifiers.modified() {
                return;
            }
            let delta = match key.key.as_str() {
                "left" if horizontal => -0.05,
                "right" if horizontal => 0.05,
                "up" if !horizontal => -0.05,
                "down" if !horizontal => 0.05,
                _ => return,
            };
            cx.stop_propagation();
            this.resize_split(node, (ratio + delta).clamp(0.2, 0.8), cx);
        }));
        div()
            .relative()
            .flex()
            .gap(px(ui::GAP))
            .when(!horizontal, |split| split.flex_col())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DragDivider>, _, cx| {
                    if event.drag(cx).node != node {
                        return;
                    }
                    let offset = event.event.position - event.bounds.origin;
                    let share = if horizontal {
                        offset.x / event.bounds.size.width
                    } else {
                        offset.y / event.bounds.size.height
                    };
                    if !share.is_finite() {
                        return;
                    }
                    if this.divider.is_none_or(|(id, _)| id != node) {
                        this.divider = Some((node, ratio));
                    }
                    this.resize_split(node, share.clamp(0.2, 0.8), cx);
                }),
            )
            .child(part(ratio, first))
            .child(part(1. - ratio, second))
            .child(divider)
            .into_any_element()
    }

    /// One pane: the header it has in a split, the focus marks and drag feedback.
    fn pane_frame(&self, pane: EntityId, cx: &mut Context<Self>) -> AnyElement {
        let theme = Prefs::get(cx).theme;
        let view = &self.views[&pane];
        let handle_focus = view.handle.clone();
        let content = view.pane.clone();
        let tab = self.tab_of(pane);
        let split = tab.is_some_and(|tab| tab.layout.panes().len() > 1);
        let maximized = tab.is_some_and(|tab| tab.maximized);
        content.update(cx, |pane, _| pane.alone = !split);
        let focused = tab.is_some_and(|tab| tab.active == pane);
        let group = SharedString::from(format!("pane-{pane}"));
        let linked = content.read(cx).scroll_linked();
        let compatible = content.read(cx).can_sync_scroll();
        let header = split.then(|| {
            let ssh = content.read(cx).in_ssh();
            let folder =
                super::tabs::folder_label(content.read(cx)).unwrap_or_else(|| "~".to_owned());
            let ghost = SharedString::from(folder.clone());
            let label = div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(ssh.then(|| icon("server", 11., theme.muted)))
                .child(div().min_w_0().truncate().child(folder));
            let title = if maximized {
                label.into_any_element()
            } else {
                div()
                    .id(("pane-move", pane))
                    .track_focus(&handle_focus)
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(4.))
                    .px(px(3.))
                    .py(px(2.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgba(0))
                    .focus(move |handle| handle.border_color(rgb(theme.accent)))
                    .cursor_grab()
                    .tooltip(|window, cx| {
                        crate::ui::tooltip(t("Drag to move pane or use arrow keys"))
                            .build(window, cx)
                    })
                    .on_drag(DragPane(pane), move |_, _, _, cx| {
                        cx.new(|_| super::tabs::Ghost(ghost.clone()))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.focus(pane, window, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        let key = &event.keystroke;
                        if key.modifiers.modified() || event.is_held {
                            return;
                        }
                        let (horizontal, forward) = match key.key.as_str() {
                            "left" => (true, false),
                            "right" => (true, true),
                            "up" => (false, false),
                            "down" => (false, true),
                            "escape" => {
                                cx.stop_propagation();
                                return this.focus(pane, window, cx);
                            }
                            _ => return,
                        };
                        cx.stop_propagation();
                        this.swap_pane(pane, horizontal, forward);
                        cx.notify();
                    }))
                    .child(icon("gripper", 12., theme.muted))
                    .child(label)
                    .into_any_element()
            };
            let button = |id: &'static str, name, tooltip| {
                icon_button((id, pane), name, tooltip, theme)
                    .size(px(22.))
                    .invisible()
                    .group_hover(group.clone(), |button| button.visible())
            };
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(27.))
                .pl(px(12.))
                .pr(px(7.))
                .text_size(ui_text(10.))
                .font_family("Menlo")
                .text_color(rgb(theme.muted))
                .child(title)
                .children(linked.then(|| {
                    crate::ui::badge(
                        t(if compatible {
                            "Sync scroll"
                        } else {
                            "Sync paused"
                        })
                        .to_owned(),
                        compatible.then_some(theme.accent),
                        theme,
                    )
                    .debug_selector(move || format!("sync-badge-{pane}"))
                }))
                .child(
                    icon_button(
                        ("pane-sync", pane),
                        "sync-scroll",
                        t(if linked {
                            "Leave synchronized scrolling"
                        } else {
                            "Scroll with other panes"
                        }),
                        theme,
                    )
                    .size(px(22.))
                    .debug_selector(move || format!("pane-sync-{pane}"))
                    .when(linked, |button| button.bg(rgb(theme.accent_soft)))
                    .when(!linked, |button| {
                        button
                            .invisible()
                            .group_hover(group.clone(), |button| button.visible())
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_scroll_linked(pane, !linked, cx);
                    })),
                )
                .child(
                    button(
                        "pane-maximize",
                        if maximized {
                            "screen-normal"
                        } else {
                            "screen-full"
                        },
                        if cfg!(target_os = "linux") {
                            if maximized {
                                "Restore pane layout (Super+Shift+Enter)"
                            } else {
                                "Maximize pane (Super+Shift+Enter)"
                            }
                        } else if maximized {
                            "Restore pane layout (⇧⌘↩)"
                        } else {
                            "Maximize pane (⇧⌘↩)"
                        },
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_pane(pane, window, cx);
                        this.toggle_maximize(cx);
                        this.focus(pane, window, cx);
                    })),
                )
                .child(
                    button("pane-close", "x", t("Close pane and stop its processes")).on_click(
                        cx.listener(move |this, _, window, cx| {
                            if let Some(tab) = this.tab_of(pane).map(|tab| tab.id) {
                                this.request_close_in(tab, Some(pane), window, cx);
                            }
                        }),
                    ),
                )
        });
        let drag = self.pane_drag.as_ref();
        let moving = drag.is_some_and(|drag| drag.source == pane && drag.preview.is_none());
        let drop = drag
            .and_then(|drag| drag.placement)
            .filter(|(target, _)| *target == pane)
            .map(|(_, side)| side);
        let zone = drop.map(|side| {
            let half = relative(0.5);
            let zone = div().absolute();
            match side {
                Side::Left => zone.left_0().top_0().bottom_0().w(half),
                Side::Right => zone.right_0().top_0().bottom_0().w(half),
                Side::Up => zone.top_0().left_0().right_0().h(half),
                Side::Down => zone.bottom_0().left_0().right_0().h(half),
            }
            .p(px(2.))
            .child(
                div()
                    .size_full()
                    .border_3()
                    .border_color(rgb(theme.accent))
                    .bg(rgba((theme.accent << 8) | 0x61)),
            )
        });
        let border = if focused {
            rgba((theme.accent << 8) | 0x90)
        } else {
            rgba(0)
        };
        let frame = div()
            .group(group)
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            // A lone pane is the card itself and needs no edge.
            .when(split, |frame| {
                frame
                    .border_1()
                    .rounded(px(ui::CARD_RADIUS))
                    .bg(Prefs::get(cx).surface_fill(theme.terminal.background))
            })
            .border_color(border)
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DragPane>, _, _| {
                    if event.bounds.contains(&event.event.position) {
                        let offset = event.event.position - event.bounds.origin;
                        this.pane_over_pane(
                            pane,
                            offset.x / event.bounds.size.width,
                            offset.y / event.bounds.size.height,
                        );
                    }
                }),
            )
            .children(header)
            .child(div().flex().flex_col().flex_1().min_h_0().child(content))
            .children(moving.then(|| {
                // The pane being moved is covered, so its new place stands out.
                let mix = |shift: u32| {
                    let channel = |color: u32| (color >> shift) & 0xff;
                    (channel(theme.accent) * 24 + channel(theme.terminal.background) * 76) / 100
                };
                div()
                    .absolute()
                    .inset_0()
                    .border_3()
                    .border_color(rgb(theme.accent))
                    .bg(rgb((mix(16) << 16) | (mix(8) << 8) | mix(0)))
            }))
            .children(zone);
        let window = Prefs::get(cx).frame_fill(theme.frame);
        ui::card(frame, window).flex_1().into_any_element()
    }
}

impl Layout {
    fn axis_of(&mut self, node: u32) -> Option<Axis> {
        match self {
            Self::Pane(_) => None,
            Self::Split(axis, id, _, first, second) => {
                if *id == node {
                    Some(*axis)
                } else {
                    first.axis_of(node).or_else(|| second.axis_of(node))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Axis, Layout, Side, drop_side};
    use gpui::{Bounds, EntityId, point, size};

    fn id(n: u64) -> EntityId {
        EntityId::from(n)
    }

    /// 1 | 2 on top of 3 | 4: columns first, then rows inside each.
    fn four() -> Layout {
        let mut layout = Layout::Pane(id(1));
        layout.place(id(1), id(2), false, Axis::Horizontal, 10);
        layout.place(id(1), id(3), false, Axis::Vertical, 11);
        layout.place(id(2), id(4), false, Axis::Vertical, 12);
        layout
    }

    fn rects(layout: &Layout) -> Vec<(EntityId, [f32; 4])> {
        let mut panes = Vec::new();
        layout.geometry(Bounds::new(point(0., 0.), size(100., 100.)), &mut panes);
        panes
            .into_iter()
            .map(|(pane, r)| (pane, [r.origin.x, r.origin.y, r.size.width, r.size.height]))
            .collect()
    }

    #[test]
    fn splits_keep_pane_ids_and_closing_collapses_the_parent() {
        let four = four();
        assert_eq!(four.panes(), [id(1), id(3), id(2), id(4)]);
        assert_eq!(
            rects(&four),
            [
                (id(1), [0., 0., 50., 50.]),
                (id(3), [0., 50., 50., 50.]),
                (id(2), [50., 0., 50., 50.]),
                (id(4), [50., 50., 50., 50.]),
            ]
        );
        let mut side = Layout::Pane(id(1));
        side.place(id(1), id(2), false, Axis::Horizontal, 10);
        assert!(side.remove(&[id(2)]) == Some(Layout::Pane(id(1))));
        assert!(Layout::Pane(id(1)).remove(&[id(1)]).is_none());
    }

    #[test]
    fn directional_focus_follows_geometry_without_wrapping() {
        let layout = four();
        let go = |from, horizontal, forward| layout.adjacent(id(from), horizontal, forward);
        assert_eq!(go(1, true, true), Some(id(2)));
        assert_eq!(go(1, false, true), Some(id(3)));
        assert_eq!(go(3, true, true), Some(id(4)));
        assert_eq!(go(4, true, false), Some(id(3)));
        assert_eq!(go(4, false, false), Some(id(2)));
        for (from, horizontal, forward) in [
            (1, true, false),
            (4, true, true),
            (1, false, false),
            (4, false, true),
            (9, false, true),
        ] {
            assert_eq!(go(from, horizontal, forward), None);
        }
        assert_eq!(Layout::Pane(id(1)).adjacent(id(1), true, true), None);
        let mut uneven = layout.clone();
        *uneven.ratio_mut(11).unwrap() = 0.3;
        assert_eq!(uneven.adjacent(id(3), true, true), Some(id(4)));
        assert_eq!(uneven.adjacent(id(1), true, true), Some(id(2)));
        let spanning = uneven.remove(&[id(4)]).unwrap();
        assert_eq!(spanning.adjacent(id(3), true, true), Some(id(2)));
        assert_eq!(spanning.adjacent(id(2), true, false), Some(id(3)));
    }

    #[test]
    fn moving_and_swapping_panes_keeps_every_pane_once() {
        let mut layout = four();
        layout.swap(id(1), id(4));
        assert_eq!(layout.panes(), [id(4), id(3), id(2), id(1)]);
        let before = layout.clone();
        layout.move_pane(id(4), id(4), Side::Left, 20);
        layout.move_pane(id(4), id(9), Side::Left, 20);
        // Already there.
        layout.move_pane(id(4), id(3), Side::Up, 20);
        assert!(layout == before);
        layout.move_pane(id(4), id(2), Side::Right, 20);
        assert_eq!(layout.panes(), [id(3), id(2), id(4), id(1)]);
        assert_eq!(layout.adjacent(id(2), true, true), Some(id(4)));
    }

    #[test]
    fn drop_zones_use_the_dominant_direction_and_ignore_the_center() {
        assert_eq!(drop_side(0.5, 0.5), None);
        assert_eq!(drop_side(0.6, 0.55), None);
        assert_eq!(drop_side(0.1, 0.5), Some(Side::Left));
        assert_eq!(drop_side(0.9, 0.4), Some(Side::Right));
        assert_eq!(drop_side(0.5, 0.1), Some(Side::Up));
        assert_eq!(drop_side(0.4, 0.9), Some(Side::Down));
    }
}

#[cfg(test)]
mod preview_tests {
    use super::{Anchor, Prefs, Side};
    use crate::preview::PreviewGroup;
    use crate::{
        history::History,
        workspace::{Sessions, Workspace},
    };
    use gpui::{
        AppContext, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
        point, px, size,
    };
    use std::{cell::RefCell, rc::Rc};

    fn settle(cx: &mut VisualTestContext) {
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>, cancel: bool) {
        let button = MouseButton::Left;
        cx.simulate_mouse_move(from, None, Modifiers::default());
        cx.simulate_mouse_down(from, button, Modifiers::default());
        for step in 1..=5 {
            cx.simulate_mouse_move(
                from + (to - from) * (step as f32 / 5.),
                button,
                Modifiers::default(),
            );
            settle(cx);
        }
        if cancel {
            cx.simulate_keystrokes("escape");
        }
        cx.simulate_mouse_up(to, button, Modifiers::default());
        settle(cx);
    }

    #[gpui::test]
    fn drag_split_move_cancel_merge_and_restore(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let data = rakit_core::DataDir::new(&root, Some(&root)).unwrap();
        let paths = ["first.txt", "second.txt"].map(|name| {
            let p = root.join(name);
            std::fs::write(&p, name).unwrap();
            p.to_str().unwrap().to_owned()
        });
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Default::default()));
            cx.set_global(History::default());
        });
        cx.executor().allow_parking();
        let sessions = Rc::new(RefCell::new(Sessions::default()));
        let (workspace, cx) = cx.add_window_view(|window, cx| {
            Workspace::new(
                sessions.clone(),
                data.clone(),
                (None, vec![]),
                Default::default(),
                None,
                window,
                cx,
            )
        });
        cx.simulate_resize(size(px(1250.), px(700.)));
        settle(cx);
        cx.update(|window, cx| {
            workspace.update(cx, |ws, cx| ws.split(super::Axis::Horizontal, window, cx))
        });
        settle(cx);
        let group = workspace.read_with(cx, |ws, cx| ws.explorer.read(cx).preview.clone());
        let explorer = workspace.read_with(cx, |ws, _| ws.explorer.clone());
        cx.update(|window, cx| {
            explorer.update(cx, |e, cx| {
                e.set_root(Some(root.to_str().unwrap().into()), window, cx);
                for path in &paths {
                    e.open_file(path.clone(), window, cx);
                }
            })
        });
        settle(cx);
        for expanded in [true, false] {
            let position = cx.debug_bounds("preview-grip").unwrap().center();
            cx.simulate_event(gpui::MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 2,
                ..Default::default()
            });
            cx.simulate_event(gpui::MouseUpEvent {
                position,
                button: MouseButton::Left,
                click_count: 2,
                ..Default::default()
            });
            settle(cx);
            assert_eq!(group.read_with(cx, |g, cx| g.covers_terminal(cx)), expanded);
        }
        let card = cx.debug_bounds("dock-File(0)").unwrap();
        let handle = point(card.left() - px(3.), card.center().y);
        drag(cx, handle, handle + point(px(-60.), px(0.)), false);
        assert!(cx.debug_bounds("dock-File(0)").unwrap().size.width > card.size.width + px(40.));
        cx.simulate_click(card.center(), Modifiers::default());
        settle(cx);
        cx.simulate_input("unsaved edit");
        settle(cx);
        assert!(group.read_with(cx, |g, cx| g.has_drafts(cx)));
        let first = cx.debug_bounds("preview-tab-0").unwrap().center();
        let second = cx.debug_bounds("preview-tab-1").unwrap().center();
        drag(cx, first, second, false);
        assert_eq!(
            group.read_with(cx, |g, cx| g.saved_view(cx).unwrap().files[0].1.clone()),
            paths[1]
        );
        let first = cx.debug_bounds("preview-tab-0").unwrap().center();
        let card = cx.debug_bounds("dock-File(0)").unwrap();
        let bottom = point(card.center().x, card.bottom() - px(50.));
        drag(cx, first, bottom, false);
        group.read_with(cx, |g, _| assert_eq!(g.slots.len(), 2));
        let small = cx.debug_bounds("dock-File(1)").unwrap();
        assert!(small.top() > card.center().y);
        let handle = point(small.center().x, small.top() - px(3.));
        drag(cx, handle, handle + point(px(0.), px(-45.)), false);
        assert!(cx.debug_bounds("dock-File(1)").unwrap().size.height > small.size.height + px(30.));
        let saved = group.read_with(cx, |g, cx| g.saved_view(cx).unwrap());
        assert_eq!(saved.peers[0].dock.side, Side::Down);
        assert!(
            !serde_json::to_string(&saved)
                .unwrap()
                .contains("unsaved edit")
        );
        assert!(group.read_with(cx, |g, cx| g.has_edits_under(None, &paths[1], cx)));
        let snapshot = crate::workspace::state::State {
            previews: [(1, saved.clone())].into(),
            ..Default::default()
        };
        crate::workspace::state::save(&data, &snapshot).unwrap();
        let loaded = crate::workspace::state::load(&data)
            .previews
            .remove(&1)
            .unwrap();
        cx.update(|window, cx| {
            let restored = cx.new(PreviewGroup::new);
            restored.update(cx, |g, cx| g.restore_view(loaded, window, cx));
            assert_eq!(restored.read(cx).saved_view(cx), Some(saved.clone()));
        });
        let area = cx.debug_bounds("dock-Root").unwrap();
        let left = point(area.left() + px(8.), area.center().y);
        let grip = cx.debug_bounds("preview-grip").unwrap().center();
        drag(cx, grip, left, true);
        let after_cancel = group.read_with(cx, |g, cx| g.saved_view(cx).unwrap());
        assert_eq!(after_cancel.dock.at, saved.dock.at);
        assert_eq!(after_cancel.peers[0].dock.at, saved.peers[0].dock.at);
        let grip = cx.debug_bounds("preview-grip").unwrap().center();
        drag(cx, grip, left, false);
        group.read_with(cx, |g, _| {
            assert!(
                g.slots
                    .iter()
                    .any(|s| s.dock.at == Anchor::Root && s.dock.side == Side::Left)
            )
        });
        let tab = cx.debug_bounds("preview-tab-0").unwrap().center();
        let target = if cx.debug_bounds("dock-File(0)").unwrap().contains(&tab) {
            "dock-File(1)"
        } else {
            "dock-File(0)"
        };
        let to = cx.debug_bounds(target).unwrap().center();
        drag(cx, tab, to, false);
        group.read_with(cx, |g, cx| {
            assert_eq!(g.slots.len(), 1);
            assert!(g.has_edits_under(None, &paths[1], cx));
            assert_eq!(g.saved_view(cx).unwrap().files.len(), 2);
        });
        let grip = cx.debug_bounds("preview-grip").unwrap().center();
        let terminal = workspace.read_with(cx, |ws, _| ws.views[&ws.tabs[0].layout.panes()[0]].id);
        let rect = cx
            .debug_bounds(format!("dock-Terminal({terminal})").leak())
            .unwrap();
        let between = point(rect.right() - px(30.), rect.center().y);
        drag(cx, grip, between, false);
        group.read_with(cx, |g, _| {
            assert_eq!(g.slots[0].dock.at, Anchor::Terminal(terminal));
            assert_eq!(g.slots[0].dock.side, Side::Right);
        });
        cx.update(|window, cx| {
            group.update(cx, |g, cx| {
                g.open(root.to_str().unwrap().into(), paths[1].clone(), window, cx)
            })
        });
        settle(cx);
        cx.dispatch_action(crate::workspace::SaveCommand);
        settle(cx);
        assert!(
            std::fs::read_to_string(&paths[1])
                .unwrap()
                .contains("unsaved edit")
        );
        assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), "first.txt");
        assert!(!group.read_with(cx, |g, cx| g.has_drafts(cx)));
        cx.update(|_, cx| sessions.borrow_mut().shutdown(cx).detach());
    }
}
