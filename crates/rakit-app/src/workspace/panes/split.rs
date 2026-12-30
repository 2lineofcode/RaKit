use super::*;

/// A divider drag shows no label.
struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Workspace {
    pub(super) fn resize_split(&mut self, node: DividerId, ratio: f32, cx: &mut Context<Self>) {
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
    pub(in crate::workspace) fn drag_shield(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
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

    pub(super) fn render_split(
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
}
