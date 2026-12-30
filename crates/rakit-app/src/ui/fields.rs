use super::*;

/// The single-line text field: a soft fill that becomes one accent border when
/// focused. Option buttons sit inside it, after the text.
pub fn text_field(
    input: &Entity<InputState>,
    label: impl Into<SharedString>,
    icon: Option<&'static str>,
    trailing: Vec<AnyElement>,
    window: &Window,
    cx: &App,
    theme: Theme,
) -> Div {
    let focused = input.focus_handle(cx).is_focused(window);
    text_field_control(
        Input::new(input).aria_label(label),
        focused,
        icon,
        trailing,
        theme,
    )
}

pub fn text_field_control(
    input: Input,
    focused: bool,
    icon: Option<&'static str>,
    trailing: Vec<AnyElement>,
    theme: Theme,
) -> Div {
    div()
        .h(px(CONTROL_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .gap(px(2.))
        .pl(px(8.))
        .pr(px(3.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(rgb(if focused { theme.accent } else { theme.control }))
        .bg(rgb(if focused {
            theme.terminal.background
        } else {
            theme.control
        }))
        .text_size(ui_text(12.))
        .children(icon.map(|name| crate::icons::icon(name, 14., theme.muted)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                // The component's own text is larger than the app's.
                .child(input.small().appearance(false).text_size(ui_text(12.))),
        )
        .children(trailing)
}

/// A [`text_field`] under its label, for forms.
pub fn form_field(
    label: &'static str,
    state: &Entity<InputState>,
    disabled: bool,
    window: &Window,
    cx: &App,
    theme: Theme,
) -> Div {
    let label = rakit_core::i18n::t(label);
    let focused = state.focus_handle(cx).is_focused(window);
    let input = Input::new(state).aria_label(label).disabled(disabled);
    let field = text_field_control(input, focused, None, Vec::new(), theme);
    dialog_field(label, field, theme)
}

/// A multi-line form input without a label.
pub fn form_area(
    state: &Entity<TextareaState>,
    disabled: bool,
    window: &Window,
    cx: &App,
    theme: Theme,
) -> Div {
    let focused = state.focus_handle(cx).is_focused(window);
    text_area_control(Textarea::new(state).disabled(disabled), focused, theme)
        .text_size(ui_text(12.))
}

/// Multi-line input with the same focus border and fill as the text field.
pub fn text_area_control(input: Textarea, focused: bool, theme: Theme) -> Div {
    div()
        .py(px(2.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(rgb(if focused { theme.accent } else { theme.control }))
        .bg(rgb(if focused {
            theme.terminal.background
        } else {
            theme.control
        }))
        .child(input.appearance(false))
}

/// The current value of a setting that opens a list of choices: a soft fill with
/// the value and a chevron.
pub fn value_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    open: bool,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex_none()
        .h(px(CONTROL_HEIGHT))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .px(px(10.))
        .rounded(px(CONTROL_RADIUS))
        .cursor_pointer()
        .role(Role::Button)
        .bg(rgb(if open { theme.raised } else { theme.control }))
        .hover(move |button| button.bg(rgb(theme.raised)))
        .child(div().min_w_0().truncate().child(label.into()))
        .child(crate::icons::icon("chevron-down", 12., theme.muted))
}
