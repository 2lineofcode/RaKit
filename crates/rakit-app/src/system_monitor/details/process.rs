use super::*;

impl Monitor {
    pub(super) fn process_dialog(
        &self,
        dialog: &ProcessDialog,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let latest = self
            .processes
            .iter()
            .find(|p| p.identity == dialog.process.identity);
        let p = latest.unwrap_or(&dialog.process);
        let exited = latest.is_none_or(|p| p.status == Some(Status::Exited));
        let details = dialog.details.as_ref().and_then(|r| r.as_ref().ok());
        let ratio =
            |v: Option<f64>| v.map_or_else(|| "—".into(), |x| format!("{}%", number(Some(x), 1)));
        let stats = [
            ("PID", p.pid.to_string()),
            ("CPU %", ratio(p.cpu)),
            ("Memory", detail_bytes(p.memory_bytes)),
            (
                if cfg!(target_os = "linux") {
                    "Est. CPU W"
                } else {
                    "Energy Impact"
                },
                number(p.energy_impact, 1),
            ),
            (
                if cfg!(target_os = "linux") {
                    "CPU time share"
                } else {
                    "CPU Energy Share"
                },
                ratio(p.power),
            ),
        ];
        let mut fields = Vec::new();
        let mut paths = Vec::new();
        if let Some(d) = details {
            let integer = |n: Option<u32>| n.map_or_else(|| "—".into(), |n| n.to_string());
            fields.extend([
                (
                    "Parent process",
                    d.parent_pid.map_or_else(
                        || "—".into(),
                        |pid| {
                            let name = d.parent_name.as_deref().unwrap_or("");
                            format!("{name} (PID {pid})").trim().into()
                        },
                    ),
                ),
                ("Owner UID", integer(d.uid)),
                ("Threads", integer(d.threads)),
                ("Open files", integer(d.open_files)),
                (
                    "Started",
                    d.started_at.map_or_else(|| "—".into(), timestamp),
                ),
                ("Disk read", detail_bytes(d.disk_read)),
                ("Disk written", detail_bytes(d.disk_written)),
            ]);
            paths.extend([
                (
                    "Executable",
                    d.executable.clone().unwrap_or_else(|| "—".into()),
                ),
                (
                    "Working directory",
                    d.working_directory.clone().unwrap_or_else(|| "—".into()),
                ),
                (
                    "Listening ports",
                    d.listening_ports.as_ref().map_or_else(
                        || t("Unavailable").into(),
                        |ports| {
                            if ports.is_empty() {
                                t("No listening TCP ports").into()
                            } else {
                                ports
                                    .iter()
                                    .map(|endpoint| {
                                        format!("{endpoint} · {} (PID {})", p.name, p.pid)
                                    })
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            }
                        },
                    ),
                ),
            ]);
        }
        let summary = std::iter::once(p.name.clone())
            .chain(
                stats
                    .iter()
                    .chain(&fields)
                    .chain(&paths)
                    .map(|(key, value)| format!("{}: {value}", t(key))),
            )
            .collect::<Vec<_>>()
            .join("\n");
        let status = if exited {
            Some(t("The selected process is no longer running.").into())
        } else if let Some(Err(error)) = &dialog.details {
            Some(rakit_core::i18n::translate(error))
        } else if dialog.details.is_none() {
            Some(t("Loading process details…").into())
        } else {
            None
        };
        let viewport = window.viewport_size();
        let picture = self.images.get(&p.identity).map_or_else(
            || icon("window", 22., theme.accent).into_any_element(),
            |image| img(image.clone()).size(px(26.)).into_any_element(),
        );
        let dialog_width = px(600.).min((viewport.width - px(40.)).max(px(0.)));
        let dismiss = cx.listener(|this, _, window, cx| this.dismiss(window, cx));
        let alive = p.can_signal && !exited;
        let can_reveal = !exited && !dialog.busy && details.is_some_and(|d| d.executable.is_some());
        let state = if exited {
            t("Exited").to_string()
        } else {
            super::super::table::cell_value(p, 5)
        };
        let [_, tiles @ ..] = stats;
        let card =
            crate::ui::dialog(theme)
                .id("monitor-process-dialog")
                .role(Role::Dialog)
                .aria_label(p.name.clone())
                .occlude()
                .w(dialog_width)
                .max_h((viewport.height - px(40.)).max(px(0.)))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(12.))
                        .child(
                            div()
                                .flex_none()
                                .size(px(40.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(crate::ui::CARD_RADIUS))
                                .bg(rgb(theme.control))
                                .child(picture),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(ui_text(15.))
                                        .line_height(ui_text(20.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.heading))
                                        .child(p.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(ui_text(11.))
                                        .text_color(rgb(theme.muted))
                                        .child(format!("PID {}  ·  {state}", p.pid)),
                                ),
                        )
                        .child(
                            crate::ui::dialog_close("monitor-close-details", theme)
                                .track_focus(&dialog.focus)
                                .on_click(dismiss),
                        ),
                )
                .child(
                    div()
                        .id("monitor-process-details-scroll")
                        .overflow_y_scroll()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(div().flex().flex_none().gap(px(8.)).children(
                            tiles.into_iter().map(|(key, value)| {
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(10.))
                                    .py(px(8.))
                                    .rounded(px(crate::ui::CARD_RADIUS))
                                    .bg(rgb(theme.panel))
                                    .border_1()
                                    .border_color(rgb(theme.line))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(ui_text(10.5))
                                            .text_color(rgb(theme.muted))
                                            .child(t(key)),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(ui_text(16.))
                                            .line_height(ui_text(22.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme.heading))
                                            .child(value),
                                    )
                            }),
                        ))
                        .children(status.map(|status| {
                            div().text_color(rgb(theme.muted)).child(status.to_string())
                        }))
                        .when(!fields.is_empty(), |body| {
                            body.child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .flex_col()
                                    .px(px(12.))
                                    .rounded(px(crate::ui::CARD_RADIUS))
                                    .bg(rgb(theme.panel))
                                    .border_1()
                                    .border_color(rgb(theme.line))
                                    .children(fields.into_iter().enumerate().map(
                                        |(index, (key, value))| {
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(16.))
                                                .py(px(6.))
                                                .when(index > 0, |row| {
                                                    row.border_t_1().border_color(rgb(theme.line))
                                                })
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .text_color(rgb(theme.muted))
                                                        .child(t(key)),
                                                )
                                                .child(div().min_w_0().truncate().child(value))
                                        },
                                    )),
                            )
                        })
                        .children(paths.into_iter().map(|(key, value)| {
                            div()
                                .flex()
                                .flex_none()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(ui_text(11.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(theme.secondary))
                                        .child(t(key)),
                                )
                                .child(
                                    div()
                                        .px(px(10.))
                                        .py(px(6.))
                                        .rounded(px(crate::ui::CONTROL_RADIUS))
                                        .bg(rgb(theme.control))
                                        .font_family("Menlo")
                                        .text_size(ui_text(11.))
                                        .child(value),
                                )
                        })),
                )
                .children(dialog.message.as_ref().map(|message| {
                    div()
                        .text_color(rgb(theme.secondary))
                        .child(rakit_core::i18n::translate(message))
                }))
                .child(
                    crate::ui::dialog_footer(theme)
                        .flex_none()
                        .justify_between()
                        .mt(px(0.))
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(
                                    crate::ui::dialog_button(
                                        "monitor-copy-summary",
                                        t("Copy summary"),
                                        Kind::Plain,
                                        true,
                                        theme,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| this.copy(summary.clone(), cx),
                                    )),
                                )
                                .child(
                                    crate::ui::dialog_button(
                                        "monitor-reveal",
                                        t(if cfg!(target_os = "linux") {
                                            "Show in file manager"
                                        } else {
                                            "Show in Finder"
                                        }),
                                        Kind::Plain,
                                        can_reveal,
                                        theme,
                                    )
                                    .when(can_reveal, |el| {
                                        el.on_click(cx.listener(|this, _, _, cx| this.finder(cx)))
                                    }),
                                ),
                        )
                        .child(
                            div().flex().gap(px(8.)).children(
                                [Action::Terminate, Action::ForceQuit]
                                    .into_iter()
                                    .map(|action| {
                                        let p = p.clone();
                                        crate::ui::dialog_button(
                                            action_label(action),
                                            t(action_label(action)),
                                            Kind::Danger,
                                            alive,
                                            theme,
                                        )
                                        .when(
                                            alive,
                                            |el| {
                                                el.on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        this.confirm(p.clone(), action, window, cx);
                                                    },
                                                ))
                                            },
                                        )
                                    }),
                            ),
                        ),
                );
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("monitor-dialog-backdrop")
                    .w(viewport.width)
                    .h(viewport.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .occlude()
                    .bg(rgba(0x00000080))
                    .text_color(rgb(theme.text))
                    .text_size(ui_text(12.))
                    .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx)))
                    .child(card.dialog_in("monitor-process-dialog-in")),
            ),
        )
        .with_priority(4)
    }
}

fn detail_bytes(value: Option<u64>) -> String {
    match value {
        Some(bytes) if bytes < 1024 => format!("{bytes} B"),
        Some(bytes) if bytes < 1024 * 1024 => {
            format!("{} KiB", number(Some(bytes as f64 / 1024.), 1))
        }
        value => memory(value),
    }
}

fn timestamp(seconds: u64) -> String {
    let Ok(time) = i64::try_from(seconds) else {
        return "—".into();
    };
    let mut tm = std::mem::MaybeUninit::<libc::tm>::uninit();
    let mut output = [0u8; 64];
    // SAFETY: Both buffers are valid and strftime writes at most output.len() bytes.
    unsafe {
        if libc::localtime_r(&time, tm.as_mut_ptr()).is_null() {
            return "—".into();
        }
        let size = libc::strftime(
            output.as_mut_ptr().cast(),
            output.len(),
            c"%b %e, %Y %H:%M".as_ptr(),
            tm.as_ptr(),
        );
        if size == 0 {
            return "—".into();
        }
        String::from_utf8_lossy(&output[..size]).into_owned()
    }
}
