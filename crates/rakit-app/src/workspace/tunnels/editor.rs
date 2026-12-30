use super::*;
use gpui_kit::component::{
    IndexPath,
    searchable_list::SearchableListItem,
    select::{SearchableVec, Select, SelectState},
};

type HostChoice = SelectState<SearchableVec<HostOption>>;

#[derive(Clone)]
struct HostOption {
    id: i64,
    label: SharedString,
}

impl SearchableListItem for HostOption {
    type Value = i64;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &i64 {
        &self.id
    }
}

pub(super) struct Editor {
    id: i64,
    /// Name, local port, destination host, destination port.
    fields: [Entity<InputState>; 4],
    host: Entity<HostChoice>,
    _submit: Vec<Subscription>,
}

impl Editor {
    pub(super) fn name_focus(&self, cx: &App) -> FocusHandle {
        self.fields[0].focus_handle(cx)
    }
}

impl TunnelsView {
    pub(super) fn start_edit(
        &mut self,
        tunnel: Option<Tunnel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editable() || self.editor.is_some() {
            return;
        }
        let Some(first) = self.hosts.first() else {
            return;
        };
        let tunnel = tunnel.unwrap_or_else(|| Tunnel {
            id: 0,
            host_id: first.id,
            label: String::new(),
            local_port: 15432,
            remote_host: "localhost".into(),
            remote_port: 5432,
        });
        cx.stop_active_drag(window);
        self.opener = window.focused(cx);
        self.form_error = None;
        let fields = [
            tunnel.label,
            tunnel.local_port.to_string(),
            tunnel.remote_host,
            tunnel.remote_port.to_string(),
        ]
        .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)));
        let submit = fields
            .iter()
            .map(|input| {
                cx.subscribe_in(input, window, |view, _, event, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false
                        }
                    ) {
                        view.save(window, cx);
                    }
                })
            })
            .collect();
        let choices: Vec<HostOption> = self
            .hosts
            .iter()
            .map(|host| HostOption {
                id: host.id,
                label: format!("{} · {}", host.label, crate::workspace::ssh::endpoint(host)).into(),
            })
            .collect();
        let selected = choices.iter().position(|host| host.id == tunnel.host_id);
        let host = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(choices),
                selected.map(IndexPath::new),
                window,
                cx,
            )
        });
        fields[0].focus_handle(cx).focus(window, cx);
        self.editor = Some(Editor {
            id: tunnel.id,
            fields,
            host,
            _submit: submit,
        });
        cx.notify();
    }

    pub(super) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.editor = None;
        self.form_error = None;
        if let Some(opener) = self.opener.take() {
            opener.focus(window, cx);
        } else {
            self.focus_list(window, cx);
        }
        cx.notify();
    }

    /// Close after a successful write, leaving the keyboard alone if it is elsewhere.
    fn finish_dialog(
        &mut self,
        result: Result<(), &'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(()) if self.focus.contains_focused(window, cx) => {
                self.close_dialog(window, cx);
            }
            Ok(()) => {
                self.editor = None;
                self.opener = None;
            }
            Err(error) => self.form_error = Some(error),
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let [label, local, remote_host, remote] = editor
            .fields
            .each_ref()
            .map(|input| input.read(cx).value().trim().to_string());
        // Zero fails the backend's validation with the matching message.
        let tunnel = Tunnel {
            id: editor.id,
            host_id: editor.host.read(cx).selected_value().copied().unwrap_or(0),
            label,
            local_port: local.parse().unwrap_or(0),
            remote_host,
            remote_port: remote.parse().unwrap_or(0),
        };
        self.run(
            window,
            cx,
            move |tunnels| tunnels.save(tunnel).map(drop),
            Self::finish_dialog,
        );
    }

    pub(super) fn render_dialog(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let editor = self.editor.as_ref()?;
        let error = self
            .form_error
            .map(|error| div().text_color(rgb(theme.warning)).child(t(error)));
        let cancel = button("cancel-tunnel-dialog", t("Cancel"), false, theme)
            .on_click(cx.listener(|view, _, window, cx| view.close_dialog(window, cx)));
        let [name, local, remote_host, remote] = &editor.fields;
        let panel = dialog(window, theme)
            .child(
                dialog_heading(
                    "plug",
                    t(if editor.id == 0 {
                        "New tunnel"
                    } else {
                        "Edit tunnel"
                    }),
                    theme,
                )
                .child(
                    dialog_close("close-tunnel-dialog", theme)
                        .on_click(cx.listener(|view, _, window, cx| view.close_dialog(window, cx))),
                ),
            )
            .child(field(t("Name"), name, window, cx, theme))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.secondary))
                            .child(t("SSH host")),
                    )
                    .child(
                        Select::new(&editor.host)
                            .accessibility_label(t("SSH host"))
                            .disabled(self.busy),
                    ),
            )
            .child(field(t("Local port"), local, window, cx, theme))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(
                        field(t("Destination host"), remote_host, window, cx, theme)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(field(t("Port"), remote, window, cx, theme).w(px(110.))),
            )
            .child(note(
                t("Destination is reached from the SSH server."),
                theme,
            ))
            .children(error)
            .child(
                dialog_actions(theme).child(cancel).child(
                    button(
                        "save-tunnel",
                        t(if self.busy {
                            "Saving…"
                        } else {
                            "Save tunnel"
                        }),
                        true,
                        theme,
                    )
                    .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                ),
            );
        // Not `on_mouse_down_out`: the host list opens outside the panel.
        Some(
            backdrop()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|view, _, window, cx| view.close_dialog(window, cx)),
                )
                .child(panel.occlude().dialog_in("ssh-tunnel-dialog")),
        )
    }
}
