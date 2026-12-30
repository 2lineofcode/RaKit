use super::*;

/// A floating panel over the content, such as a picker or the command history.
pub fn popup(theme: Theme) -> Div {
    div()
        .occlude()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(CARD_RADIUS + 2.))
        .border_1()
        .border_color(rgba((theme.heading << 8) | 0x18))
        .bg(rgb(theme.surface))
        .shadow_lg()
        .font_family(".SystemUIFont")
        .text_size(ui_text(12.))
        .line_height(ui_text(17.))
        .text_color(rgb(theme.text))
}

/// The panel of every dropdown list.
pub fn menu(theme: Theme) -> Stateful<Div> {
    div()
        .id("menu")
        .occlude()
        .flex()
        .flex_col()
        .gap(px(1.))
        .min_w(px(160.))
        .max_h(px(280.))
        .overflow_y_scroll()
        .p(px(4.))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(rgba((theme.heading << 8) | 0x18))
        .bg(rgb(theme.surface))
        .shadow_lg()
        .font_family(".SystemUIFont")
        .text_size(ui_text(12.))
        .line_height(ui_text(17.))
        .text_color(rgb(theme.text))
}

/// A row of a [`menu`]. `highlighted` follows the mouse and the arrow keys;
/// `chosen` is the current value.
pub fn menu_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    chosen: bool,
    highlighted: bool,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(COMPACT_HEIGHT + 4.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .px(px(8.))
        .rounded(px(CONTROL_RADIUS))
        .cursor_pointer()
        .when(highlighted, |row| {
            row.bg(rgba((theme.heading << 8) | 0x18))
                .text_color(rgb(theme.heading))
        })
        .child(div().whitespace_nowrap().child(label.into()))
        .child(
            div()
                .flex_none()
                .size(px(14.))
                .children(chosen.then(|| crate::icons::icon("check", 14., theme.accent))),
        )
}

/// Every hover hint. The component's default text is larger than the app's.
pub fn tooltip(label: impl Into<SharedString>) -> Tooltip {
    Tooltip::new(label.into()).text_size(ui_text(11.))
}

/// The panel of a hover card: richer than a `tooltip`, shown without a delay.
pub fn hover_card(theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w(px(260.))
        .m(px(8.))
        .p(px(10.))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(rgba((theme.heading << 8) | 0x18))
        .bg(rgb(theme.surface))
        .shadow_lg()
        .font_family(".SystemUIFont")
        .text_size(ui_text(11.))
        .line_height(ui_text(16.))
        .text_color(rgb(theme.text))
}

/// A keyboard-focusable action with an optional leading icon slot.
pub fn menu_action(
    id: impl Into<ElementId>,
    label: &'static str,
    glyph: &'static str,
    enabled: bool,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::MenuItem)
        .when(enabled, |el| el.tab_index(0))
        .h(px(26.))
        .rounded(px(4.))
        .px(px(6.))
        .flex()
        .items_center()
        .gap(px(7.))
        .child(div().w(px(15.)).when(!glyph.is_empty(), |el| {
            el.child(crate::icons::icon(glyph, 14., theme.muted))
        }))
        .child(label)
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(move |el| el.bg(rgb(theme.raised)))
        })
        .when(!enabled, |el| el.text_color(rgb(theme.muted)))
}
