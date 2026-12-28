//! The dialog for what OpenSSH asks while logging in.

use super::Pane;
use crate::ui;
use gpui::prelude::*;
use gpui::*;
use gpui_component::input::{Escape, Input, InputEvent, InputState};
use rakit_core::{i18n::t, theme::Theme};
use rakit_terminal::ssh::askpass::{PromptKind, SshPrompt};
use zeroize::Zeroizing;

pub(super) struct PromptDialog {
    prompt: SshPrompt,
    /// Absent for a yes or no question.
    field: Option<Entity<InputState>>,
    focus: FocusHandle,
    _submit: Option<Subscription>,
}

impl Pane {
    /// Follow the terminal's pending question, and give its dialog the keyboard.
    pub(super) fn update_ssh_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self.terminal.ssh_prompt();
        if prompt.as_ref().map(|prompt| prompt.id)
            != self.ssh_prompt.as_ref().map(|dialog| dialog.prompt.id)
        {
            let had_keyboard = self
                .ssh_prompt
                .take()
                .is_some_and(|dialog| dialog.focus.contains_focused(window, cx));
            self.ssh_prompt = prompt.map(|prompt| {
                let field = (prompt.kind != PromptKind::Confirm)
                    .then(|| cx.new(|cx| InputState::new(window, cx).masked(true)));
                let submit = field.as_ref().map(|field| {
                    cx.subscribe_in(field, window, |pane, _, event, window, cx| {
                        if matches!(
                            event,
                            InputEvent::PressEnter {
                                secondary: false,
                                shift: false
                            }
                        ) {
                            pane.submit_ssh_prompt(window, cx);
                        }
                    })
                });
                PromptDialog {
                    prompt,
                    field,
                    focus: cx.focus_handle(),
                    _submit: submit,
                }
            });
            if had_keyboard && self.ssh_prompt.is_none() {
                self.focus.focus(window, cx);
            }
        }
        // Only from this pane's own controls: another pane keeps its keyboard.
        if let Some(dialog) = &self.ssh_prompt
            && (self.focus.is_focused(window) || self.composer.focus_handle(cx).is_focused(window))
        {
            match &dialog.field {
                Some(field) => field.focus_handle(cx).focus(window, cx),
                None => dialog.focus.focus(window, cx),
            }
        }
    }

    fn submit_ssh_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &self.ssh_prompt else {
            return;
        };
        let answer = match &dialog.field {
            Some(field) => Zeroizing::new(field.read(cx).value().to_string()),
            None => Zeroizing::new("yes".to_owned()),
        };
        if answer.is_empty() {
            return;
        }
        self.finish_ssh_prompt(Some(answer), window, cx);
    }

    fn finish_ssh_prompt(
        &mut self,
        answer: Option<Zeroizing<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dialog) = self.ssh_prompt.take() {
            self.terminal.answer_ssh_prompt(dialog.prompt.id, answer);
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn render_ssh_prompt(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.ssh_prompt.as_ref()?;
        let kind = dialog.prompt.kind;
        let new_host = dialog.prompt.text.contains("authenticity of host");
        let (glyph, title, action) = match kind {
            PromptKind::Confirm if new_host => {
                ("warning", "Trust this server?", "Trust and connect")
            }
            PromptKind::Confirm => ("warning", "Confirm SSH request", "Allow"),
            PromptKind::Password => ("key", "SSH password", "Connect"),
            PromptKind::Passphrase => ("key", "Key passphrase", "Unlock"),
            PromptKind::Secret => ("key", "SSH authentication", "Send"),
        };
        // The buttons answer OpenSSH's closing question.
        let message = dialog
            .prompt
            .text
            .lines()
            .filter(|line| !line.starts_with("Are you sure you want to continue"))
            .collect::<Vec<_>>()
            .join("\n");
        let field = dialog.field.as_ref().map(|field| {
            let focused = field.focus_handle(cx).is_focused(window);
            ui::text_field_control(
                Input::new(field).aria_label(t(title)),
                focused,
                None,
                Vec::new(),
                theme,
            )
        });
        let panel = ui::dialog(theme)
            .w(px(440.))
            .track_focus(&dialog.focus)
            // Escape in the field arrives as its action, elsewhere as a key. A
            // yes or no question has no Enter shortcut: a stray one must not
            // trust a host key.
            .capture_action(cx.listener(|pane, _: &Escape, window, cx| {
                cx.stop_propagation();
                pane.finish_ssh_prompt(None, window, cx);
            }))
            .on_key_down(cx.listener(|pane, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    pane.finish_ssh_prompt(None, window, cx);
                }
            }))
            .child(ui::dialog_header(glyph, t(title), theme))
            .child(div().child(message))
            .when(dialog.prompt.rejected, |panel| {
                panel.child(
                    div()
                        .text_color(rgb(theme.error))
                        .child(t("The password was not accepted. Try again.")),
                )
            })
            .children(field)
            .child(
                ui::dialog_footer(theme)
                    .child(
                        ui::dialog_button(
                            "ssh-prompt-cancel",
                            t("Cancel"),
                            ui::Kind::Plain,
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|pane, _, window, cx| {
                            pane.finish_ssh_prompt(None, window, cx);
                        })),
                    )
                    .child(
                        ui::dialog_button(
                            "ssh-prompt-send",
                            t(action),
                            ui::Kind::Primary,
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|pane, _, window, cx| {
                            pane.submit_ssh_prompt(window, cx);
                        })),
                    ),
            );
        Some(ui::scrim().child(panel).into_any_element())
    }
}
