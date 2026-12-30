use super::*;

impl Pane {
    /// The options of a question being typed, among the composer's chips.
    pub(in crate::pane) fn ai_chips(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        if !self.composer.read(cx).value().starts_with("?? ") {
            return Vec::new();
        }
        let local = self
            .ai
            .scope
            .as_ref()
            .is_some_and(|scope| scope.remote == 0);
        let toggle = |id: &'static str, label: &'static str, on: bool| {
            crate::ui::chip(id, label, on, true, theme)
                .whitespace_nowrap()
                .debug_selector(move || id.into())
        };
        let mut chips = vec![
            toggle("ai-context", t("Terminal context"), self.ai.context).on_click(cx.listener(
                |pane, _, _, cx| {
                    pane.ai.context = !pane.ai.context;
                    if !pane.ai.context {
                        pane.ai.share_project = false;
                    }
                    cx.notify();
                },
            )),
        ];
        if local && self.ai.context {
            chips.push(
                toggle("ai-project", t("Project snippets"), self.ai.share_project).on_click(
                    cx.listener(|pane, _, _, cx| {
                        pane.ai.share_project = !pane.ai.share_project;
                        cx.notify();
                    }),
                ),
            );
        }
        chips
    }

    pub(in crate::pane) fn render_ai(
        &self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ai.review.as_ref()?;
        Some(
            div()
                .flex_none()
                .px(px(14.))
                .py(px(8.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .text_size(ui_text(12.))
                .text_color(rgb(theme.text))
                .flex()
                .flex_col()
                .gap_2()
                .when_some(self.ai.review.clone(), |panel, (request, editor)| {
                    panel
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(div().min_w_0().truncate().child(request.question.clone()))
                                .child(icon_button("close-ai", "x", t("Cancel"), theme).on_click(
                                    cx.listener(|pane, _, window, cx| {
                                        pane.ai.review = None;
                                        pane.composer.focus_handle(cx).focus(window, cx);
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(
                            div()
                                .text_color(rgb(theme.secondary))
                                .child(t("Review terminal context before sending")),
                        )
                        .child(crate::ui::text_area_control(
                            Textarea::new(&editor).aria_label(t("Terminal context")),
                            editor.focus_handle(cx).is_focused(window),
                            theme,
                        ))
                        .child(
                            div().flex().child(
                                crate::ui::action_button(
                                    "send-ai",
                                    "arrow-up",
                                    t("Send to AI"),
                                    theme.accent,
                                    theme,
                                )
                                .on_click(cx.listener(
                                    move |pane, _, window, cx| {
                                        let mut request = request.clone();
                                        let text = editor.read(cx).value();
                                        if text.len() > 4096
                                            || text.chars().any(|ch| {
                                                ch.is_control() && !matches!(ch, '\n' | '\r' | '\t')
                                            })
                                        {
                                            pane.composer_error =
                                                Some("Review text must be at most 4 KiB.");
                                            cx.notify();
                                            return;
                                        }
                                        request.excerpt = text.to_string();
                                        pane.composer.focus_handle(cx).focus(window, cx);
                                        pane.send_manual_ai(request, None, window, cx);
                                    },
                                )),
                            ),
                        )
                })
                .into_any_element(),
        )
    }
}
