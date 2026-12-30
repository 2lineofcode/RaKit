use super::*;

impl PingPane {
    pub(super) fn drawer(
        &self,
        row: &HostSnapshot,
        enabled: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = row.id;
        let state = &row.snapshot;
        let running = state.status == "running";
        let stale = self.load_error.is_some();
        let latest = state.samples.back().map(|sample| sample.latency_ms);
        let (status, dot) = if stale {
            ("Data unavailable", theme.error)
        } else if state.probe_error.is_some() || state.status == "error" {
            ("Error", theme.error)
        } else if running {
            match latest {
                Some(None) => ("No reply", theme.error),
                Some(Some(_)) => ("Live", theme.success),
                None => ("Waiting for reply…", theme.muted),
            }
        } else if state.status == "stopped" {
            ("Stopped", theme.muted)
        } else {
            ("Ready", theme.muted)
        };
        let problem = self
            .error
            .clone()
            .or_else(|| self.load_error.clone())
            .or_else(|| state.probe_error.clone())
            .or_else(|| (state.status == "error").then(|| state.message.clone()));
        let current = latest.flatten().filter(|_| state.probe_error.is_none());
        let loss = loss_percent(state);
        let tile = |label: &'static str, value: String, tone: Option<Tone>| {
            card(theme)
                .flex_1()
                .min_w_0()
                .px(px(12.))
                .py(px(9.))
                .child(caption(label, theme))
                .child(
                    div()
                        .truncate()
                        .mt(px(2.))
                        .text_size(ui_text(14.))
                        .line_height(ui_text(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(tone.map_or(theme.heading, |tone| tone.color(theme))))
                        .child(value),
                )
        };
        let figure = |label: &'static str, value: String, tone: Option<Tone>| {
            div().flex().flex_col().child(caption(label, theme)).child(
                div()
                    .text_size(ui_text(22.))
                    .line_height(ui_text(29.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(tone.map_or(theme.heading, |tone| tone.color(theme))))
                    .child(value),
            )
        };
        // What it answers now stands out; the rest sits under it.
        let stats = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                card(theme)
                    .flex()
                    .justify_between()
                    .items_end()
                    .px(px(14.))
                    .py(px(12.))
                    .child(figure("Latency", latency(current), latency_tone(current)))
                    .child(figure("Loss", loss_text(loss), loss_tone(loss)).items_end()),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(tile(
                        "Average",
                        latency(state.average_ms),
                        latency_tone(state.average_ms),
                    ))
                    .child(tile(
                        "Minimum",
                        latency(state.min_ms),
                        latency_tone(state.min_ms),
                    )),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(tile(
                        "Maximum",
                        latency(state.max_ms),
                        latency_tone(state.max_ms),
                    ))
                    .child(tile("Probes", state.completed.to_string(), None)),
            );
        let host = state.host.clone();
        let heading = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(16.))
            .pt(px(16.))
            .child(
                div()
                    .flex_none()
                    .size(px(36.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(10.))
                    .bg(ui::alpha(dot, 0x22))
                    .child(icon("pulse", 18., dot)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(ui_text(16.))
                            .line_height(ui_text(21.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.heading))
                            .child(state.host.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.muted))
                            .child(div().size(px(6.)).rounded_full().bg(rgb(dot)))
                            .child(t(status))
                            .when(!row.alias.is_empty(), |line| {
                                line.child("·")
                                    .child(div().min_w_0().truncate().child(row.alias.clone()))
                            }),
                    ),
            )
            .child(
                crate::ui::dialog_close("ping-close", theme).on_click(cx.listener(
                    |pane, _, _, cx| {
                        pane.select(None);
                        cx.notify();
                    },
                )),
            );
        let copy = host.clone();
        let actions = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .px(px(16.))
            .py(px(12.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                ui::run_button(
                    "ping-toggle",
                    running,
                    t(if running { "Stop ping" } else { "Start ping" }),
                    enabled,
                    theme,
                    cx.listener(move |pane, _, _, cx| pane.run(Some(id), !running, cx)),
                )
                .mr(px(6.)),
            )
            .child(ui::icon_button(
                "ping-alias",
                "pencil",
                t(if row.alias.is_empty() {
                    "Add alias"
                } else {
                    "Edit alias"
                }),
                enabled,
                theme,
                cx.listener(move |pane, _, window, cx| pane.ask_alias(id, window, cx)),
            ))
            .child(ui::icon_button(
                "ping-copy",
                if self.copied { "check" } else { "copy" },
                t(if self.copied { "Copied" } else { "Copy host" }),
                true,
                theme,
                cx.listener(move |pane, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    pane.copied = true;
                    cx.notify();
                }),
            ))
            .child(ui::host_actions(
                "ping-host-tools",
                host,
                Some(HostTool::Ping),
                None,
            ))
            .child(
                ui::icon_button(
                    "ping-drawer-remove",
                    "trash",
                    t("Remove saved host"),
                    enabled,
                    theme,
                    cx.listener(move |pane, _, _, cx| {
                        pane.dialog = Some(Dialog::Remove(id));
                        cx.notify();
                    }),
                )
                .ml_auto(),
            );
        let content = div()
            .id("ping-detail-content")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(16.))
            .when_some(problem, |content, problem| {
                content.child(
                    div()
                        .mb(px(12.))
                        .px(px(12.))
                        .py(px(9.))
                        .rounded(px(crate::ui::CARD_RADIUS))
                        .bg(ui::alpha(theme.error, 0x1a))
                        .text_color(rgb(theme.error))
                        .child(translate(&problem)),
                )
            })
            .child(stats)
            .child(
                section_title("Latency history", theme)
                    .mt(px(20.))
                    .mb(px(8.)),
            )
            .child(chart(state, theme))
            .child(self.history_view(id, state.history_error.clone(), enabled, theme, cx));
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_end()
            .on_drag_move(
                cx.listener(|pane, event: &DragMoveEvent<DrawerResize>, _, cx| {
                    let width = f32::from(event.bounds.right() - event.event.position.x);
                    pane.drawer_width = width.clamp(DRAWER.0, DRAWER.1);
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("ping-backdrop")
                    .flex_1()
                    .min_w(px(56.))
                    .bg(rgba(0x00000066))
                    .occlude()
                    .on_click(cx.listener(|pane, _, _, cx| {
                        pane.select(None);
                        cx.notify();
                    })),
            )
            // A floating card, set in from the window's edge.
            .child(
                div()
                    .flex_shrink(1.)
                    .relative()
                    .w(px(self.drawer_width))
                    .h_full() // The margin around the card is dimmed like the rest. .bg(rgba(0x00000066))
                    .py(px(crate::ui::GAP))
                    .pr(px(crate::ui::GAP))
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .flex_col()
                            .occlude()
                            .overflow_hidden()
                            .rounded(px(14.))
                            .border_1()
                            .border_color(ui::alpha(theme.heading, 0x18))
                            .bg(rgb(theme.surface))
                            .shadow_xl()
                            .child(heading)
                            .child(actions)
                            .child(content),
                    )
                    .child(
                        crate::ui::resize_handle(
                            "ping-drawer-resize",
                            Axis::Horizontal,
                            crate::ui::HandleLine::Gap,
                            false,
                            theme,
                        )
                        .absolute()
                        .left(px(-crate::ui::HANDLE_SIZE / 2.))
                        .top(px(20.))
                        .bottom(px(20.))
                        .occlude()
                        .on_drag(DrawerResize, |_, _, _, cx| cx.new(|_| DrawerResize)),
                    ),
            )
    }

    fn history_view(
        &self,
        id: i64,
        save_error: Option<String>,
        enabled: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let clear = enabled && !self.incidents.is_empty();
        let mut body = card(theme).overflow_hidden();
        for problem in [save_error, self.history_error.clone()]
            .into_iter()
            .flatten()
        {
            body = body.child(
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .text_color(rgb(theme.error))
                    .child(translate(&problem)),
            );
        }
        if self.incidents.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(22.))
                    .text_color(rgb(theme.muted))
                    .child(icon("check", 20., theme.success))
                    .child(t("No recorded no-reply events.")),
            );
        }
        for (index, incident) in self.incidents.iter().enumerate() {
            let (outcome, color) = match incident.outcome.as_str() {
                "recovered" => ("Recovered", theme.success),
                "interrupted" => ("Interrupted", theme.secondary),
                _ => ("No reply", theme.error),
            };
            let started = timestamp(Some(incident.started_at));
            let ended = timestamp(incident.ended_at);
            // The date is said once when both ends fall on the same day.
            let ended = match (started.split_once(' '), ended.split_once(' ')) {
                (Some((from, _)), Some((to, time))) if from == to => time.to_owned(),
                _ => ended,
            };
            body = body.child(
                div()
                    .flex()
                    .gap(px(10.))
                    .px(px(12.))
                    .py(px(9.))
                    .when(index > 0, |item| {
                        item.border_t_1().border_color(rgb(theme.line))
                    })
                    .child(
                        div()
                            .flex_none()
                            .mt(px(5.))
                            .size(px(7.))
                            .rounded_full()
                            .bg(rgb(color)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(theme.heading))
                                            .child(t(outcome)),
                                    )
                                    .child(incident.duration_ms.map_or_else(
                                        || "—".into(),
                                        |ms| ui::localized(format!("{:.1} s", ms as f64 / 1000.0)),
                                    )),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(ui_text(11.))
                                    .text_color(rgb(theme.muted))
                                    .child(format!("{started} → {ended}")),
                            ),
                    ),
            );
        }
        div()
            .mt(px(20.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .gap(px(10.))
                    .mb(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(section_title("No-reply history", theme))
                            .child(
                                div()
                                    .text_size(ui_text(11.))
                                    .text_color(rgb(theme.muted))
                                    .child(t("3 consecutive misses; not proof of being offline.")),
                            ),
                    )
                    .child(ui::text_button(
                        "ping-clear",
                        None,
                        t("Clear history"),
                        clear,
                        theme,
                        cx.listener(move |pane, _, _, cx| {
                            pane.dialog = Some(Dialog::ClearHistory(id));
                            cx.notify();
                        }),
                    )),
            )
            .child(body)
    }
}

pub(super) fn card(theme: Theme) -> Div {
    div()
        .rounded(px(crate::ui::CARD_RADIUS))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.panel))
}

fn caption(label: &'static str, theme: Theme) -> Div {
    div()
        .text_size(ui_text(11.))
        .text_color(rgb(theme.muted))
        .child(t(label))
}

fn section_title(label: &'static str, theme: Theme) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.heading))
        .child(t(label))
}
