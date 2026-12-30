use super::*;

impl Workspace {
    pub(super) fn docks(
        &self,
        at: Anchor,
        mut content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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

    pub(super) fn file_target(
        &self,
        at: Anchor,
        content: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
}
