//! Linux has no native GPUI prompt. Use the same theme and controls as other dialogs.
use super::*;

pub fn install_prompts(cx: &mut App) {
    cx.set_prompt_builder(|level, title, detail, answers, handle, window, cx| {
        let view = cx.new(|cx| Confirmation {
            title: title.to_owned(),
            detail: detail.map(str::to_owned),
            answers: answers.to_vec(),
            warning: !matches!(level, PromptLevel::Info),
            focus: cx.focus_handle(),
        });
        handle.with_view(view, window, cx)
    });
}

struct Confirmation {
    title: String,
    detail: Option<String>,
    answers: Vec<PromptButton>,
    warning: bool,
    focus: FocusHandle,
}

impl EventEmitter<PromptResponse> for Confirmation {}

impl Focusable for Confirmation {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Confirmation {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = crate::prefs::Prefs::get(cx).theme;
        let actions = self.answers.iter().enumerate().map(|(i, answer)| {
            let kind = if i == 0 {
                Kind::Plain
            } else if self.warning {
                Kind::Danger
            } else {
                Kind::Primary
            };
            dialog_button(
                ("prompt-answer", i),
                answer.label().clone(),
                kind,
                true,
                theme,
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(PromptResponse(i));
            }))
        });
        // Every RaKit prompt puts the non-destructive cancel action first.
        scrim()
            .id("prompt-scrim")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|_, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => cx.emit(PromptResponse(0)),
                    "tab" if event.keystroke.modifiers.shift => window.focus_prev(cx),
                    "tab" => window.focus_next(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PromptResponse(0))))
            .child(
                dialog(theme)
                    .id("confirmation")
                    .role(Role::AlertDialog)
                    .aria_label(self.title.clone())
                    .w(px(420.))
                    .max_h_full()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("prompt-content")
                            .min_h_0()
                            .w_full()
                            .overflow_scroll()
                            .whitespace_normal()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.title.clone()),
                            )
                            .children(self.detail.clone().map(|detail| {
                                div()
                                    .mt(px(12.))
                                    .text_color(rgb(theme.secondary))
                                    .child(detail)
                            })),
                    )
                    .child(dialog_footer(theme).flex_none().children(actions)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{install_prompts, shortcut};
    use gpui::{KeyBinding, PromptLevel, TestAppContext};

    #[gpui::test]
    fn linux_confirmation_cancels_and_restores_focus(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::prefs::Prefs::new(Default::default()));
            install_prompts(cx);
        });
        let (_, cx) = cx.add_window_view(|_, _| gpui::Empty);
        let (focus, mut answer) = cx.update(|window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let answer = window.prompt(
                PromptLevel::Info,
                "Import",
                Some(&"hostname proxyjump ".repeat(50)),
                &["Cancel", "Import"],
                cx,
            );
            (focus, answer)
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(answer.try_recv().unwrap(), Some(0));
        cx.update(|window, _| assert!(focus.is_focused(window)));
        assert_eq!(
            shortcut(KeyBinding::new(
                "cmd-shift-d",
                crate::workspace::SplitDown,
                None
            )),
            "Super+Shift+D"
        );
    }
}
