use super::*;

impl DatabaseView {
    /// A labelled text field of the wizard.
    pub(super) fn wizard_field(
        &self,
        label: &'static str,
        state: &Entity<InputState>,
        window: &Window,
        cx: &App,
        theme: Theme,
    ) -> Div {
        let focused = state.focus_handle(cx).is_focused(window);
        let input = Input::new(state).aria_label(t(label)).disabled(self.busy);
        ui::dialog_field(
            t(label),
            ui::text_field_control(input, focused, None, Vec::new(), theme),
            theme,
        )
        .min_w_0()
    }

    pub(super) fn wizard_setup(
        &self,
        wizard: &Wizard,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id("database-wizard-setup")
            .flex()
            .flex_col()
            .gap(px(12.))
            .max_h((window.viewport_size().height - px(280.)).max(px(120.)))
            .overflow_y_scroll()
            .child(self.wizard_field("Connection name", &wizard.name, window, cx, theme))
            .child(if wizard.engine().is_some() {
                self.postgres_setup(wizard, theme, window, cx)
            } else {
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(
                        self.wizard_field("Database file", &wizard.file_display, window, cx, theme)
                            .flex_1(),
                    )
                    .child(
                        ui::dialog_button(
                            "database-wizard-file",
                            t("Choose File…"),
                            Kind::Plain,
                            !self.busy,
                            theme,
                        )
                        .h(px(ui::CONTROL_HEIGHT))
                        .track_focus(&wizard.file_focus)
                        .when(!self.busy, |choose| {
                            choose.on_click(
                                cx.listener(|view, _, window, cx| view.wizard_choose(window, cx)),
                            )
                        }),
                    )
            })
            .into_any_element()
    }
}
