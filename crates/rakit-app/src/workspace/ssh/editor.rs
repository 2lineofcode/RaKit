use super::*;

impl Vault {
    pub(super) fn start_edit(
        &mut self,
        host: Option<&Host>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.writable || self.pending || self.editor.is_some() || self.removing.is_some() {
            return;
        }
        cx.stop_active_drag(window);
        self.opener = window.focused(cx);
        let empty = Host::default();
        let host = host.unwrap_or(&empty);
        let fields = [
            (t("Optional display name"), host.label.clone()),
            ("server.example.com", host.address.clone()),
            (t("Username"), host.username.clone()),
            (
                "22",
                host.port.map(|port| port.to_string()).unwrap_or_default(),
            ),
        ]
        .map(|(placeholder, value)| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        });
        let has_password = host.has_native_password() || host.has_old_native_password();
        let password = (host.credential_ref.is_none() || has_password).then(|| {
            let placeholder = if host.has_old_native_password() {
                t("Re-enter the SSH password to save it locally")
            } else if host.has_native_password() {
                t("Leave blank to keep the saved password")
            } else {
                t("Enter SSH password")
            };
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .masked(true)
            })
        });
        let submit = fields
            .iter()
            .chain(password.iter())
            .map(|input| {
                cx.subscribe_in(input, window, |vault, _, event, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false
                        }
                    ) {
                        vault.save(window, cx);
                    }
                })
            })
            .collect();
        fields[0].focus_handle(cx).focus(window, cx);
        self.status = None;
        self.editor = Some(Editor {
            id: host.id,
            fields,
            password,
            has_password,
            clear_password: false,
            _submit: submit,
        });
        cx.notify();
    }

    pub(super) fn ask_remove(&mut self, host: Host, window: &mut Window, cx: &mut Context<Self>) {
        if !self.writable || self.pending || self.editor.is_some() || self.removing.is_some() {
            return;
        }
        cx.stop_active_drag(window);
        self.opener = window.focused(cx);
        self.status = None;
        self.removing = Some(host);
        self.cancel_focus.focus(window, cx);
        cx.notify();
    }

    /// Discard the open dialog, including any unsaved password input.
    pub(super) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.editor = None;
        self.removing = None;
        self.status = None;
        match self.opener.take() {
            Some(opener) if opener != self.focus => opener.focus(window, cx),
            _ => self.focus_home(window, cx),
        }
        cx.notify();
    }

    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let [label, address, username, port] = editor
            .fields
            .each_ref()
            .map(|input| input.read(cx).value().trim().to_string());
        let port = if port.is_empty() {
            None
        } else if let Ok(port @ 1..) = port.parse::<u16>() {
            Some(port)
        } else {
            self.status = Some("SSH port must be between 1 and 65535.");
            cx.notify();
            return;
        };
        let mut password = zeroize::Zeroizing::new(Vec::new());
        if let Some(input) = &editor.password {
            let value = input.read(cx).value();
            password.extend_from_slice(value.as_bytes());
        }
        let clear = editor.clear_password;
        let host = Host {
            id: editor.id,
            label,
            address,
            username,
            port,
            credential_ref: None,
        };
        self.write(window, cx, move |data| {
            ssh::save(data, host, &password, clear, &PasswordFiles::new(data))
        });
    }

    pub(super) fn render_dialog(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let status = self
            .status
            .map(|status| div().text_color(rgb(theme.warning)).child(t(status)));
        let cancel = button("cancel-ssh-dialog", t("Cancel"), false, theme)
            .on_click(cx.listener(|vault, _, window, cx| vault.close_dialog(window, cx)));
        let panel = if let Some(editor) = &self.editor {
            let [name, host, username, port] = &editor.fields;
            let title = t(if editor.id == 0 {
                "New host"
            } else {
                "Edit host"
            });
            dialog(window, theme)
                .child(dialog_heading("server", title, theme).child(
                    dialog_close("close-ssh-dialog", theme).on_click(
                        cx.listener(|vault, _, window, cx| vault.close_dialog(window, cx)),
                    ),
                ))
                .child(field(t("Name"), name, window, cx, theme))
                .child(field(t("Host"), host, window, cx, theme))
                .child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(
                            field(t("Username"), username, window, cx, theme)
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(field(t("Port"), port, window, cx, theme).w(px(110.))),
                )
                .children(
                    editor
                        .password
                        .as_ref()
                        .map(|input| field(t("Password"), input, window, cx, theme)),
                )
                .children(editor.has_password.then(|| {
                    crate::ui::checkbox(
                        "clear-ssh-password",
                        t("Remove saved password"),
                        editor.clear_password,
                        theme,
                    )
                    .on_click(cx.listener(|vault, checked: &bool, _, cx| {
                        if let Some(editor) = &mut vault.editor {
                            editor.clear_password = *checked;
                            cx.notify();
                        }
                    }))
                }))
                .when(editor.password.is_some(), |form| {
                    form.child(note(
                        t("Saved in a local file readable only by your account."),
                        theme,
                    ))
                })
                .children(status)
                .child(
                    actions(theme).child(cancel).child(
                        button(
                            "save-ssh-host",
                            t(if self.pending {
                                "Saving…"
                            } else {
                                "Save host"
                            }),
                            true,
                            theme,
                        )
                        .on_click(cx.listener(|vault, _, window, cx| vault.save(window, cx))),
                    ),
                )
        } else {
            let host = self.removing.as_ref()?;
            dialog(window, theme)
                .child(dialog_heading("trash", t("Remove host?"), theme))
                .child(host.label.clone())
                .child(note(t("Also removes the saved password."), theme))
                .children(status)
                .child(
                    actions(theme)
                        .child(cancel.track_focus(&self.cancel_focus.clone().tab_stop(true)))
                        .child(
                            dialog_button(
                                "confirm-ssh-remove",
                                t("Remove host"),
                                Kind::Danger,
                                true,
                                theme,
                            )
                            .on_click(cx.listener(|vault, _, window, cx| vault.remove(window, cx))),
                        ),
                )
        };
        Some(
            backdrop().child(
                panel
                    .on_mouse_down_out(
                        cx.listener(|vault, _, window, cx| vault.close_dialog(window, cx)),
                    )
                    .dialog_in("ssh-dialog"),
            ),
        )
    }
}
