use super::*;

pub(super) fn mix(color: u32, base: u32, amount: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |mixed, shift| {
        let channel = |value: u32| ((value >> shift) & 0xff) as f32;
        let value = channel(color) * amount + channel(base) * (1. - amount);
        mixed | (value.round() as u32) << shift
    })
}

pub(super) fn empty(text: &str, theme: Theme) -> Div {
    div()
        .mx(px(12.))
        .my(px(8.))
        .text_size(ui_text(11.))
        .text_color(rgb(theme.muted))
        .child(text.to_owned())
}

/// Indented children with the guide line.
pub(super) fn branch(theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .ml(px(STEP))
        .border_l_1()
        .border_color(rgba((theme.muted << 8) | 0x66))
}

pub(super) fn label(text: impl Into<SharedString>) -> Div {
    div().min_w_0().truncate().child(text.into())
}

pub(super) fn chevron(open: bool, theme: Theme) -> Svg {
    icon(
        if open {
            "chevron-down"
        } else {
            "chevron-right"
        },
        15.,
        theme.muted,
    )
}

pub(super) fn meta(text: String, theme: Theme) -> Div {
    div()
        .flex_none()
        .text_size(ui_text(11.8))
        .text_color(rgb(theme.muted))
        .child(text)
}

/// A compact action shown while its row is hovered.
pub(super) fn action(
    id: impl Into<ElementId>,
    glyph: &'static str,
    hint: String,
    theme: Theme,
) -> Stateful<Div> {
    icon_button(id, glyph, hint, theme).size(px(21.))
}

pub(super) fn hover_actions(group: SharedString, pinned: bool) -> Div {
    div()
        .absolute()
        .right(px(1.))
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .when(!pinned, |actions| {
            actions
                .invisible()
                .group_hover(group, |actions| actions.visible())
        })
}

impl DatabaseView {
    /// A tree row, remembered so the arrow keys can walk the tree.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn tree_row(
        &self,
        id: impl Into<ElementId>,
        node: Node,
        depth: usize,
        expanded: Option<bool>,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let cursor = self.explorer.cursor.as_ref() == Some(&node);
        let focused = cursor && self.explorer.focus.is_focused(window);
        self.explorer.rows.borrow_mut().push(Visible {
            node: node.clone(),
            depth,
            expanded,
            forced: self.explorer.search.is_some()
                && !matches!(node, Node::Relation(..) | Node::Queries(..))
                && expanded == Some(true),
        });
        let (bounds, reveal, scroll) = (
            self.explorer.cursor_bounds.clone(),
            self.explorer.reveal.clone(),
            self.explorer.scroll.clone(),
        );
        crate::ui::list_row(id, focused, theme)
            .relative()
            .gap(px(5.))
            .w_full()
            .min_w_0()
            .min_h(px(if depth == 0 { 30. } else { 25. }))
            .px(px(6.))
            .py(px(2.))
            .text_size(ui_text(13.))
            .text_color(rgb(if focused { theme.text } else { theme.secondary }))
            .when(cursor, |row| {
                row.child(
                    canvas(
                        move |drawn, window, _| {
                            bounds.set(drawn);
                            if !reveal.replace(false) {
                                return;
                            }
                            let view = scroll.bounds();
                            let shift = if drawn.top() < view.top() {
                                view.top() - drawn.top()
                            } else if drawn.bottom() > view.bottom() {
                                view.bottom() - drawn.bottom()
                            } else {
                                return;
                            };
                            let offset = scroll.offset();
                            scroll.set_offset(point(offset.x, offset.y + shift));
                            window.refresh();
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
            })
            .capture_any_mouse_down(cx.listener(move |view, _, window, cx| {
                view.explorer.cursor = Some(node.clone());
                view.explorer.focus.focus(window, cx);
                cx.notify();
            }))
    }
}
