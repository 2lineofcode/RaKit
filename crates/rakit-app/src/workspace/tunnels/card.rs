use super::*;

#[derive(Clone)]
struct DragTunnel {
    id: i64,
    index: usize,
    label: SharedString,
}

impl Render for DragTunnel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        div()
            .px(px(10.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(rgb(theme.raised))
            .text_color(rgb(theme.text))
            .text_size(ui_text(12.))
            .child(self.label.clone())
    }
}
impl TunnelsView {
    pub(super) fn render_card(
        &self,
        row: &Snapshot,
        index: usize,
        columns: u16,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let modal = self.dialog_open();
        let tunnel = &row.tunnel;
        let id = tunnel.id;
        let key = id as usize;
        let running = active(row.status);
        let host = self.hosts.iter().find(|host| host.id == tunnel.host_id);
        let destination = format!("{}:{}", tunnel.remote_host, tunnel.remote_port);
        let port = tunnel.local_port;
        let link = row.status == Status::Running && self.load_error.is_none() && !self.busy;
        let sortable = !modal && self.can_reorder(cx);
        let can_toggle =
            !self.busy && (running || (self.ready && self.load_error.is_none())) && !modal;
        let can_change = self.editable() && !running && !modal;
        let ring = move |item: StyleRefinement| item.border_color(rgb(theme.accent));
        let (status, color) = match row.status {
            Status::Running => ("Running", theme.success),
            Status::Starting => ("Connecting…", theme.accent),
            Status::Failed => ("Failed", theme.error),
            Status::Stopped => ("Stopped", theme.secondary),
        };
        let drag = DragTunnel {
            id,
            index,
            label: tunnel.label.clone().into(),
        };
        let edit = tunnel.clone();

        let action = |element: Stateful<Div>, enabled: bool| {
            element
                .size(px(26.))
                .border_1()
                .border_color(transparent_black())
                .focus_visible(ring)
                .tab_index(0)
                .tab_stop(!modal && enabled)
                .when(!enabled, |button| button.opacity(0.4).cursor_default())
        };

        let address = |label: &'static str, value: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(ui_text(11.))
                .child(
                    div()
                        .w(px(80.))
                        .flex_none()
                        .text_color(rgb(theme.muted))
                        .child(t(label)),
                )
                .child(div().min_w_0().flex_1().child(value))
        };

        crate::ui::grid_card(("ssh-tunnel", key), theme)
            .flex_1()
            .debug_selector(move || format!("ssh-tunnel-{key}"))
            .when(sortable, |row| {
                row.drag_over::<DragTunnel>(move |row, drag, _, _| {
                    let row = row.border_color(rgb(theme.accent));
                    match (columns > 1, drag.index < index) {
                        (true, true) => row.border_r_2(),
                        (true, false) => row.border_l_2(),
                        (false, true) => row.border_b_2(),
                        (false, false) => row.border_t_2(),
                    }
                })
                .on_drop(cx.listener(
                    move |view, drag: &DragTunnel, window, cx| {
                        view.reorder(drag.id, id, window, cx)
                    },
                ))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(host_tile(icon("plug", 16., theme.accent), theme))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(ui_text(13.))
                                    .text_color(rgb(theme.heading))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(tunnel.label.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(ui_text(11.))
                                    .text_color(rgb(theme.muted))
                                    .child(host.map_or("—".into(), |host| host.label.clone())),
                            ),
                    ),
            )
            .child(address(
                "Local address",
                div()
                    .truncate()
                    .text_color(rgb(theme.secondary))
                    .child(format!("127.0.0.1:{port}"))
                    .into_any_element(),
            ))
            .child(address(
                "Destination",
                if link {
                    let tooltip = tf("Open {0} in web browser", &[&format!("localhost:{port}")]);
                    div()
                        .id(("ssh-tunnel-link", key))
                        .truncate()
                        .border_1()
                        .border_color(transparent_black())
                        .focus_visible(ring)
                        .tab_index(0)
                        .tab_stop(!modal)
                        .cursor_pointer()
                        .text_color(rgb(theme.accent))
                        .hover(|link| link.underline())
                        .tooltip(move |window, cx| {
                            crate::ui::tooltip(tooltip.clone()).build(window, cx)
                        })
                        .child(destination)
                        .on_click(move |_, _, cx| cx.open_url(&format!("http://localhost:{port}/")))
                        .into_any_element()
                } else {
                    div()
                        .truncate()
                        .text_color(rgb(theme.secondary))
                        .child(destination)
                        .into_any_element()
                },
            ))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(3.))
                    .text_size(ui_text(11.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_color(rgb(color))
                            .child(div().size(px(5.)).rounded_full().bg(rgb(color)))
                            .child(t(status)),
                    )
                    .children(
                        row.error
                            .map(|error| div().text_color(rgb(theme.error)).child(t(error))),
                    )
                    .when(row.error.is_some() && host.is_some(), |cell| {
                        let host_id = tunnel.host_id;
                        cell.child(
                            crate::ui::inline_action(
                                ("ssh-tunnel-connect", key),
                                t("Connect in Terminal").to_owned(),
                                theme,
                            )
                            .border_1()
                            .border_color(transparent_black())
                            .focus_visible(ring)
                            .tab_index(0)
                            .tab_stop(!modal)
                            .on_click(
                                cx.listener(move |_, _, _, cx| cx.emit(ConnectInTerminal(host_id))),
                            ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .mt_auto()
                    .when(self.writable, |cell| {
                        cell.child(
                            icon_button(
                                ("ssh-tunnel-grip", key),
                                "gripper",
                                t("Drag to reorder · Alt+↑/↓"),
                                theme,
                            )
                            .size(px(26.))
                            .border_1()
                            .border_color(transparent_black())
                            .focus_visible(ring)
                            .tab_index(0)
                            .tab_stop(!modal)
                            .on_key_down(cx.listener(
                                move |view, event: &KeyDownEvent, window, cx| {
                                    let key = event.keystroke.key.as_str();
                                    if !event.keystroke.modifiers.alt
                                        || !matches!(key, "up" | "down")
                                    {
                                        return;
                                    }
                                    cx.stop_propagation();
                                    let index =
                                        view.rows.iter().position(|row| row.tunnel.id == id);
                                    let other = index.and_then(|index| {
                                        if key == "up" {
                                            index.checked_sub(1)
                                        } else {
                                            Some(index + 1)
                                        }
                                    });
                                    if let Some(row) = other.and_then(|other| view.rows.get(other))
                                        && !event.is_held
                                    {
                                        view.reorder(id, row.tunnel.id, window, cx);
                                    }
                                },
                            ))
                            .when(!sortable, |grip| grip.opacity(0.4).cursor_default())
                            .when(sortable, |grip| {
                                grip.cursor_grab()
                                    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                            }),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        action(
                            icon_button(
                                ("ssh-tunnel-toggle", key),
                                if running { "debug-stop" } else { "play" },
                                t(if running { "Stop" } else { "Start" }),
                                theme,
                            ),
                            can_toggle,
                        )
                        .when(can_toggle, |button| {
                            button.on_click(cx.listener(move |view, _, window, cx| {
                                view.set_running(id, !running, window, cx)
                            }))
                        }),
                    )
                    .when(self.writable, |actions| {
                        actions
                            .child(
                                action(
                                    icon_button(
                                        ("ssh-tunnel-edit", key),
                                        "pencil",
                                        t("Edit tunnel"),
                                        theme,
                                    ),
                                    can_change,
                                )
                                .when(can_change, |button| {
                                    button.on_click(cx.listener(move |view, _, window, cx| {
                                        view.start_edit(Some(edit.clone()), window, cx)
                                    }))
                                }),
                            )
                            .child(
                                action(
                                    icon_button(
                                        ("ssh-tunnel-remove", key),
                                        "trash",
                                        t("Remove tunnel"),
                                        theme,
                                    ),
                                    can_change,
                                )
                                .debug_selector(move || format!("ssh-tunnel-remove-{key}"))
                                .when(can_change, |button| {
                                    button.on_click(cx.listener(move |view, _, window, cx| {
                                        view.ask_remove(id, window, cx)
                                    }))
                                }),
                            )
                    }),
            )
            .into_any_element()
    }
}
