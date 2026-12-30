use super::*;

impl Render for TraceroutePane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let host = self.host(window, cx);
        if self.pending_focus.replace(false) {
            self.focus(window, cx);
        }
        let running = self.cancel.is_some();
        host.update(cx, |host, _| host.disabled = running);
        let saved = match self.page {
            Page::Saved(id) => self.history.iter().find(|entry| entry.id == id),
            _ => None,
        };
        let saved_host = saved.map(|entry| entry.result.host.clone());
        let saved_date = saved.map(|entry| date(entry.completed_at));
        let listing = self.page == Page::History;
        let report = match self.page {
            Page::Current => Some(self.snapshot.clone()),
            Page::Saved(_) => saved.map(|entry| entry.result.clone()),
            Page::History => None,
        }
        .filter(|report| !report.host.is_empty() && report.status != "idle");
        let typed = host.read(cx).value(cx);
        let trace_host = saved_host.clone().unwrap_or_else(|| typed.clone());
        let hops = report.as_ref().map_or(0, |report| report.hops.len());
        let trace_label = t(if running {
            "Stop trace"
        } else if saved_host.is_some() || hops > 0 {
            "Trace again"
        } else {
            "Start trace"
        });
        let can_trace = running || (!self.busy && !trace_host.trim().is_empty());
        let trace_button = {
            let target = trace_host.clone();
            ui::run_button(
                "trace-toggle",
                running,
                trace_label,
                can_trace,
                theme,
                cx.listener(move |pane, _, _, cx| {
                    if pane.cancel.is_some() {
                        pane.stop(cx);
                    } else {
                        pane.start(target.clone(), cx);
                    }
                }),
            )
        };
        let live = self.page == Page::Current;
        let mut trace_button = Some(trace_button);
        let clear: ui::Clear = {
            let pane = cx.entity().downgrade();
            Rc::new(move |_, cx| {
                let _ = pane.update(cx, |pane, cx| {
                    if pane.page == Page::Current {
                        pane.snapshot = Snapshot::default();
                        pane.expanded = None;
                        cx.notify();
                    } else {
                        pane.show(Page::History, cx);
                    }
                });
            })
        };
        let actions_host = report
            .as_ref()
            .map_or_else(|| trace_host.clone(), |report| report.host.clone());

        let recorded = saved_date.clone().or_else(|| {
            let id = report.as_ref()?.history_id?;
            let entry = self.history.iter().find(|entry| entry.id == id)?;
            Some(date(entry.completed_at))
        });
        let copy = report
            .as_ref()
            .filter(|report| !report.hops.is_empty())
            .map(|result| copy_report(result, recorded, self.copied.as_deref()));
        let toolbar = ui::toolbar(theme)
            .when(live, |toolbar| {
                toolbar.child(ui::form().child(host.clone()).children(trace_button.take()))
            })
            .child(
                ui::actions()
                    .when(running || saved_host.is_some(), |actions| {
                        actions.children(trace_button.take())
                    })
                    .child(ui::host_actions(
                        "trace-tools",
                        actions_host,
                        Some(HostTool::Traceroute),
                        Some((report.is_some() && !running && !self.busy, clear)),
                    ))
                    .when_some(copy, |actions, (text, copied)| {
                        actions.child(ui::icon_button(
                            "trace-copy",
                            if copied { "check" } else { "copy" },
                            t(if copied {
                                "Report copied"
                            } else {
                                "Copy report"
                            }),
                            true,
                            theme,
                            cx.listener(move |pane, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                pane.copied = Some(text.clone());
                                cx.notify();
                            }),
                        ))
                    })
                    .child(ui::text_button(
                        "trace-history-toggle",
                        Some(if live {
                            "rotate-ccw-clock"
                        } else {
                            "arrow-left"
                        }),
                        t(if live { "History" } else { "Current trace" }),
                        true,
                        theme,
                        cx.listener(move |pane, _, window, cx| {
                            pane.show(if live { Page::History } else { Page::Current }, cx);
                            pane.focus(window, cx);
                        }),
                    )),
            );

        let stats = report.as_ref().map(|report| {
            let target = average(
                report
                    .hops
                    .iter()
                    .flat_map(|hop| &hop.probes)
                    .filter(|probe| target_reply(probe, report))
                    .filter_map(|probe| probe.rtt_ms),
            );
            let tone = match report.status.as_str() {
                "reached" => Tone::Success,
                "error" => Tone::Error,
                "cancelled" => Tone::Warning,
                _ => Tone::Accent,
            };
            (
                ui::badge(outcome(report), tone, theme),
                (!report.hops.is_empty())
                    .then(|| ui::badge(hop_count(route_length(report)), Tone::Neutral, theme)),
                target.map(|ms| {
                    ui::badge(
                        format!("{} {}", t("Target RTT"), latency(Some(ms))),
                        Tone::Neutral,
                        theme,
                    )
                }),
            )
        });
        let count = self.history.len();
        let mut heading =
            ui::summary().child(ui::title(t(if listing { "History" } else { "Route" })));
        if listing {
            heading = heading.child(ui::badge(count.to_string(), Tone::Neutral, theme));
        }
        if let Some((status, hops, target)) = stats {
            heading = heading.child(status).children(hops).children(target);
        }
        let caption = match (&saved_host, &report) {
            (Some(host), _) => Some(format!(
                "{host} · {}",
                saved_date.clone().unwrap_or_default()
            )),
            (None, Some(report)) if live => Some(match report.address {
                Some(address) if address.to_string() != report.host => {
                    format!("{} → {address}", report.host)
                }
                _ => report.host.clone(),
            }),
            _ => None,
        };
        let results = ui::results_toolbar().child(heading).child(
            ui::actions()
                .children(caption.map(|caption| {
                    div()
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.secondary))
                        .truncate()
                        .child(caption)
                }))
                .when(saved_host.is_some(), |actions| {
                    actions.child(ui::text_button(
                        "trace-back",
                        None,
                        t("Back to history"),
                        true,
                        theme,
                        cx.listener(|pane, _, _, cx| pane.show(Page::History, cx)),
                    ))
                }),
        );

        let note = report
            .as_ref()
            .filter(|report| report.status == "incomplete")
            .map(|report| {
                let last = report
                    .hops
                    .iter()
                    .rev()
                    .find(|hop| hop.probes.iter().any(|probe| probe.rtt_ms.is_some()));
                let mut note = t("No target reply; filtering is possible.").to_owned();
                if let Some(hop) = last {
                    note.push(' ');
                    note.push_str(&tf("Last reply: hop {0}.", &[&hop.ttl.to_string()]));
                }
                note
            });

        let mut body = div()
            .id("trace-results")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll();
        if listing {
            let rows: Vec<_> = self
                .history
                .iter()
                .map(|entry| self.history_row(entry, theme, cx))
                .collect();
            body = body.children(rows);
            if count == 0 && self.error.is_none() {
                body = body.child(if self.busy {
                    ui::loading(t("Loading history…"), theme)
                } else {
                    ui::empty(
                        "rotate-ccw-clock",
                        t("No saved traces yet."),
                        Some(
                            t("Completed traces appear here when history is enabled in Settings.")
                                .into(),
                        ),
                        theme,
                    )
                });
            }
        } else if let Some(report) = report.as_ref().filter(|report| !report.hops.is_empty()) {
            let largest = report
                .hops
                .iter()
                .filter_map(|hop| average(hop.probes.iter().filter_map(|probe| probe.rtt_ms)))
                .fold(0.0, f64::max);
            let rows: Vec<_> = report
                .hops
                .iter()
                .map(|hop| self.hop_row(report, hop, largest, theme, cx))
                .collect();
            body = body.children(rows);
        } else {
            body = body.child(ui::empty(
                "hierarchy",
                t(if running {
                    "Waiting for hop responses…"
                } else {
                    "Enter a host to start a trace."
                }),
                None,
                theme,
            ));
        }

        // While the delete dialog is open it shows its own error.
        let mut messages: Vec<String> = self
            .error
            .clone()
            .filter(|_| self.deleting.is_none())
            .into_iter()
            .collect();
        if let Some(report) = &report {
            messages.extend(report.error.clone());
            messages.extend(report.history_error.clone());
        }
        let dialog = self.deleting.and_then(|id| {
            let entry = self.history.iter().find(|entry| entry.id == id)?;
            let what = format!("{} · {}", entry.result.host, date(entry.completed_at));
            let dismiss = cx.entity().downgrade();
            Some(ui::modal(
                t("Delete saved trace?"),
                theme,
                vec![
                    div()
                        .text_color(rgb(theme.secondary))
                        .child(what)
                        .into_any_element(),
                    div()
                        .text_color(rgb(theme.error))
                        .children(self.error.as_deref().map(translate))
                        .into_any_element(),
                    ui::dialog_actions(theme)
                        .child(ui::text_button(
                            "trace-delete-cancel",
                            None,
                            t("Cancel"),
                            true,
                            theme,
                            cx.listener(|pane, _, _, cx| {
                                pane.deleting = None;
                                pane.error = None;
                                cx.notify();
                            }),
                        ))
                        .child(
                            ui::text_button(
                                "trace-delete-confirm",
                                None,
                                t(if self.busy { "Processing…" } else { "Delete" }),
                                !self.busy,
                                theme,
                                cx.listener(move |pane, _, _, cx| {
                                    pane.delete(Some(id), cx);
                                }),
                            )
                            .text_color(rgb(theme.error)),
                        )
                        .into_any_element(),
                ],
                false,
                move |_, cx| {
                    let _ = dismiss.update(cx, |pane, cx| {
                        pane.deleting = None;
                        pane.error = None;
                        cx.notify();
                    });
                },
            ))
        });
        let pending = self.pending_host.clone().filter(|_| live);
        let head: &[(&str, Col, bool)] = if listing { &HISTORY } else { &HOPS };

        self.toasts.show(messages, window, cx);
        ui::page(theme)
            .on_action(cx.listener(Self::escape))
            .when_some(pending, |page, address| {
                let chosen = address.clone();
                page.child(ui::use_host(
                    address,
                    !running,
                    theme,
                    cx.listener(move |pane, _, window, cx| {
                        if let Some(host) = &pane.input {
                            host.update(cx, |host, cx| host.set(chosen.clone(), window, cx));
                        }
                        pane.pending_host = None;
                        cx.notify();
                    }),
                    cx.listener(|pane, _, _, cx| {
                        pane.pending_host = None;
                        cx.notify();
                    }),
                ))
            })
            .child(toolbar)
            .child(results)
            .children(note.map(|note| {
                div()
                    .px(px(12.))
                    .pb(px(8.))
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.secondary))
                    .child(note)
            }))
            .child(ui::table(ui::table_head(head, theme), body, theme))
            .children(dialog.map(|dialog| ui::window_layer(dialog, 2, theme, window)))
    }
}
