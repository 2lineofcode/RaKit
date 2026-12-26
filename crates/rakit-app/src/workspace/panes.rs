//! Split panes: the layout tree, dividers, pane headers and dragging panes around.

use super::{Axis, Layout, MAX_PER_TAB, Tab, Workspace};
use crate::prefs::ui_text;
use crate::{
    icons::{icon, icon_button, short_path},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use rakit_core::i18n::t;

#[derive(Clone)]
pub(super) struct DragPane(pub EntityId);

#[derive(Clone, Copy)]
pub(super) struct DragDivider {
    node: u32,
}

/// A divider drag shows no label.
struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Side {
    Left,
    Right,
    Up,
    Down,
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
            || self.pane_drag.is_none() && self.divider.is_none() && self.tab_drag.is_none()
        {
            return false;
        }
        self.pane_drag = None;
        self.tab_drag = None;
        if let Some((node, ratio)) = self.divider.take()
            && let Some(current) = self
                .tabs
                .get_mut(self.active_tab)
                .and_then(|tab| tab.layout.ratio_mut(node))
        {
            *current = ratio;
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
        Some(self.render_layout(&layout, cx))
    }

    /// While something is dragged the terminals must not see the pointer.
    pub(super) fn drag_shield(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let divider = self.divider.and_then(|(node, _)| {
            let mut layout = self.tabs.get(self.active_tab)?.layout.clone();
            layout.axis_of(node)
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
            Layout::Pane(id) => return self.pane_frame(*id, cx),
            Layout::Split(axis, node, ratio, first, second) => {
                (*axis, *node, *ratio, first, second)
            }
        };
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
        let first = self.render_layout(first, cx);
        let second = self.render_layout(second, cx);
        let group = SharedString::from(format!("divider-{node}"));
        let active = self.divider.is_some_and(|(id, _)| id == node);
        let line = if active { theme.accent } else { theme.line };
        let dots = if active { theme.accent } else { theme.muted };
        // The line and its grip, with a strip of canvas on both sides.
        let grip = div()
            .absolute()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(2.))
            .rounded(px(3.))
            .bg(rgb(theme.panel))
            .map(|grip| {
                if horizontal {
                    grip.flex_col().w(px(5.)).h(px(16.))
                } else {
                    grip.w(px(16.)).h(px(5.))
                }
            })
            .children((0..3).map(|_| {
                div()
                    .size(px(2.))
                    .rounded_full()
                    .bg(rgb(dots))
                    .group_hover(group.clone(), move |dot| dot.bg(rgb(theme.accent)))
            }));
        let divider = div()
            .id(("divider", node as usize))
            .group(group.clone())
            .absolute()
            // A press on the divider must not reach the terminals beside it.
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(theme.terminal.background))
            .map(|divider| {
                if horizontal {
                    divider
                        .top_0()
                        .bottom_0()
                        .left(relative(ratio))
                        .ml(px(-3.))
                        .w(px(6.))
                        .cursor_col_resize()
                } else {
                    divider
                        .left_0()
                        .right_0()
                        .top(relative(ratio))
                        .mt(px(-3.))
                        .h(px(6.))
                        .cursor_row_resize()
                }
            })
            .child(
                div()
                    .bg(rgb(line))
                    .group_hover(group, move |line| line.bg(rgb(theme.accent)))
                    .map(|line| {
                        if horizontal {
                            line.w(px(1.)).h_full()
                        } else {
                            line.h(px(1.)).w_full()
                        }
                    }),
            )
            .child(grip)
            .on_drag(DragDivider { node }, |_, _, _, cx| cx.new(|_| Blank))
            .tab_stop(true)
            .focus_visible(move |divider| divider.border_1().border_color(rgb(theme.accent)))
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
                if let Some(ratio) = this
                    .tabs
                    .get_mut(this.active_tab)
                    .and_then(|tab| tab.layout.ratio_mut(node))
                {
                    *ratio = (*ratio + delta).clamp(0.2, 0.8);
                    cx.notify();
                }
            }));
        div()
            .relative()
            .flex()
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
                    let Some(ratio) = this
                        .tabs
                        .get_mut(this.active_tab)
                        .and_then(|tab| tab.layout.ratio_mut(node))
                    else {
                        return;
                    };
                    if this.divider.is_none_or(|(id, _)| id != node) {
                        this.divider = Some((node, *ratio));
                    }
                    *ratio = share.clamp(0.2, 0.8);
                    cx.notify();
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
        let focused = tab.is_some_and(|tab| tab.active == pane);
        let header = split.then(|| {
            let folder = content
                .read(cx)
                .shell_context()
                .cwd
                .map_or_else(|| "~".to_owned(), |cwd| short_path(&cwd));
            let ghost = SharedString::from(folder.clone());
            let label = div().flex_1().min_w_0().truncate().child(folder);
            let title =
                if maximized {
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
                            gpui_kit::component::tooltip::Tooltip::new(t(
                                "Drag to move pane or use arrow keys",
                            ))
                            .build(window, cx)
                        })
                        .on_drag(DragPane(pane), move |_, _, _, cx| {
                            cx.new(|_| super::tabs::Ghost(ghost.clone()))
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.activate_pane(pane, window, cx)
                        }))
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
                icon_button((id, pane), name, tooltip, theme).size(px(22.))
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
                .child(
                    button(
                        "pane-maximize",
                        if maximized {
                            "screen-normal"
                        } else {
                            "screen-full"
                        },
                        if maximized {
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
        let corner = (split && focused && !maximized).then(|| {
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let mut path = PathBuilder::fill();
                    path.move_to(bounds.origin);
                    path.line_to(bounds.top_right());
                    path.line_to(bounds.bottom_left());
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(path, rgb(theme.accent));
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size(px(16.))
        });
        let border = if focused {
            rgba((theme.accent << 8) | 0x12)
        } else {
            rgba(0)
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .border_l_1()
            .border_r_1()
            .border_b_1()
            .when(split, |frame| frame.border_t_1())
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
            .children(corner)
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
            .children(zone)
            .into_any_element()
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
