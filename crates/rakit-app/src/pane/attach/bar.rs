use super::*;

impl Pane {
    /// The bar under a running CLI agent: its logo, actions and folder.
    pub(in crate::pane) fn render_agent_bar(
        &self,
        place: Option<String>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shell = self.terminal.shell_context();
        if !shell.busy || !Prefs::get(cx).settings.agent_bar {
            return None;
        }
        let name = self.detected_agent()?;
        let action = |id: &'static str, glyph, label: &'static str| {
            crate::ui::action_button(id, glyph, label, theme.secondary, theme)
        };
        // Errors and uploads belong here: the composer that usually shows them is away.
        let status = self.attachment_error.clone().or_else(|| {
            self.attachment_upload
                .is_some()
                .then(|| t("Uploading files…").to_owned())
        });
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(6.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.panel))
                .text_size(ui_text(11.))
                .child(
                    div()
                        .id("agent-logo")
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(22.))
                        .mr(px(4.))
                        .rounded(px(5.))
                        .bg(rgb(theme.accent_soft))
                        .tooltip(move |window, cx| crate::ui::tooltip(name).build(window, cx))
                        .child(icon(agent_icon(name), 13., theme.accent)),
                )
                .child(
                    action("attach-image", "attach", t("Attach image"))
                        .on_click(cx.listener(|this, _, window, cx| this.pick_image(window, cx))),
                )
                // Explorer and Git read this Mac or the SSH session, like their
                // shortcuts. The floating window has neither.
                .children((!self.floating).then(|| {
                    action("agent-explorer", "files", t("Explorer")).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(ToggleExplorer), cx)
                    })
                }))
                .children((!self.floating).then(|| {
                    action("agent-changes", "file-diff", t("Git Changes"))
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleGit), cx))
                }))
                .children(status.map(|status| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(theme.warning))
                        .child(status)
                }))
                .children(place.map(|place| {
                    div()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .gap(px(5.))
                        .ml_auto()
                        .text_color(rgb(theme.muted))
                        .child(icon("folder", 12., theme.muted))
                        .child(div().truncate().child(place))
                }))
                .into_any_element(),
        )
    }
}
