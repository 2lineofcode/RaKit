use super::*;

impl PingPane {
    fn row(
        &self,
        row: &HostSnapshot,
        enabled: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = row.id;
        let state = &row.snapshot;
        let running = state.status == "running";
        let shown = running && self.load_error.is_none();
        let latest = state.samples.back().map(|sample| sample.latency_ms);
        let status = if self.load_error.is_some() {
            t("Data unavailable").to_owned()
        } else if let Some(error) = &state.probe_error {
            translate(error)
        } else if state.status == "error" {
            translate(&state.message)
        } else if running {
            t(match latest {
                Some(None) => "No reply",
                Some(Some(_)) => "Reply received",
                None => "Waiting for reply…",
            })
            .to_owned()
        } else {
            t(if state.status == "stopped" {
                "Stopped"
            } else {
                "Ready"
            })
            .to_owned()
        };
        let dot = if self.load_error.is_some()
            || state.probe_error.is_some()
            || state.status == "error"
            || (running && latest == Some(None))
        {
            theme.error
        } else if running && latest.is_some() {
            theme.success
        } else {
            theme.muted
        };
        let current = latest.flatten().filter(|_| state.probe_error.is_none());
        let loss = loss_percent(state);
        let metric = |col: Col, text: String, tone: Option<Tone>| {
            ui::cell(col)
                .flex()
                .justify_end()
                .when_some(tone.filter(|_| shown), |cell, tone| {
                    cell.text_color(rgb(tone.color(theme)))
                })
                .child(if shown { text } else { "—".into() })
        };
        let label: SharedString = state.host.clone().into();
        ui::table_row(("ping-host", id as usize), theme)
            .role(Role::Button)
            .tab_index(0)
            .focus_visible(move |row| row.bg(rgb(theme.raised)))
            .cursor_pointer()
            .on_click(cx.listener(move |pane, _, _, cx| {
                pane.select(Some(id));
                cx.notify();
            }))
            .drag_over::<DragHost>(move |row, _, _, _| {
                row.border_t_2().border_color(rgb(theme.accent))
            })
            .on_drop(cx.listener(move |pane, drag: &DragHost, _, cx| pane.reorder(drag.id, id, cx)))
            .child(
                ui::cell(COLUMNS[0].1)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id(("ping-grip", id as usize))
                            .flex_none()
                            .w(px(16.))
                            .h(px(crate::ui::COMPACT_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_grab()
                            .role(Role::Button)
                            .aria_label(t("Drag to reorder · Alt+↑/↓"))
                            .focus_visible(move |grip| grip.bg(rgb(theme.raised)))
                            .tab_index(0)
                            .tooltip(|window, cx| {
                                crate::ui::tooltip(t("Drag to reorder · Alt+↑/↓")).build(window, cx)
                            })
                            .on_key_down(cx.listener(move |pane, event: &KeyDownEvent, _, cx| {
                                let step: isize = match event.keystroke.key.as_str() {
                                    "up" => -1,
                                    "down" => 1,
                                    _ => return,
                                };
                                if !event.keystroke.modifiers.alt || !enabled {
                                    return;
                                }
                                cx.stop_propagation();
                                let other = pane
                                    .rows
                                    .iter()
                                    .position(|row| row.id == id)
                                    .and_then(|at| at.checked_add_signed(step))
                                    .and_then(|at| pane.rows.get(at))
                                    .map(|row| row.id);
                                if let Some(other) = other {
                                    pane.reorder(id, other, cx);
                                }
                            }))
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .when(enabled && self.rows.len() > 1, |grip| {
                                grip.on_drag(DragHost { id, label, theme }, |drag, _, _, cx| {
                                    cx.new(|_| drag.clone())
                                })
                            })
                            .child(icon("gripper", 14., theme.secondary)),
                    )
                    .child(div().flex_none().size(px(5.)).rounded_full().bg(rgb(dot)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .gap(px(4.))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .truncate()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(state.host.clone()),
                                    )
                                    .when(!row.alias.is_empty(), |name| {
                                        name.child(
                                            div()
                                                .truncate()
                                                .text_color(rgb(theme.muted))
                                                .child(format!("• ({})", row.alias)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .mt(px(2.))
                                    .text_size(ui_text(12.))
                                    .text_color(rgb(theme.muted))
                                    .child(status),
                            ),
                    ),
            )
            .child(metric(
                COLUMNS[1].1,
                latency(current),
                latency_tone(current),
            ))
            .child(metric(
                COLUMNS[2].1,
                latency(state.average_ms),
                latency_tone(state.average_ms),
            ))
            .child(metric(COLUMNS[3].1, loss_text(loss), loss_tone(loss)))
            .child(metric(COLUMNS[4].1, state.completed.to_string(), None))
            .child(
                ui::cell(COLUMNS[5].1).child(
                    ui::row_actions()
                        .child(
                            ui::icon_button(
                                ("ping-run", id as usize),
                                if running { "debug-stop" } else { "play" },
                                t(if running { "Stop ping" } else { "Start ping" }),
                                enabled,
                                theme,
                                cx.listener(move |pane, _, _, cx| {
                                    cx.stop_propagation();
                                    pane.run(Some(id), !running, cx);
                                }),
                            )
                            .size(px(crate::ui::COMPACT_HEIGHT)),
                        )
                        .child(
                            ui::icon_button(
                                ("ping-remove", id as usize),
                                "trash",
                                t("Remove saved host"),
                                enabled,
                                theme,
                                cx.listener(move |pane, _, _, cx| {
                                    cx.stop_propagation();
                                    pane.action(cx, move |ping| ping.remove(id));
                                }),
                            )
                            .size(px(crate::ui::COMPACT_HEIGHT)),
                        ),
                ),
            )
    }

    fn dialog_view(
        &self,
        dialog: Dialog,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let host = |id: i64| {
            self.rows
                .iter()
                .find(|row| row.id == id)
                .map(|row| row.snapshot.host.clone())
                .unwrap_or_default()
        };
        let action = |id: &'static str, label: &'static str, kind: Kind| {
            dialog_button(id, t(label), kind, true, theme)
        };
        let cancel = action("ping-dialog-cancel", "Cancel", Kind::Plain).on_click(cx.listener(
            |pane, _, _, cx| {
                pane.dialog = None;
                cx.notify();
            },
        ));
        let text = |value: String| {
            div()
                .mb(px(8.))
                .text_color(rgb(theme.secondary))
                .child(value)
                .into_any_element()
        };
        let (heading, mut body, confirm) = match dialog {
            Dialog::Alias(id) => {
                let field = self
                    .alias
                    .as_ref()
                    .map(|input| ui::input_box(input, "Alias", false, theme, window, cx));
                let mut body = vec![text(host(id))];
                body.extend(field.map(IntoElement::into_any_element));
                (
                    "Edit alias",
                    body,
                    action("ping-alias-save", "Save", Kind::Primary)
                        .on_click(cx.listener(move |pane, _, _, cx| pane.save_alias(id, cx))),
                )
            }
            Dialog::Remove(id) => (
                "Remove host?",
                vec![
                    text(host(id)),
                    text(t("Stops Ping and deletes saved events.").into()),
                ],
                action("ping-remove-confirm", "Remove", Kind::Danger).on_click(cx.listener(
                    move |pane, _, _, cx| {
                        pane.dialog = None;
                        pane.action(cx, move |ping| ping.remove(id));
                    },
                )),
            ),
            Dialog::ClearHistory(id) => (
                "Clear Ping history?",
                vec![text(t("Delete saved events? Live probes are kept.").into())],
                action("ping-clear-confirm", "Delete", Kind::Danger).on_click(cx.listener(
                    move |pane, _, _, cx| {
                        pane.dialog = None;
                        pane.action(cx, move |ping| ping.clear_history(id));
                    },
                )),
            ),
        };
        body.push(
            ui::dialog_actions(theme)
                .child(cancel)
                .child(confirm)
                .into_any_element(),
        );
        let pane = cx.entity().downgrade();
        let close = !matches!(dialog, Dialog::Alias(_));
        ui::modal(t(heading), theme, body, close, move |_, cx| {
            let _ = pane.update(cx, |pane, cx| {
                pane.dialog = None;
                cx.notify();
            });
        })
    }
}
impl Render for PingPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        if self.host.is_none() {
            let data = self.data.clone();
            let host = cx.new(|cx| HostInput::new(data, window, cx));
            cx.subscribe_in(&host, window, |pane, _, _: &Submit, window, cx| {
                pane.add(window, cx)
            })
            .detach();
            cx.observe(&host, |_, _, cx| cx.notify()).detach();
            if std::mem::take(&mut self.pending_focus) {
                host.update(cx, |host, cx| host.focus(window, cx));
            }
            if let Some(offered) = self.offered.take() {
                host.update(cx, |host, cx| {
                    host.set(offered, window, cx);
                    host.focus(window, cx);
                });
            }
            self.host = Some(host);
        }
        let host = self.host.clone().unwrap();
        let writable = self.writable();
        let enabled = writable && !self.busy && self.load_error.is_none();
        let count = self.rows.len();
        let running = self
            .rows
            .iter()
            .filter(|row| row.snapshot.status == "running")
            .count();
        // Not before the first load: the field takes focus as the tool opens.
        let unavailable = self.loaded && (!enabled || count >= 20);
        host.update(cx, |host, _| host.disabled = unavailable);
        let can_add = enabled && count < 20 && !host.read(cx).value(cx).trim().is_empty();
        let toolbar = ui::toolbar(theme)
            .child(ui::form().child(host).child(ui::action(
                if can_add {
                    crate::ui::primary_button("ping-add", t("Add host"), theme)
                } else {
                    crate::ui::button("ping-add", t("Add host"), theme)
                },
                can_add,
                theme,
                cx.listener(|pane, _, window, cx| pane.add(window, cx)),
            )))
            .child(
                ui::actions()
                    .child(ui::text_button(
                        "ping-start-all",
                        Some("play"),
                        t("Start all"),
                        enabled && running != count,
                        theme,
                        cx.listener(|pane, _, _, cx| pane.run(None, true, cx)),
                    ))
                    .child(ui::text_button(
                        "ping-stop-all",
                        Some("debug-stop"),
                        t("Stop all"),
                        enabled && running > 0,
                        theme,
                        cx.listener(|pane, _, _, cx| pane.run(None, false, cx)),
                    )),
            );
        let rows: Vec<_> = self
            .rows
            .clone()
            .iter()
            .map(|row| self.row(row, enabled, theme, cx))
            .collect();
        let body = div()
            .id("ping-hosts")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .overflow_y_scroll()
            .children(rows)
            .when(count == 0, |body| {
                body.child(if self.loaded {
                    ui::empty(
                        "pulse",
                        t("No saved hosts."),
                        Some(t("Add a host above to start watching it.").into()),
                        theme,
                    )
                } else {
                    ui::loading(t("Loading saved hosts…"), theme)
                })
            });
        let selected = self
            .selected
            .and_then(|id| self.rows.iter().find(|row| row.id == id))
            .cloned();
        if std::mem::take(&mut self.added)
            && let Some(host) = &self.host
        {
            host.update(cx, |host, cx| host.set(String::new(), window, cx));
        }
        let mut messages = Vec::new();
        if Prefs::get(cx).settings.ping_notifications
            && self
                .rows
                .iter()
                .any(|row| row.snapshot.notification_error.is_some())
        {
            messages.push(
                if cfg!(target_os = "linux") {
                    "Unable to send Ping notification. Check notify-send and desktop notifications."
                } else {
                    "Unable to send Ping notification. Check macOS notification settings."
                }
                .into(),
            );
        }
        if selected.is_none() {
            messages.extend(self.error.clone());
            messages.extend(self.load_error.clone());
        }
        if !writable {
            messages.push("Ping changes require an isolated profile.".into());
        }
        let drawer = selected.map(|row| self.drawer(&row, enabled, theme, cx));
        self.toasts.show(messages, window, cx);
        ui::page(theme)
            .on_action(cx.listener(Self::escape))
            .child(toolbar)
            .children((count > 0).then(|| {
                ui::stats(
                    vec![
                        ("Hosts", format!("{count} / 20"), Tone::Accent),
                        ("Running", running.to_string(), Tone::Success),
                        ("Stopped", (count - running).to_string(), Tone::Neutral),
                    ],
                    theme,
                )
            }))
            .child(ui::table(ui::table_head(&COLUMNS, theme), body, theme))
            .children(drawer.map(|drawer| ui::window_layer(drawer, 1, theme, window)))
            .children(self.dialog.map(|dialog| {
                let dialog = self.dialog_view(dialog, theme, window, cx);
                ui::window_layer(dialog, 2, theme, window)
            }))
    }
}
