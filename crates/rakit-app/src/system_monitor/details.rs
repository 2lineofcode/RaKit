use super::{
    metrics::{memory, number},
    table::Menu,
    tree::COLUMNS,
    *,
};
use rakit_network::system_monitor::{Action, process_details, reveal_process, stop_process};

pub(super) struct StopRequest {
    process: Process,
    action: Action,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
    pending: bool,
    error: Option<String>,
}

impl Monitor {
    pub(super) fn open_details(
        &mut self,
        process: Process,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu = None;
        self.kpi_detail = None;
        let id = process.identity.clone();
        let focus = cx.focus_handle().tab_stop(true);
        let previous = window.focused(cx);
        focus.focus(window, cx);
        self.dialog = Some(ProcessDialog {
            process,
            details: None,
            focus,
            previous,
            busy: false,
            message: None,
        });
        let request = cx.background_spawn({
            let id = id.clone();
            async move { process_details(&id) }
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(dialog) = this.dialog.as_mut().filter(|d| d.process.identity == id) {
                    dialog.details = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn finder(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        if dialog.busy {
            return;
        }
        dialog.busy = true;
        let id = dialog.process.identity.clone();
        let job = cx.background_spawn({
            let id = id.clone();
            async move { reveal_process(&id) }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(dialog) = this.dialog.as_mut().filter(|d| d.process.identity == id) {
                    dialog.busy = false;
                    dialog.message = result.err();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm(
        &mut self,
        process: Process,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.stop.is_some()
            || !self
                .processes
                .iter()
                .any(|p| p.identity == process.identity && p.can_signal)
        {
            return;
        }
        let previous = self.menu_return_focus.take().or_else(|| window.focused(cx));
        let focus = cx.focus_handle().tab_stop(true);
        focus.focus(window, cx);
        self.menu = None;
        self.stop = Some(StopRequest {
            process,
            action,
            focus,
            previous,
            pending: false,
            error: None,
        });
        cx.notify();
    }

    pub(super) fn cancel_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stop.as_ref().is_some_and(|stop| stop.pending) {
            return;
        }
        if let Some(previous) = self.stop.take().and_then(|stop| stop.previous) {
            if previous.is_rendered(window) {
                previous.focus(window, cx);
            } else {
                self.focus(window, cx);
            }
        }
        cx.notify();
    }

    fn submit_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stop) = self.stop.as_mut().filter(|stop| !stop.pending) else {
            return;
        };
        stop.pending = true;
        stop.error = None;
        let id = stop.process.identity.clone();
        let action = stop.action;
        let job = cx.background_spawn({
            let id = id.clone();
            async move { stop_process(&id, action) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Some(stop) = this
                    .stop
                    .as_mut()
                    .filter(|stop| stop.process.identity == id)
                {
                    stop.pending = false;
                    match result {
                        Ok(()) => {
                            this.notice = Some(rakit_core::i18n::tf(
                                "Signal sent to {0}.",
                                &[&stop.process.name],
                            ));
                            this.cancel_stop(window, cx);
                        }
                        Err(error) => stop.error = Some(error),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn stop_dialog(
        &self,
        stop: &StopRequest,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let viewport = window.viewport_size();
        let label = action_label(stop.action);
        let description = match stop.action {
            Action::Terminate => "This asks the process to exit. Unsaved work may be lost.",
            Action::ForceQuit => "This stops the process immediately. Unsaved work may be lost.",
        };
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("monitor-stop-backdrop")
                    .w(viewport.width)
                    .h(viewport.height)
                    .flex()
                    .items_center()
                    .justify_center()
                    .occlude()
                    .bg(rgba(0x00000066))
                    .text_color(rgb(theme.text))
                    .text_size(ui_text(12.))
                    .on_click(cx.listener(|this, _, window, cx| this.cancel_stop(window, cx)))
                    .child(
                        div()
                            .id("monitor-stop-dialog")
                            .role(Role::AlertDialog)
                            .aria_label(t(label))
                            .occlude()
                            .flex()
                            .flex_col()
                            .gap(px(12.))
                            .p(px(20.))
                            .w(px(400.).min(viewport.width - px(32.)))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.panel))
                            .shadow_lg()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(
                                div()
                                    .text_size(ui_text(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t(label)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                                        "{} (PID {})",
                                        stop.process.name, stop.process.pid
                                    )))
                                    .child(
                                        div()
                                            .text_color(rgb(theme.secondary))
                                            .child(t(description)),
                                    ),
                            )
                            .children(stop.error.as_ref().map(|error| {
                                div()
                                    .text_color(rgb(theme.error))
                                    .child(rakit_core::i18n::translate(error))
                            }))
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap(px(8.))
                                    .child(
                                        control(
                                            "monitor-stop-cancel",
                                            "Cancel",
                                            !stop.pending,
                                            theme,
                                        )
                                        .track_focus(&stop.focus)
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.cancel_stop(window, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        control(
                                            "monitor-stop-submit",
                                            if stop.pending { "Processing…" } else { label },
                                            !stop.pending,
                                            theme,
                                        )
                                        .text_color(rgb(theme.error))
                                        .on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.submit_stop(window, cx)
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            ),
        )
        .with_priority(5)
    }

    pub(super) fn overlay(
        &self,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(stop) = &self.stop {
            return Some(
                div()
                    .children(
                        self.dialog
                            .as_ref()
                            .map(|dialog| self.process_dialog(dialog, theme, window, cx)),
                    )
                    .child(self.stop_dialog(stop, theme, window, cx))
                    .into_any_element(),
            );
        }
        if let Some(dialog) = &self.dialog {
            return Some(
                self.process_dialog(dialog, theme, window, cx)
                    .into_any_element(),
            );
        }
        if let Some((metric, origin)) = self.kpi_detail {
            let reading = self.reading(metric, theme);
            let text_width = |value: &str| {
                let run = TextRun {
                    len: value.len(),
                    font: font(".SystemUIFont"),
                    color: black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                f32::from(
                    window
                        .text_system()
                        .shape_line(
                            value.to_owned().into(),
                            px(ui_text(12.).0 * f32::from(window.rem_size())),
                            &[run],
                            None,
                        )
                        .width,
                )
            };
            let width = reading
                .details
                .iter()
                .map(|(key, value)| text_width(t(key)) + text_width(value) + 38.)
                .fold(180., f32::max)
                .min(320.);
            return Some(
                self.popup(
                    origin,
                    width,
                    reading.details.len() as f32 * 24. + 18.,
                    theme,
                    window,
                    cx,
                    div().flex().flex_col().px(px(12.)).py(px(8.)).children(
                        reading.details.into_iter().map(|(key, value)| {
                            div()
                                .flex()
                                .justify_between()
                                .gap(px(12.))
                                .py(px(4.))
                                .child(div().text_color(rgb(theme.muted)).child(t(key)))
                                .child(div().min_w_0().text_right().child(value))
                        }),
                    ),
                )
                .into_any_element(),
            );
        }
        let (menu, origin) = self.menu.as_ref()?;
        let rows = match menu {
            Menu::Columns => COLUMNS
                .iter()
                .enumerate()
                .map(|(i, label)| {
                    let checked = i == 0 || !self.visibility.hidden_columns[i - 1];
                    menu_item(
                        ("monitor-visibility", i),
                        t(label),
                        if checked { "check" } else { "" },
                        i != 0,
                        theme,
                    )
                    .role(Role::MenuItemCheckBox)
                    .aria_toggled(if checked {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .when(i != 0, |el| {
                        el.on_click(cx.listener(move |this, _, window, cx| {
                            let mut visibility = this.visibility;
                            visibility.hidden_columns[i - 1] = !visibility.hidden_columns[i - 1];
                            if visibility.hidden_columns[i - 1]
                                && this
                                    .menu_return_focus
                                    .as_ref()
                                    .is_some_and(|focus| *focus == this.sort_focus[i])
                            {
                                this.menu_return_focus = Some(this.sort_focus[0].clone());
                            }
                            this.apply_visibility(visibility);
                            this.persist(Some(WidthChange::Visibility(this.visibility)), cx);
                            this.close_menu(window, cx);
                        }))
                    })
                })
                .chain(std::iter::once({
                    let hidden = self
                        .visibility
                        .hidden_columns
                        .into_iter()
                        .any(|hidden| hidden);
                    menu_item("monitor-show-all", t("Show all columns"), "", hidden, theme).when(
                        hidden,
                        |el| {
                            el.on_click(cx.listener(|this, _, window, cx| {
                                this.apply_visibility(Visibility {
                                    hidden_columns: [false; 5],
                                    ..this.visibility
                                });
                                this.persist(Some(WidthChange::Visibility(this.visibility)), cx);
                                this.close_menu(window, cx);
                            }))
                        },
                    )
                }))
                .collect::<Vec<_>>(),
            Menu::Process(process) => {
                let can_signal = self
                    .processes
                    .iter()
                    .any(|p| p.identity == process.identity && p.can_signal);
                let id = process.identity.clone();
                let name = process.name.clone();
                let pid = process.pid;
                let pinned = self.pinned.contains(&id);
                let mut items = vec![
                    menu_item(
                        "monitor-pin",
                        t(if pinned {
                            "Unpin process"
                        } else {
                            "Pin process"
                        }),
                        "pin",
                        true,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.pinned.remove(&id) {
                            this.pinned.insert(id.clone());
                        }
                        this.close_menu(window, cx);
                    })),
                    menu_item(
                        "monitor-copy-name",
                        t("Copy process name"),
                        "copy",
                        true,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_menu(window, cx);
                        this.copy(name.clone(), cx);
                    })),
                    menu_item("monitor-copy-pid", t("Copy PID"), "copy", true, theme).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.close_menu(window, cx);
                            this.copy(pid.to_string(), cx);
                        }),
                    ),
                ];
                items.extend(
                    [Action::Terminate, Action::ForceQuit]
                        .into_iter()
                        .map(|action| {
                            let process = process.clone();
                            menu_item(
                                action_label(action),
                                t(action_label(action)),
                                "debug-stop",
                                can_signal,
                                theme,
                            )
                            .when(can_signal, |el| {
                                el.on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm(process.clone(), action, window, cx)
                                }))
                            })
                        }),
                );
                items
            }
        };
        let separator = if matches!(menu, Menu::Columns) { 6 } else { 3 };
        let enabled = self.enabled_menu_items();
        let height = rows.len() as f32 * 26. + 19.;
        let menu =
            div()
                .flex()
                .flex_col()
                .p(px(4.))
                .children(rows.into_iter().enumerate().flat_map(|(index, row)| {
                    let divider = (index == separator).then(|| {
                        div()
                            .h(px(1.))
                            .my(px(4.))
                            .bg(rgb(theme.line))
                            .into_any_element()
                    });
                    divider.into_iter().chain(std::iter::once(
                        row.when(enabled.contains(&index), |el| {
                            el.track_focus(&self.menu_items[index])
                        })
                        .focus_visible(move |el| el.bg(rgb(theme.raised)))
                        .into_any_element(),
                    ))
                }));
        Some(
            self.popup(*origin, 206., height, theme, window, cx, menu)
                .into_any_element(),
        )
    }

    fn enabled_menu_items(&self) -> Vec<usize> {
        match self.menu.as_ref().map(|(menu, _)| menu) {
            Some(Menu::Columns) => {
                let show_all = self
                    .visibility
                    .hidden_columns
                    .into_iter()
                    .any(|hidden| hidden);
                (1..=if show_all { 6 } else { 5 }).collect()
            }
            Some(Menu::Process(process)) => {
                let can_signal = self
                    .processes
                    .iter()
                    .any(|p| p.identity == process.identity && p.can_signal);
                (0..=if can_signal { 4 } else { 2 }).collect()
            }
            None => Vec::new(),
        }
    }

    fn copy(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.menu = None;
        if let Some(dialog) = &mut self.dialog {
            dialog.message = Some("Copied to clipboard.".into());
        } else {
            self.notice = Some("Copied to clipboard.".into());
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn popup(
        &self,
        point: Point<Pixels>,
        width: f32,
        height: f32,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
        body: Div,
    ) -> impl IntoElement {
        let viewport = window.viewport_size();
        let width = px(width).min((viewport.width - px(16.)).max(px(0.)));
        let x = point
            .x
            .min((viewport.width - width - px(8.)).max(px(4.)))
            .max(px(4.));
        let y = if point.y + px(height + 8.) < viewport.height {
            point.y + px(4.)
        } else {
            (point.y - px(height + 4.)).max(px(4.))
        };
        deferred(
            anchored().position(gpui::point(px(0.), px(0.))).child(
                div()
                    .id("monitor-popover-layer")
                    .w(viewport.width)
                    .h(viewport.height)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.kpi_detail = None;
                            this.close_menu(window, cx);
                        }),
                    )
                    .child(
                        div()
                            .id("monitor-popover")
                            .when(self.menu.is_some(), |el| {
                                el.role(Role::Menu).on_key_down(cx.listener(
                                    |this, event: &KeyDownEvent, window, cx| {
                                        let forward = match event.keystroke.key.as_str() {
                                            "tab" => {
                                                this.close_menu(window, cx);
                                                return;
                                            }
                                            "down" => true,
                                            "up" => false,
                                            _ => return,
                                        };
                                        let items = this.enabled_menu_items();
                                        let focused = items
                                            .iter()
                                            .position(|&i| this.menu_items[i].is_focused(window));
                                        if let Some(next) = next_menu_item(&items, focused, forward)
                                        {
                                            this.menu_items[next].focus(window, cx);
                                        }
                                        cx.stop_propagation();
                                    },
                                ))
                            })
                            .absolute()
                            .left(x)
                            .top(y)
                            .w(width)
                            .occlude()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.panel))
                            .shadow_lg()
                            .text_size(ui_text(12.))
                            .text_color(rgb(theme.text))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(body),
                    ),
            ),
        )
        .with_priority(3)
    }

    fn process_dialog(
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
            ("Energy Impact", number(p.energy_impact, 1)),
            ("CPU Energy Share", ratio(p.power)),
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
            || icon("window", 19., theme.accent).into_any_element(),
            |image| img(image.clone()).size(px(19.)).into_any_element(),
        );
        let dialog_width = px(640.).min((viewport.width - px(40.)).max(px(0.)));
        let content_width = (f32::from(dialog_width) - 42.).max(0.);
        let stat_width = grid_cell_width((content_width - 26.).max(0.), 86., stats.len());
        let field_width = grid_cell_width(content_width, 120., fields.len());
        let dismiss = cx.listener(|this, _, window, cx| this.dismiss(window, cx));
        let card =
            div()
                .id("monitor-process-dialog")
                .role(Role::Dialog)
                .aria_label(p.name.clone())
                .occlude()
                .w(dialog_width)
                .max_h((viewport.height - px(40.)).max(px(0.)))
                .flex()
                .flex_col()
                .gap(px(14.))
                .p(px(20.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.panel))
                .shadow_lg()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(picture)
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_size(ui_text(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(p.name.clone()),
                        )
                        .child(
                            button("monitor-close-details", "x", "Close", theme)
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
                        .gap(px(14.))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(12.))
                                .p(px(12.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(rgb(theme.control_border))
                                .children(stats.into_iter().map(|(key, value)| {
                                    div().flex_none().w(px(stat_width)).child(
                                        detail_field(key, value, theme, false)
                                            .font_weight(FontWeight::SEMIBOLD),
                                    )
                                })),
                        )
                        .children(status.map(|status| {
                            div().text_color(rgb(theme.muted)).child(status.to_string())
                        }))
                        .when(!fields.is_empty(), |body| {
                            body.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(12.))
                                    .py(px(14.))
                                    .border_b_1()
                                    .border_color(rgb(theme.control_border))
                                    .children(fields.into_iter().map(|(key, value)| {
                                        div()
                                            .flex_none()
                                            .w(px(field_width))
                                            .child(detail_field(key, value, theme, false))
                                    })),
                            )
                        })
                        .children(
                            paths
                                .into_iter()
                                .map(|(key, value)| detail_field(key, value, theme, false)),
                        ),
                )
                .children(dialog.message.as_ref().map(|message| {
                    div()
                        .text_color(rgb(theme.secondary))
                        .child(rakit_core::i18n::translate(message))
                }))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            control("monitor-copy-summary", "Copy summary", true, theme).on_click(
                                cx.listener(move |this, _, _, cx| this.copy(summary.clone(), cx)),
                            ),
                        )
                        .child(
                            control(
                                "monitor-reveal",
                                "Show in Finder",
                                !exited
                                    && !dialog.busy
                                    && details.is_some_and(|d| d.executable.is_some()),
                                theme,
                            )
                            .when(
                                !exited
                                    && !dialog.busy
                                    && details.is_some_and(|d| d.executable.is_some()),
                                |el| el.on_click(cx.listener(|this, _, _, cx| this.finder(cx))),
                            ),
                        )
                        .children([Action::Terminate, Action::ForceQuit].into_iter().map(
                            |action| {
                                let p = p.clone();
                                control(
                                    action_label(action),
                                    action_label(action),
                                    p.can_signal && !exited,
                                    theme,
                                )
                                .text_color(rgb(if p.can_signal && !exited {
                                    theme.error
                                } else {
                                    theme.muted
                                }))
                                .when(
                                    p.can_signal && !exited,
                                    |el| {
                                        el.on_click(cx.listener(move |this, _, window, cx| {
                                            this.confirm(p.clone(), action, window, cx);
                                        }))
                                    },
                                )
                            },
                        )),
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
                    .bg(rgba(0x00000066))
                    .text_color(rgb(theme.text))
                    .text_size(ui_text(12.))
                    .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx)))
                    .child(card),
            ),
        )
        .with_priority(4)
    }
}

fn action_label(action: Action) -> &'static str {
    match action {
        Action::Terminate => "Terminate",
        Action::ForceQuit => "Force Quit",
    }
}

fn control(
    id: impl Into<ElementId>,
    label: &'static str,
    enabled: bool,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .when(enabled, |el| el.tab_index(0))
        .rounded(px(5.))
        .border_1()
        .border_color(rgb(theme.line))
        .px(px(8.))
        .py(px(4.))
        .bg(rgb(theme.control))
        .child(t(label))
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(move |el| el.bg(rgb(theme.raised)))
        })
        .when(!enabled, |el| el.text_color(rgb(theme.muted)))
}

fn menu_item(
    id: impl Into<ElementId>,
    label: &'static str,
    glyph: &'static str,
    enabled: bool,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::MenuItem)
        .when(enabled, |el| el.tab_index(0))
        .h(px(26.))
        .rounded(px(4.))
        .px(px(6.))
        .flex()
        .items_center()
        .gap(px(7.))
        .child(div().w(px(15.)).when(!glyph.is_empty(), |el| {
            el.child(icon(glyph, 14., theme.muted))
        }))
        .child(label)
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(move |el| el.bg(rgb(theme.raised)))
        })
        .when(!enabled, |el| el.text_color(rgb(theme.muted)))
}

fn detail_field(label: &'static str, value: String, theme: Theme, emphasize: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(3.))
        .min_w_0()
        .child(
            div()
                .text_color(rgb(theme.muted))
                .text_size(ui_text(11.))
                .child(t(label)),
        )
        .child(
            div()
                .when(emphasize, |el| el.font_weight(FontWeight::SEMIBOLD))
                .child(gpui_kit::component::label::Label::new(value).selectable(true)),
        )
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

fn grid_cell_width(width: f32, minimum: f32, count: usize) -> f32 {
    let gap = 12.;
    let columns = (((width + gap) / (minimum + gap)) as usize).clamp(1, count.max(1));
    (width - gap * (columns - 1) as f32) / columns as f32
}

fn next_menu_item(items: &[usize], focused: Option<usize>, forward: bool) -> Option<usize> {
    let last = items.len().checked_sub(1)?;
    let next = match (focused, forward) {
        (Some(index), true) if index < last => index + 1,
        (Some(index), false) if index > 0 => index - 1,
        (_, true) => 0,
        (_, false) => last,
    };
    items.get(next).copied()
}

#[cfg(test)]
mod tests {
    use super::{grid_cell_width, next_menu_item};

    #[test]
    fn detail_grid_wraps_cells_at_legacy_minimum_width() {
        assert_eq!(grid_cell_width(478., 86., 5), 86.);
        assert_eq!(grid_cell_width(200., 120., 7), 200.);
        assert_eq!(grid_cell_width(252., 120., 7), 120.);
        assert_eq!(grid_cell_width(0., 120., 0), 0.);
    }

    #[test]
    fn keyboard_menu_wraps_and_ignores_disabled_items() {
        let available = [1, 2, 3, 5];
        assert_eq!(next_menu_item(&available, Some(3), true), Some(1));
        assert_eq!(next_menu_item(&available, Some(0), false), Some(5));
        assert_eq!(next_menu_item(&available, Some(2), true), Some(5));
        assert_eq!(next_menu_item(&[], None, true), None);
    }
}
