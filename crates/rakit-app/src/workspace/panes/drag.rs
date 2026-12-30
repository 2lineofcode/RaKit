use super::*;

impl Workspace {
    /// Start tracking on the first move, and forget the last drop target on each.
    pub(in crate::workspace) fn pane_dragged(&mut self, source: EntityId) {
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
    pub(in crate::workspace) fn pane_over_tab(&mut self, tab: u32, offset: f32) {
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

    pub(in crate::workspace) fn pane_over_end(&mut self) {
        let end = self.tabs.len();
        if let Some(drag) = &mut self.pane_drag {
            drag.target = PaneTarget::Insert(end);
            drag.preview = None;
        }
    }

    pub(super) fn pane_over_pane(&mut self, pane: EntityId, x: f32, y: f32) {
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

    pub(in crate::workspace) fn finish_pane_drag(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
    pub(in crate::workspace) fn cancel_drag(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
}
