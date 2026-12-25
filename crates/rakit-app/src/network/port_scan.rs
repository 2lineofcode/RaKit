use super::{
    HostTool,
    host_input::{HostInput, Submit},
    ui::{self, Col, Tone},
};
use crate::prefs::Prefs;
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState};
use rakit_core::{
    DataDir,
    i18n::{t, tf, translate},
};
use rakit_network::{
    host_history,
    port_scan::{self, Snapshot},
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(super) struct ScanJob<S> {
    pub state: Arc<Mutex<S>>,
    pub cancel: Arc<AtomicBool>,
    finished: async_channel::Receiver<()>,
}

impl<S> ScanJob<S> {
    pub(super) fn new(snapshot: S) -> (Self, async_channel::Sender<()>) {
        let (signal, finished) = async_channel::bounded(1);
        (
            Self {
                state: Arc::new(Mutex::new(snapshot)),
                cancel: Arc::new(AtomicBool::new(false)),
                finished,
            },
            signal,
        )
    }

    pub(super) fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub(super) fn finish(&self) -> async_channel::Receiver<()> {
        self.stop();
        self.finished.clone()
    }
}

impl<S> Drop for ScanJob<S> {
    fn drop(&mut self) {
        self.stop();
    }
}

type Field = (Entity<InputState>, Subscription);

pub(super) fn field<V: 'static>(
    placeholder: &'static str,
    initial: &'static str,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Field {
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(t(placeholder))
            .default_value(initial)
    });
    let subscription = cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    });
    (input, subscription)
}

const COLUMNS: [(&str, Col, bool); 4] = [
    ("Port", Col::Flex(12.), false),
    ("Status", Col::Flex(18.), false),
    ("Connect time", Col::Flex(22.), true),
    ("Details", Col::Flex(48.), false),
];

pub(super) struct PortScanPane {
    data: DataDir,
    input: Option<Entity<HostInput>>,
    search: Option<Field>,
    snapshot: Snapshot,
    job: Option<ScanJob<Snapshot>>,
    polling: Option<Task<()>>,
    visible: bool,
    pending_focus: Cell<bool>,
    _quit: Subscription,
    pending_host: Option<String>,
    history_warning: Option<String>,
    error: Option<String>,
}

impl PortScanPane {
    pub(super) fn new(data: DataDir, cx: &mut Context<Self>) -> Self {
        let quit = cx.on_app_quit(|pane, _| {
            let finished = pane.job.as_ref().map(ScanJob::finish);
            async move {
                if let Some(finished) = finished {
                    let _ = finished.recv().await;
                }
            }
        });
        Self {
            data,
            input: None,
            search: None,
            snapshot: Snapshot::default(),
            job: None,
            polling: None,
            visible: false,
            pending_focus: Cell::new(false),
            _quit: quit,
            pending_host: None,
            history_warning: None,
            error: None,
        }
    }

    fn host(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<HostInput> {
        if let Some(host) = &self.input {
            return host.clone();
        }
        let data = self.data.clone();
        let host = cx.new(|cx| HostInput::new(data, window, cx));
        cx.subscribe(&host, |pane, _, _: &Submit, cx| pane.start(cx))
            .detach();
        cx.observe(&host, |_, _, cx| cx.notify()).detach();
        self.input = Some(host.clone());
        host
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(host) = &self.input {
            host.clone().update(cx, |host, cx| host.focus(window, cx));
        } else {
            self.pending_focus.set(true);
        }
    }

    pub(super) fn offer_host(
        &mut self,
        address: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(address) = host_history::validate_host(address) else {
            return;
        };
        let host = self.host(window, cx);
        let current = host.read(cx).value(cx);
        if self.job.is_none()
            && (current.trim().is_empty() || current.eq_ignore_ascii_case(&address))
        {
            host.update(cx, |host, cx| host.set(address, window, cx));
            self.pending_host = None;
        } else {
            self.pending_host = Some(address);
        }
        cx.notify();
    }

    pub(super) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            self.poll(cx);
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        self.polling = None;
        if !self.visible || self.job.is_none() {
            return;
        }
        self.polling = Some(cx.spawn(async move |pane, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if !pane
                    .update(cx, |pane, cx| {
                        let Some(job) = &pane.job else { return false };
                        if let Ok(state) = job.state.try_lock() {
                            pane.snapshot = state.clone();
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        }));
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.job.is_some() {
            return;
        }
        let Some(host) = &self.input else { return };
        let initial = match port_scan::initial(&host.read(cx).value(cx)) {
            Ok(initial) => initial,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        self.error = None;
        self.history_warning = None;
        self.snapshot = initial.clone();
        if self.data.is_writable() {
            let data = self.data.clone();
            let host = self.snapshot.host.clone();
            let save = cx.background_spawn(async move { host_history::remember(&data, &host) });
            cx.spawn(async move |pane, cx| {
                if save.await.is_err() {
                    let _ = pane.update(cx, |pane, cx| {
                        pane.history_warning =
                            Some("Unable to save this host for autocomplete.".into());
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        let (job, finished) = ScanJob::new(initial);
        let data = self.data.clone();
        let host = self.snapshot.host.clone();
        let cancel = job.cancel.clone();
        let state = job.state.clone();
        let done = cx.background_spawn(async move {
            let _finished = finished;
            port_scan::run(&data, &host, &cancel, &state)?;
            state
                .lock()
                .map(|state| state.clone())
                .map_err(|_| "Port scan state lock failed.".to_string())
        });
        self.job = Some(job);
        self.poll(cx);
        cx.spawn(async move |pane, cx| {
            let result = done.await;
            let _ = pane.update(cx, |pane, cx| {
                pane.job = None;
                pane.polling = None;
                match result {
                    Ok(snapshot) => pane.snapshot = snapshot,
                    Err(error) => pane.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for PortScanPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let host = self.host(window, cx);
        if self.pending_focus.replace(false) {
            self.focus(window, cx);
        }
        let (search, _) = self
            .search
            .get_or_insert_with(|| field("Search ports…", "", window, cx));
        let search = search.clone();
        let running = self.job.is_some();
        host.update(cx, |host, _| host.disabled = running);
        let typed = host.read(cx).value(cx);
        let query = search.read(cx).value().trim().to_string();
        let snapshot = &self.snapshot;
        let status = snapshot.status.as_str();
        let idle = matches!(status, "" | "idle");
        let total = snapshot.results.len();
        let mut rows = snapshot
            .results
            .iter()
            .filter(|row| row.port.to_string().contains(&query))
            .cloned()
            .collect::<Vec<_>>();
        rows.sort_unstable_by_key(|row| row.port);
        let count = rows.len();

        let toggle = ui::boxed_button(
            "scan-toggle",
            if running { "debug-stop" } else { "play" },
            t(if running { "Stop scan" } else { "Start scan" }),
            running || !typed.trim().is_empty(),
            theme,
            cx.listener(|pane, _, _, cx| {
                if let Some(job) = &pane.job {
                    job.stop();
                    cx.notify();
                } else {
                    pane.start(cx);
                }
            }),
        );
        let badge = match status {
            "resolving" => Some(("Resolving", Tone::Accent)),
            "running" => Some(("Scanning", Tone::Accent)),
            "completed" => Some(("Completed", Tone::Success)),
            "cancelled" => Some(("Stopped", Tone::Warning)),
            "error" => Some(("Error", Tone::Error)),
            _ => None,
        };
        let clear: Rc<dyn Fn(&mut Window, &mut App)> = {
            let pane = cx.entity().downgrade();
            let search = search.clone();
            Rc::new(move |window, cx| {
                search.update(cx, |search, cx| search.set_value("", window, cx));
                let _ = pane.update(cx, |pane, cx| {
                    pane.snapshot = Snapshot::default();
                    pane.error = None;
                    cx.notify();
                });
            })
        };
        let target = if snapshot.host.is_empty() {
            typed.clone()
        } else {
            snapshot.host.clone()
        };
        let toolbar = ui::toolbar()
            .child(ui::form().child(host.clone()).child(toggle))
            .child(
                ui::actions()
                    .children(badge.map(|(label, tone)| ui::badge(t(label), tone, theme)))
                    .child(ui::host_actions(
                        "scan-tools",
                        target,
                        Some(HostTool::PortScan),
                        Some((!running && !idle, clear)),
                    )),
            );

        let mut summary = ui::summary();
        if !idle {
            let open = if query.is_empty() {
                ui::grouped(total)
            } else {
                format!("{} / {}", ui::grouped(count), ui::grouped(total))
            };
            summary = summary.child(ui::badge(tf("{0} open", &[&open]), Tone::Success, theme));
        }
        if snapshot.total > 0 {
            summary = summary
                .child(ui::badge(
                    tf("{0} closed", &[&ui::grouped(snapshot.closed)]),
                    Tone::Error,
                    theme,
                ))
                .child(ui::badge(
                    tf("{0} timeout", &[&ui::grouped(snapshot.timeouts)]),
                    Tone::Warning,
                    theme,
                ))
                .when(snapshot.errors > 0, |summary| {
                    summary.child(ui::badge(
                        tf("{0} errors", &[&ui::grouped(snapshot.errors)]),
                        Tone::Error,
                        theme,
                    ))
                });
        }
        let results = ui::results_toolbar()
            .child(summary)
            .when(total > 0, |toolbar| {
                toolbar.child(ui::actions().child(ui::search_box(
                    &search,
                    "Search open ports",
                    theme,
                    window,
                    cx,
                )))
            });

        let body = if count > 0 {
            uniform_list("port-scan-results", count, move |range, _, _| {
                range
                    .map(|index| {
                        let row = &rows[index];
                        ui::table_row(("open-port", index), theme)
                            .child(
                                ui::cell(COLUMNS[0].1)
                                    .text_color(rgb(theme.secondary))
                                    .child(row.port.to_string()),
                            )
                            .child(ui::cell(COLUMNS[1].1).child(t("Open")))
                            .child(
                                ui::cell(COLUMNS[2].1)
                                    .flex()
                                    .justify_end()
                                    .text_color(rgb(theme.accent))
                                    .child(ui::milliseconds(row.connect_ms)),
                            )
                            .child(
                                ui::cell(COLUMNS[3].1)
                                    .truncate()
                                    .text_color(rgb(theme.secondary))
                                    .child(translate(&row.message)),
                            )
                    })
                    .collect()
            })
            .flex_1()
            .min_h_0()
            .into_any_element()
        } else {
            let (title, detail) = if !query.is_empty() {
                ("No matching ports", None)
            } else if running {
                ("Looking for open ports…", None)
            } else if status == "completed" {
                (
                    "No open ports detected",
                    Some("Timeouts and errors are not proof that a port is closed."),
                )
            } else {
                (
                    "Find open TCP ports",
                    Some("Enter a host to scan all TCP ports from 1 to 65,535."),
                )
            };
            div()
                .flex_1()
                .min_h_0()
                .child(ui::empty(
                    t(title),
                    detail.map(|text| t(text).into()),
                    theme,
                ))
                .into_any_element()
        };

        let mut measured = snapshot.host.clone();
        if let Some(address) = snapshot.address.filter(|_| !measured.is_empty()) {
            measured = format!("{measured} → {address}");
        }
        if let Some(error) = &snapshot.last_error {
            if !measured.is_empty() {
                measured.push_str(" · ");
            }
            measured.push_str(&format!("{} {}", t("Last error:"), translate(error)));
        }
        let mut messages: Vec<String> = self.error.clone().into_iter().collect();
        if status == "error" {
            messages.push(snapshot.message.clone());
        }
        messages.extend(self.history_warning.clone());

        ui::page(theme)
            .when_some(self.pending_host.clone(), |page, address| {
                let apply = address.clone();
                let input = host.clone();
                page.child(ui::use_host(
                    address,
                    !running,
                    theme,
                    cx.listener(move |pane, _, window, cx| {
                        input.update(cx, |input, cx| input.set(apply.clone(), window, cx));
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
            .when(running, |page| {
                let resolving = status == "resolving";
                page.child(ui::progress(
                    (!resolving && snapshot.total > 0)
                        .then(|| snapshot.tested as f32 / snapshot.total as f32),
                    if resolving {
                        t("Resolving").into()
                    } else {
                        tf("{0} / 65,535 tested", &[&ui::grouped(snapshot.tested)])
                    },
                    theme,
                ))
            })
            .child(results)
            .child(ui::table_head(&COLUMNS, theme))
            .child(body)
            .when(!measured.is_empty(), |page| {
                page.child(ui::note(measured, theme))
            })
            .children(ui::notice(messages, theme))
    }
}
