use super::{
    HostTool,
    host_input::{HostInput, Submit},
    ping::timestamp,
    ui::{self, Col, Tone},
};
use crate::{
    icons::icon,
    prefs::{Prefs, ui_text},
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::Escape;
use rakit_core::{
    DataDir,
    i18n::{t, tf, translate},
    theme::Theme,
};
use rakit_network::traceroute::{self, HistoryEntry, Hop, Options, Snapshot};
use std::{
    cell::Cell,
    collections::BTreeSet,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Current,
    History,
    Saved(i64),
}

pub(super) struct TraceroutePane {
    toasts: crate::ui::Toasts,
    data: DataDir,
    input: Option<Entity<HostInput>>,
    deleting: Option<i64>,
    copied: bool,
    pending_focus: Cell<bool>,
    completion: Option<async_channel::Receiver<()>>,
    page: Page,
    expanded: Option<u8>,
    snapshot: Snapshot,
    visible: bool,
    live: Option<Arc<Mutex<Snapshot>>>,
    polling: Option<Task<()>>,
    cancel: Option<Arc<AtomicBool>>,
    pending_host: Option<String>,
    history: Vec<HistoryEntry>,
    history_dirty: bool,
    error: Option<String>,
    busy: bool,
}

impl Drop for TraceroutePane {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
        }
    }
}

impl TraceroutePane {
    pub(super) fn new(data: DataDir, cx: &mut Context<Self>) -> Self {
        cx.on_app_quit(|pane, _| {
            if let Some(cancel) = &pane.cancel {
                cancel.store(true, Ordering::Release);
            }
            let completion = pane.completion.clone();
            async move {
                if let Some(completion) = completion {
                    let _ = completion.recv().await;
                }
            }
        })
        .detach();
        Self {
            toasts: Default::default(),
            data,
            input: None,
            deleting: None,
            copied: false,
            pending_focus: Cell::new(false),
            completion: None,
            page: Page::Current,
            expanded: None,
            snapshot: Snapshot::default(),
            visible: false,
            live: None,
            polling: None,
            cancel: None,
            pending_host: None,
            history: vec![],
            history_dirty: true,
            error: None,
            busy: false,
        }
    }

    fn io<R: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(DataDir) -> Result<R, String> + Send + 'static,
        done: impl FnOnce(&mut Self, R) + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let data = self.data.clone();
        let job = cx.background_spawn(async move { work(data) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |pane, cx| {
                pane.busy = false;
                match result {
                    Ok(result) => done(pane, result),
                    Err(error) => pane.error = Some(error),
                }
                if pane.page == Page::History && pane.history_dirty {
                    pane.load_history(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Settings can delete saved traces while this pane is alive.
    pub(super) fn reload_history(&mut self, cx: &mut Context<Self>) {
        self.history_dirty = true;
        if self.visible && self.page == Page::History {
            self.load_history(cx);
        }
    }

    fn load_history(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            self.history_dirty = false;
            self.io(
                cx,
                |data| traceroute::history(&data),
                |pane, history| pane.history = history,
            );
        }
    }

    fn show(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.copied = false;
        self.deleting = None;
        self.expanded = None;
        self.error = None;
        if page == Page::History {
            self.history_dirty = true;
            self.load_history(cx);
        }
        cx.notify();
    }

    fn start(&mut self, host: String, cx: &mut Context<Self>) {
        if self.cancel.is_some() || self.busy {
            return;
        }
        let host = match traceroute::validate_host(&host) {
            Ok(host) => host,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        self.show(Page::Current, cx);
        self.snapshot = Snapshot {
            status: "resolving".into(),
            host: host.clone(),
            ..Snapshot::default()
        };
        let live = Arc::new(Mutex::new(self.snapshot.clone()));
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        let data = self.data.clone();
        let live_worker = live.clone();
        self.live = Some(live);
        let (complete, completion) = async_channel::bounded(1);
        self.completion = Some(completion);
        let job = cx.background_spawn(async move {
            let options = Options::load(&data);
            let result = traceroute::run(&data, &host, options, &cancel, &live_worker);
            drop(complete);
            result
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |pane, cx| {
                pane.cancel = None;
                pane.completion = None;
                pane.live = None;
                pane.polling = None;
                match result {
                    Ok(snapshot) => {
                        if snapshot.history_id.is_some() {
                            pane.history_dirty = true;
                            if pane.page == Page::History {
                                pane.load_history(cx);
                            }
                        }
                        pane.snapshot = snapshot;
                    }
                    Err(error) => pane.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        self.poll(cx);
        cx.notify();
    }

    pub(super) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.poll(cx);
            if self.page == Page::History {
                self.history_dirty = true;
                self.load_history(cx);
            }
        } else {
            self.polling = None;
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let Some(live) = self
            .live
            .clone()
            .filter(|_| self.visible && self.polling.is_none())
        else {
            return;
        };
        self.polling = Some(cx.spawn(async move |this, cx| {
            loop {
                let snapshot = live.lock().unwrap().clone();
                if this
                    .update(cx, |pane, cx| {
                        if pane.snapshot.status != snapshot.status
                            || pane.snapshot.hops.len() != snapshot.hops.len()
                        {
                            pane.snapshot = snapshot;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
        }));
    }

    fn start_input(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Current
            && let Some(input) = &self.input
        {
            let host = input.read(cx).value(cx);
            self.start(host, cx);
        }
    }

    fn delete(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        self.io(
            cx,
            move |data| traceroute::remove_history(&data, id),
            move |pane, ()| {
                match id {
                    Some(id) => pane.history.retain(|entry| entry.id != id),
                    None => pane.history.clear(),
                }
                pane.deleting = None;
                if matches!(pane.page, Page::Saved(_)) {
                    pane.page = Page::History;
                }
            },
        );
    }
}

const HOPS: [(&str, Col, bool); 4] = [
    ("Hop", Col::Flex(10.), false),
    ("Router", Col::Flex(40.), false),
    ("Latency", Col::Flex(35.), false),
    ("Replies", Col::Flex(15.), false),
];

const HISTORY: [(&str, Col, bool); 5] = [
    ("Host", Col::Flex(30.), false),
    ("Date", Col::Flex(24.), false),
    ("Hops", Col::Flex(9.), false),
    ("Status", Col::Flex(31.), false),
    ("", Col::Fixed(40.), false),
];

impl TraceroutePane {
    fn host(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<HostInput> {
        if let Some(host) = &self.input {
            return host.clone();
        }
        let data = self.data.clone();
        let host = cx.new(|cx| HostInput::new(data, window, cx));
        cx.subscribe(&host, |pane, _, _: &Submit, cx| pane.start_input(cx))
            .detach();
        cx.observe(&host, |_, _, cx| cx.notify()).detach();
        self.input = Some(host.clone());
        host
    }

    pub(super) fn offer_host(
        &mut self,
        address: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(address) = traceroute::validate_host(address) else {
            return;
        };
        self.show(Page::Current, cx);
        let host = self.host(window, cx);
        let current = host.read(cx).value(cx);
        if self.cancel.is_none()
            && (current.trim().is_empty() || current.eq_ignore_ascii_case(&address))
        {
            host.update(cx, |host, cx| host.set(address, window, cx));
            self.pending_host = None;
        } else {
            self.pending_host = Some(address);
        }
        self.focus(window, cx);
        cx.notify();
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if self.page != Page::Current {
            return;
        }
        if let Some(host) = &self.input {
            host.clone().update(cx, |host, cx| host.focus(window, cx));
        } else {
            self.pending_focus.set(true);
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Release);
        }
        cx.notify();
    }

    fn escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        if self.deleting.take().is_some() {
            self.error = None;
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    fn hop_row(
        &self,
        snapshot: &Snapshot,
        hop: &Hop,
        largest: f64,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let ttl = hop.ttl;
        let open = self.expanded == Some(ttl);
        let target = hop.probes.iter().any(|probe| target_reply(probe, snapshot));
        let replies = hop
            .probes
            .iter()
            .filter(|probe| probe.rtt_ms.is_some())
            .count();
        let ms = average(hop.probes.iter().filter_map(|probe| probe.rtt_ms));
        let codes = hop
            .probes
            .iter()
            .filter_map(|probe| probe.annotation.as_deref())
            .filter_map(annotation)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(" · ");
        let answered = hop.probes.iter().any(|probe| probe.address.is_some());
        let secondary = rgb(theme.secondary);
        let row = ui::table_row(("trace-hop", usize::from(ttl)), theme)
            .tab_index(0)
            .cursor_pointer()
            .on_click(cx.listener(move |pane, _, _, cx| {
                pane.expanded = (pane.expanded != Some(ttl)).then_some(ttl);
                cx.notify();
            }))
            .child(
                ui::cell(HOPS[0].1)
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_color(secondary)
                    .child(icon(
                        if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.,
                        theme.secondary,
                    ))
                    .child(ttl.to_string()),
            )
            .child(
                ui::cell(HOPS[1].1)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(5.))
                                    .rounded_full()
                                    .bg(rgb(if target { theme.accent } else { theme.muted })),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .when(!answered, |name| name.text_color(secondary))
                                    .child(router(hop)),
                            )
                            .when(target, |router| {
                                router.child(
                                    div()
                                        .text_size(ui_text(11.))
                                        .text_color(rgb(theme.accent))
                                        .child(t("Target")),
                                )
                            }),
                    )
                    .when(!codes.is_empty(), |cell| {
                        cell.child(
                            div()
                                .truncate()
                                .ml(px(12.))
                                .mt(px(3.))
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.warning))
                                .child(codes),
                        )
                    }),
            )
            .child(
                ui::cell(HOPS[2].1)
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(div().flex_none().w(px(68.)).child(latency(ms)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(12.))
                            .h(px(4.))
                            .rounded(px(2.))
                            .overflow_hidden()
                            .bg(rgb(theme.raised))
                            .when_some(ms.filter(|_| largest > 0.), |track, ms| {
                                track.child(div().h_full().w(relative((ms / largest) as f32)).bg(
                                    if target {
                                        ui::alpha(theme.accent, 0xcc)
                                    } else {
                                        ui::alpha(theme.secondary, 0x80)
                                    },
                                ))
                            }),
                    ),
            )
            .child(
                ui::cell(HOPS[3].1)
                    .text_size(ui_text(11.))
                    .text_color(secondary)
                    .child(format!("{replies}/{}", hop.probes.len())),
            );
        // An open hop and its probes read as one card.
        div()
            .flex_none()
            .mb(px(2.))
            .rounded(px(crate::ui::CARD_RADIUS))
            .when(open, |card| {
                card.mb(px(6.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .bg(ui::alpha(theme.heading, 0x08))
            })
            .child(row)
            .when(open, |card| {
                card.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .px(px(12.))
                        .pt(px(4.))
                        .pb(px(12.))
                        .children(hop.probes.iter().enumerate().map(|(index, probe)| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(3.))
                                .px(px(12.))
                                .py(px(10.))
                                .rounded(px(crate::ui::CARD_RADIUS))
                                .border_1()
                                .border_color(rgb(theme.line))
                                .bg(rgb(theme.surface))
                                .child(
                                    div()
                                        .text_size(ui_text(11.))
                                        .text_color(rgb(theme.muted))
                                        .child(format!("{} {}", t("Probe"), index + 1)),
                                )
                                .child(
                                    div()
                                        .text_size(ui_text(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.heading))
                                        .child(latency(probe.rtt_ms)),
                                )
                                .child(div().truncate().text_color(secondary).child(
                                    probe.address.map_or_else(
                                        || t("No response").to_owned(),
                                        |ip| ip.to_string(),
                                    ),
                                ))
                                .children(
                                    probe.annotation.clone().map(|code| {
                                        div().text_color(rgb(theme.warning)).child(code)
                                    }),
                                )
                        })),
                )
            })
    }

    fn history_row(
        &self,
        entry: &HistoryEntry,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = entry.id;
        let secondary = rgb(theme.secondary);
        let reached = entry.result.status == "reached";
        ui::table_row(("trace-history", id as usize), theme)
            .tab_index(0)
            .cursor_pointer()
            .on_click(cx.listener(move |pane, _, _, cx| pane.show(Page::Saved(id), cx)))
            .child(
                ui::cell(HISTORY[0].1)
                    .child(div().truncate().child(entry.result.host.clone()))
                    .children(entry.result.address.map(|address| {
                        div()
                            .mt(px(3.))
                            .text_size(ui_text(11.))
                            .text_color(secondary)
                            .child(address.to_string())
                    })),
            )
            .child(ui::cell(HISTORY[1].1).child(date(entry.completed_at)))
            .child(
                ui::cell(HISTORY[2].1)
                    .text_size(ui_text(11.))
                    .text_color(secondary)
                    .child(entry.result.hops.len().to_string()),
            )
            .child(
                ui::cell(HISTORY[3].1)
                    .text_color(if reached {
                        rgb(theme.success)
                    } else {
                        secondary
                    })
                    .child(outcome(&entry.result)),
            )
            .child(
                ui::cell(HISTORY[4].1).child(ui::row_actions().child(ui::icon_button(
                    ("trace-delete", id as usize),
                    "x",
                    t("Delete from history"),
                    !self.busy && self.data.is_writable(),
                    theme,
                    cx.listener(move |pane, _, _, cx| {
                        cx.stop_propagation();
                        pane.deleting = Some(id);
                        pane.error = None;
                        cx.notify();
                    }),
                ))),
            )
    }
}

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
        let copy = report.clone().filter(|report| !report.hops.is_empty());
        let recorded = saved_date.clone().or_else(|| {
            let id = report.as_ref()?.history_id?;
            let entry = self.history.iter().find(|entry| entry.id == id)?;
            Some(date(entry.completed_at))
        });
        let copied = self.copied;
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
                    .when_some(copy, |actions, result| {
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
                                cx.write_to_clipboard(ClipboardItem::new_string(report_text(
                                    &result,
                                    recorded.clone(),
                                )));
                                pane.copied = true;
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

fn date(ms: u64) -> String {
    let text = timestamp(i64::try_from(ms).ok());
    // Seconds are noise in a list of traces.
    text.get(..16).map(str::to_owned).unwrap_or(text)
}

fn target_reply(probe: &traceroute::Probe, snapshot: &Snapshot) -> bool {
    probe.rtt_ms.is_some()
        && probe.address == snapshot.address
        && probe.annotation.as_deref().is_none_or(|code| code == "!")
}

fn average(mut values: impl Iterator<Item = f64>) -> Option<f64> {
    let first = values.next()?;
    Some(values.enumerate().fold(first, |mean, (index, value)| {
        mean + (value - mean) / (index + 2) as f64
    }))
}

fn latency(value: Option<f64>) -> String {
    ui::milliseconds(value)
}

fn outcome(snapshot: &Snapshot) -> &'static str {
    t(match snapshot.status.as_str() {
        "resolving" => "Resolving…",
        "running" => "Tracing…",
        "reached" => "Target replied",
        "incomplete"
            if snapshot
                .hops
                .iter()
                .all(|hop| hop.probes.iter().all(|probe| probe.rtt_ms.is_none())) =>
        {
            "No replies"
        }
        "incomplete" => "Trace incomplete",
        "cancelled" => "Stopped",
        "error" => "Trace failed",
        _ => "Ready",
    })
}

fn router(hop: &Hop) -> String {
    let mut addresses = hop.probes.iter().filter_map(|probe| probe.address);
    let Some(first) = addresses.next() else {
        return t("No response").into();
    };
    let extra = addresses
        .filter(|address| *address != first)
        .collect::<BTreeSet<_>>()
        .len();
    if extra == 0 {
        first.to_string()
    } else {
        format!("{first} +{extra}")
    }
}

fn annotation(code: &str) -> Option<&'static str> {
    match code {
        "!H" => Some(t("Host unreachable")),
        "!N" => Some(t("Network unreachable")),
        "!P" => Some(t("Protocol unreachable")),
        "!X" => Some(t("Probe blocked")),
        code if code.starts_with("!F") => Some(t("Fragmentation needed")),
        "!" => None,
        _ => Some(t("Response code")),
    }
}

/// The hop that answered as the target, or the last one listed.
fn route_length(snapshot: &Snapshot) -> usize {
    snapshot
        .hops
        .iter()
        .find(|hop| hop.probes.iter().any(|probe| target_reply(probe, snapshot)))
        .map_or(snapshot.hops.len(), |hop| usize::from(hop.ttl))
}

fn hop_count(count: usize) -> String {
    tf(
        if count == 1 { "{0} hop" } else { "{0} hops" },
        &[&count.to_string()],
    )
}

fn report_text(snapshot: &Snapshot, recorded: Option<String>) -> String {
    use std::fmt::Write;
    let target = average(
        snapshot
            .hops
            .iter()
            .flat_map(|hop| &hop.probes)
            .filter(|probe| target_reply(probe, snapshot))
            .filter_map(|probe| probe.rtt_ms),
    );
    let mut text = format!("RaKit · Traceroute · {}", snapshot.host);
    if let Some(address) = snapshot.address {
        let _ = write!(text, " ({address})");
    }
    let _ = write!(
        text,
        "\n{} · {} · {}: {}\n",
        outcome(snapshot),
        hop_count(route_length(snapshot)),
        t("Target RTT"),
        latency(target)
    );
    if let Some(recorded) = recorded {
        let _ = writeln!(text, "{}: {recorded}", t("Date"));
    }
    let _ = writeln!(
        text,
        "UDP · IPv4 · {}: {} · {}: {} s",
        t("Maximum hops"),
        snapshot.max_hops,
        t("Probe timeout"),
        snapshot.wait_seconds
    );
    let _ = write!(
        text,
        "{}\t{}\t{}\t{}",
        t("Hop"),
        t("Router"),
        t("Average RTT"),
        t("Replies")
    );
    for hop in &snapshot.hops {
        let mut addresses: Vec<String> = Vec::new();
        for address in hop.probes.iter().filter_map(|probe| probe.address) {
            if !addresses.contains(&address.to_string()) {
                addresses.push(address.to_string());
            }
        }
        let addresses = if addresses.is_empty() {
            t("No response").into()
        } else {
            addresses.join(", ")
        };
        let replies = hop
            .probes
            .iter()
            .filter(|probe| probe.rtt_ms.is_some())
            .count();
        let _ = write!(
            text,
            "\n{}\t{addresses}\t{}\t{replies}/{}",
            hop.ttl,
            latency(average(hop.probes.iter().filter_map(|probe| probe.rtt_ms))),
            hop.probes.len()
        );
        for (index, probe) in hop.probes.iter().enumerate() {
            let address = probe
                .address
                .map_or_else(|| "—".into(), |ip| ip.to_string());
            let _ = write!(
                text,
                "\n  {}: {address} · {}",
                tf("Probe {0}", &[&(index + 1).to_string()]),
                latency(probe.rtt_ms)
            );
            if let Some(code) = &probe.annotation {
                let _ = write!(text, " {code}");
            }
        }
    }
    let _ = write!(
        text,
        "\n{}",
        t("RTT is round-trip time, not added delay. Missing replies may be filtered.")
    );
    text
}
