use super::*;

/// The hover text of an action, with its key when it has one.
fn action_hint(id: &str, hint: &'static str) -> String {
    // Alt with a digit alone opens the app's pages, so these add Ctrl or ⌘.
    let key = match id {
        "accept-current" => Some("1"),
        "accept-incoming" => Some("2"),
        "accept-both" => Some("3"),
        "reset-conflict" => Some("0"),
        _ => None,
    };
    let chord = match key {
        Some(key) if cfg!(target_os = "macos") => format!(" (⌥⌘{key})"),
        Some(key) => format!(" (Ctrl+Alt+{key})"),
        None => String::new(),
    };
    format!("{}{chord}", t(hint))
}

impl GitPanel {
    /// An action on the result itself, drawn as an icon where room is short.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn edit_button(
        &self,
        compact: bool,
        id: &'static str,
        glyph: &'static str,
        label: &'static str,
        hint: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        if !compact {
            return self.action_button(id, label, hint, enabled, cx, run);
        }
        icon_button(id, glyph, action_hint(id, hint), Prefs::get(cx).theme)
            .size(px(ui::COMPACT_HEIGHT))
            .debug_selector(move || id.to_owned())
            .tab_index(0)
            .enabled(enabled)
            .when(enabled, |button| {
                button.on_click(cx.listener(move |panel, _, window, cx| run(panel, window, cx)))
            })
    }

    pub(super) fn action_button(
        &self,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let hint = action_hint(id, hint);
        ui::button(id, t(label), Prefs::get(cx).theme)
            .flex_none()
            .tooltip(move |window, cx| ui::tooltip(hint.clone()).build(window, cx))
            .debug_selector(move || id.to_owned())
            .tab_index(0)
            .enabled(enabled)
            .when(enabled, |button| {
                button.on_click(cx.listener(move |panel, _, window, cx| run(panel, window, cx)))
            })
    }

    pub(super) fn reload_bar(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        bar()
            .justify_end()
            .border_t_1()
            .border_color(rgb(theme.line))
            .child(self.action_button(
                "reload-conflict",
                "Reload",
                "Read the file and the index again",
                !self.busy,
                cx,
                |panel, window, cx| panel.reload(window, cx),
            ))
            .child(div().flex_1())
    }
}
