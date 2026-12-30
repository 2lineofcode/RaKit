use super::*;

impl DatabaseView {
    /// The whole dialog body, including its own footer.
    pub(in crate::database) fn wizard_body(
        &self,
        wizard: &Wizard,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut steps = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .pb(px(12.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted));
        let first = usize::from(wizard.previous.is_some());
        for (index, (step, label)) in STEPS.into_iter().skip(first).enumerate() {
            if index > 0 {
                steps = steps.child(div().w(px(20.)).h(px(1.)).bg(rgb(theme.line)));
            }
            let current = step == wizard.step;
            let done = step < wizard.step;
            let mark = div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(18.))
                .rounded_full()
                .font_weight(FontWeight::SEMIBOLD)
                .map(|mark| {
                    if current {
                        mark.bg(rgb(theme.accent))
                            .text_color(rgb(theme.accent_contrast))
                    } else {
                        mark.bg(rgb(theme.control))
                    }
                })
                .map(|mark| {
                    if done {
                        mark.child(icon("check", 11., theme.accent))
                    } else {
                        mark.child((index + 1).to_string())
                    }
                });
            steps = steps.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(current, |step| {
                        step.font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.heading))
                    })
                    .child(mark)
                    .child(t(label)),
            );
        }
        let button = |id: &'static str, label: &'static str, kind: Kind, enabled: bool| {
            ui::dialog_button(id, t(label), kind, enabled, theme)
        };
        let cancel = button("database-wizard-cancel", "Cancel", Kind::Plain, !self.busy).when(
            !self.busy,
            |cancel| {
                cancel.on_click(cx.listener(|view, _, window, cx| view.close_dialog(window, cx)))
            },
        );
        let back = |to: Step, cx: &mut Context<Self>| {
            button("database-wizard-back", "Back", Kind::Plain, !self.busy).when(
                !self.busy,
                |back| {
                    back.on_click(
                        cx.listener(move |view, _, window, cx| view.wizard_go(to, window, cx)),
                    )
                },
            )
        };
        let body = div().flex().flex_col().gap(px(12.)).child(steps);
        match wizard.step {
            Step::Driver => {
                let picked = wizard.picked && wizard.matches_driver(wizard.driver, cx);
                body.child(self.driver_picker(wizard, theme, window, cx))
                    .child(ui::dialog_footer(theme).child(cancel).child(
                        button("database-wizard-next", "Next", Kind::Primary, picked).when(
                            picked,
                            |next| {
                                next.on_click(cx.listener(|view, _, window, cx| {
                                    view.wizard_go(Step::Setup, window, cx)
                                }))
                            },
                        ),
                    ))
            }
            step => {
                let logo = driver_logo(wizard.engine(), 18.);
                let heading = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(ui_text(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.heading))
                    .when(step == Step::Review, |heading| {
                        heading.track_focus(&wizard.review_focus)
                    })
                    .child(logo)
                    .child(driver_label(wizard.driver));
                let content = if step == Step::Setup {
                    self.wizard_setup(wizard, theme, window, cx)
                } else {
                    wizard.review(theme, cx)
                };
                let (message, tone) = match self.dialog_error {
                    Some(error) => (t(error), theme.error),
                    None if self.busy => (t("Working…"), theme.muted),
                    None if wizard.tested && step == Step::Setup => {
                        (t("Connection successful."), theme.success)
                    }
                    None => ("", theme.muted),
                };
                let postgres = wizard.engine().is_some();
                let ready = if postgres {
                    wizard.server_target(cx).is_ok()
                } else {
                    wizard.path.is_some()
                };
                let mut actions = ui::dialog_footer(theme);
                if step == Step::Setup {
                    actions = actions.child(
                        button(
                            "database-wizard-test",
                            "Test Connection",
                            Kind::Plain,
                            !self.busy && ready,
                        )
                        .mr_auto()
                        .when(!self.busy && ready, |test| {
                            test.on_click(cx.listener(move |view, _, _, cx| {
                                if postgres {
                                    view.test_wizard_postgres(cx);
                                } else {
                                    view.wizard_test(cx);
                                }
                            }))
                        }),
                    );
                }
                if step == Step::Review {
                    actions = actions.child(back(Step::Setup, cx));
                } else if !wizard.editing() {
                    actions = actions.child(back(Step::Driver, cx));
                }
                actions = actions.child(cancel);
                let enabled = !self.busy && ready;
                if postgres && step == Step::Review {
                    actions = actions.child(
                        button("database-wizard-save", "Save", Kind::Plain, enabled).when(
                            enabled,
                            |save| {
                                save.on_click(cx.listener(|view, _, window, cx| {
                                    view.save_wizard_postgres(false, window, cx)
                                }))
                            },
                        ),
                    );
                }
                let submit = if step == Step::Setup {
                    "Review"
                } else if postgres {
                    "Save & Connect"
                } else {
                    "Save & Open"
                };
                actions = actions.child(
                    button("database-wizard-submit", submit, Kind::Primary, enabled).when(
                        enabled,
                        |submit| {
                            submit.on_click(
                                cx.listener(|view, _, window, cx| view.wizard_next(window, cx)),
                            )
                        },
                    ),
                );
                body.child(heading)
                    .child(content)
                    .when(!message.is_empty(), |body| {
                        body.child(
                            div()
                                .flex()
                                .justify_end()
                                .text_size(ui_text(11.))
                                .text_color(rgb(tone))
                                .child(message),
                        )
                    })
                    .child(actions)
            }
        }
    }
}
