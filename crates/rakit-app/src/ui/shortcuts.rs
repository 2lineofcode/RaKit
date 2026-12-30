use super::*;

/// A keystroke as `keybindings.json` writes it.
pub fn chord_of(keystroke: &Keystroke) -> String {
    let modifiers = &keystroke.modifiers;
    let mut parts: Vec<&str> = [
        ("cmd", modifiers.platform),
        ("ctrl", modifiers.control),
        ("alt", modifiers.alt),
        ("shift", modifiers.shift),
    ]
    .into_iter()
    .filter_map(|(name, held)| held.then_some(name))
    .collect();
    parts.push(&keystroke.key);
    parts.join("+")
}

pub fn shortcut(binding: KeyBinding) -> String {
    binding
        .keystrokes()
        .iter()
        .map(|key| {
            if cfg!(target_os = "linux") {
                rakit_core::keybindings::format_chord(&chord_of(key.inner()))
            } else {
                key.display(OperatingSystem::Mac).to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn keycap(label: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .flex_none()
        .rounded(px(CONTROL_RADIUS))
        .bg(rgb(theme.control))
        .px(px(8.))
        .py(px(2.))
        .text_size(ui_text(12.))
        .text_color(rgb(theme.secondary))
        .child(label.into())
}

/// Show the current shortcut for a control in its page context.
pub fn shortcut_hint(
    label: &str,
    action: &dyn Action,
    context: &str,
    window: &Window,
    _cx: &App,
) -> String {
    KeyContext::parse(context)
        .ok()
        .and_then(|context| {
            window.highest_precedence_binding_for_action_in_context(action, context)
        })
        .map_or_else(
            || label.to_owned(),
            |binding| format!("{label} ({})", shortcut(binding)),
        )
}
