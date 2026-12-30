use super::*;

pub fn icon_button(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    let label = label.into();
    icon_button_base(id, name, theme)
        .role(Role::Button)
        .aria_label(label.clone())
        .tooltip(move |window, cx| crate::ui::tooltip(label.clone()).build(window, cx))
}

/// Close button shared by compact tab and dialog headers.
pub fn compact_close(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    icon_button(id, "x", label, theme).size(px(COMPACT_HEIGHT))
}

/// A named action floating over content, such as a jump in the terminal. The
/// caller places it and attaches the click.
pub fn floating_pill(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .occlude()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(5.))
        .h(px(COMPACT_HEIGHT))
        .pl(px(8.))
        .pr(px(10.))
        .rounded_full()
        .border_1()
        .border_color(rgba((theme.heading << 8) | 0x18))
        .bg(rgb(theme.surface))
        .shadow_md()
        .cursor_pointer()
        .font_family(".SystemUIFont")
        .text_size(ui_text(11.))
        .line_height(ui_text(16.))
        .text_color(rgb(theme.secondary))
        .hover(move |pill| pill.bg(rgb(theme.raised)).text_color(rgb(theme.text)))
        .child(crate::icons::icon(name, 12., theme.secondary))
        .child(label)
}

/// An [`icon_button`] that stays highlighted while its mode is on.
pub fn icon_toggle(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    on: bool,
    theme: Theme,
) -> Stateful<Div> {
    icon_button(id, name, label, theme)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .when(on, |button| button.bg(rgb(theme.accent_soft)))
}

/// A row action with a visible edge, for tables whose actions must stand out.
pub fn outlined(button: Stateful<Div>, theme: Theme) -> Stateful<Div> {
    button
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.surface))
}

pub fn icon_button_base(
    id: impl Into<ElementId>,
    name: &'static str,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(CONTROL_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CONTROL_RADIUS))
        .cursor_pointer()
        .hover(move |item| item.bg(rgb(theme.raised)))
        .child(crate::icons::icon(name, 16., theme.secondary))
}

/// A toolbar action with an icon and a name. The caller attaches the click.
pub fn action_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: impl Into<SharedString>,
    color: u32,
    theme: Theme,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .flex_none()
        .h(px(COMPACT_HEIGHT + 2.))
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(transparent_black())
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .text_size(ui_text(11.))
        .text_color(rgb(color))
        .hover(move |button| button.bg(rgb(theme.raised)))
        .focus_visible(move |button| button.border_color(rgb(theme.heading)))
        .child(crate::icons::icon(glyph, 14., color))
        .child(label)
}

/// The default button: a soft fill without a border.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    base(id, label.into())
        .bg(rgb(theme.control))
        .text_color(rgb(theme.secondary))
        .hover(move |button| button.bg(rgb(theme.raised)).text_color(rgb(theme.heading)))
}

/// The one main action of a dialog or form.
pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    base(id, label.into())
        .bg(rgb(theme.accent))
        .text_color(rgb(theme.accent_contrast))
        .font_weight(FontWeight::MEDIUM)
        .hover(|button| button.opacity(0.9))
}

pub(super) fn base(id: impl Into<ElementId>, label: SharedString) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(CONTROL_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .px(px(12.))
        .rounded(px(CONTROL_RADIUS))
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label.clone())
        .child(label)
}

pub trait Enabled: Styled + Sized {
    /// Dim a control whose action is not available. The handler still has to
    /// ignore the click.
    fn enabled(self, enabled: bool) -> Self {
        if enabled {
            self
        } else {
            self.opacity(0.45).cursor_default()
        }
    }
}

impl Enabled for Stateful<Div> {}

/// An on/off switch. The caller attaches the click handler.
pub fn toggle(id: impl Into<ElementId>, on: bool, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(32.))
        .h(px(18.))
        .flex()
        .items_center()
        .px(px(1.))
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |track| track.border_color(rgb(theme.heading)))
        .rounded_full()
        .bg(rgb(if on {
            theme.accent
        } else {
            theme.control_border
        }))
        .when(on, |track| track.justify_end())
        .cursor_pointer()
        .role(Role::Switch)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .child(
            div()
                .relative()
                .size(px(14.))
                .rounded_full()
                .bg(rgb(theme.accent_contrast))
                // A new id on each change replays the slide from the other side.
                .with_animation(
                    ("knob", usize::from(on)),
                    crate::motion::timing(160),
                    move |knob, delta| {
                        let from = if on { -14. } else { 14. };
                        knob.left(px(from * (1. - delta)))
                    },
                ),
        )
}

/// A labeled switch for forms. Attach the action to the switch before rendering.
pub fn toggle_row(label: &'static str, switch: Stateful<Div>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(div().flex_1().child(label))
        .child(switch.aria_label(label))
}

pub fn checkbox(id: impl Into<ElementId>, label: &'static str, on: bool, theme: Theme) -> Checkbox {
    Checkbox::new(id)
        .accessibility_label(label)
        .checked(on)
        .small()
        .text_size(ui_text(12.))
        .child(
            div()
                // The component's own label is larger than the app's text.
                .text_size(ui_text(12.))
                .text_color(rgb(theme.muted))
                .child(label),
        )
}

/// A checkbox that selects a table row; `label` is read out, not drawn.
pub fn select_box(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    theme: Theme,
) -> Checkbox {
    Checkbox::new(id)
        .accessibility_label(label.into())
        .checked(on)
        .small()
        .text_color(rgb(theme.muted))
}

/// A small on/off choice beside a form field, such as NULL or a column flag.
/// Attach the click handler only when `enabled`.
pub fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    enabled: bool,
    theme: Theme,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .flex_none()
        .h(px(COMPACT_HEIGHT))
        .flex()
        .items_center()
        .px(px(8.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(rgb(if on {
            theme.accent
        } else {
            theme.control_border
        }))
        .when(on, |chip| chip.bg(rgb(theme.accent_soft)))
        .text_size(ui_text(11.))
        .text_color(rgb(if on { theme.accent } else { theme.secondary }))
        .when(enabled, |chip| {
            chip.cursor_pointer()
                .tab_index(0)
                .focus_visible(move |chip| chip.border_color(rgb(theme.heading)))
        })
        .when(!enabled, |chip| chip.opacity(0.6))
        .child(label)
}

/// Compact action embedded in a line of text or a diff hunk.
pub fn inline_action(id: impl Into<ElementId>, label: String, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_none()
        .cursor_pointer()
        .px(px(6.))
        .rounded(px(4.))
        .text_size(ui_text(11.))
        .text_color(rgb(theme.accent))
        .hover(move |item| item.bg(rgb(theme.raised)))
        .child(label)
}
