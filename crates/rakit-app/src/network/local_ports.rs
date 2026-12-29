use super::{
    port_scan::{ScanJob, field},
    ui::{self, Col, Tone},
};
use crate::dropdown::{Dropdown, Picked};
use crate::prefs::{Prefs, ui_text};
use gpui::{prelude::*, *};
use gpui_kit::component::input::InputState;
use rakit_core::{
    DataDir,
    i18n::{t, tf},
};
use rakit_network::local_ports::{self, Entry, Snapshot};
use std::{cell::Cell, net::IpAddr, sync::atomic::Ordering, time::Duration};

const COLUMNS: [(&str, Col, bool); 5] = [
    ("Port", Col::Flex(13.), false),
    ("Process", Col::Flex(31.), false),
    ("Protocol", Col::Flex(16.), false),
    ("Local address", Col::Flex(33.), false),
    ("", Col::Fixed(76.), false),
];

pub(super) struct LocalPortsPane {
    toasts: crate::ui::Toasts,
    search: Option<(Entity<InputState>, Subscription)>,
    protocol: &'static str,
    protocols: Entity<Dropdown>,
    _protocols: Subscription,
    active: bool,
    timer: Option<Task<()>>,
    job: Option<ScanJob<()>>,
    _quit: Subscription,
    snapshot: Option<Snapshot>,
    error: Option<String>,
    stop_notice: Option<String>,
    copied: Option<String>,
    pending_focus: Cell<bool>,
}

impl LocalPortsPane {
    pub(super) fn new(_: DataDir, cx: &mut Context<Self>) -> Self {
        let quit = cx.on_app_quit(|pane, _| {
            pane.active = false;
            pane.timer = None;
            let finished = pane.job.as_ref().map(ScanJob::finish);
            async move {
                if let Some(finished) = finished {
                    let _ = finished.recv().await;
                }
            }
        });

        const PROTOCOLS: [&str; 3] = ["TCP", "UDP", "All protocols"];
        let protocols = cx.new(|cx| Dropdown::new(PROTOCOLS.to_vec(), "Protocol", 130., cx));
        let picked = cx.subscribe(&protocols, |pane, _, picked: &Picked, cx| {
            pane.protocol = PROTOCOLS[picked.0];
            cx.notify();
        });

        Self {
            toasts: Default::default(),
            search: None,
            protocol: "TCP",
            protocols,
            _protocols: picked,
            active: false,
            timer: None,
            job: None,
            _quit: quit,
            snapshot: None,
            error: None,
            stop_notice: None,
            copied: None,
            pending_focus: Cell::new(false),
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some((search, _)) = &self.search {
            search.focus_handle(cx).focus(window, cx);
        } else {
            self.pending_focus.set(true);
        }
    }

    pub(super) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        if active {
            self.refresh(cx);
        } else {
            self.timer = None;
            if let Some(job) = &self.job {
                job.stop();
            }
        }
    }

    fn terminate(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(token) = entry.signal_identity.clone() else {
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &format!(
                "{} {} (PID {}) · {}",
                t("Terminate"),
                entry.process,
                entry.pid,
                endpoint(entry)
            ),
            Some(t(
                "This asks the process to exit. Unsaved work may be lost.",
            )),
            &[t("Cancel"), t("Terminate")],
            cx,
        );
        let name = entry.process.clone();
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let Ok(task) = this.update(cx, |pane, cx| {
                pane.active.then(|| {
                    cx.background_spawn(async move {
                        use rakit_network::system_monitor::{self, Action};
                        system_monitor::stop_process(&token, Action::Terminate)
                    })
                })
            }) else {
                return;
            };
            let Some(task) = task else { return };
            let result = task.await;
            let _ = this.update(cx, |pane, cx| {
                pane.stop_notice = Some(match result {
                    Ok(()) => tf("Signal sent to {0}.", &[&name]),
                    Err(error) => error,
                });
                pane.refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.active || self.job.is_some() {
            return;
        }
        self.timer = None;
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.job = Some(job);
        let task = {
            let cancel = cancel.clone();
            cx.background_spawn(async move {
                let _finished = finished;
                local_ports::inspect(&cancel)
            })
        };
        cx.spawn(async move |pane, cx| {
            let result = task.await;
            let _ = pane.update(cx, |pane, cx| {
                let cancelled = cancel.load(Ordering::Acquire);
                pane.job = None;
                if !pane.active {
                    return;
                }
                if cancelled {
                    pane.refresh(cx);
                    return;
                }
                match result {
                    Ok(snapshot) => {
                        pane.snapshot = Some(snapshot);
                        pane.error = None;
                    }
                    Err(error) => pane.error = Some(error),
                }
                pane.timer = Some(cx.spawn(async move |pane, cx| {
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                    let _ = pane.update(cx, |pane, cx| pane.refresh(cx));
                }));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn endpoint(entry: &Entry) -> String {
    if entry.address.contains(':') {
        format!("[{}]:{}", entry.address, entry.port)
    } else {
        format!("{}:{}", entry.address, entry.port)
    }
}

fn scope(entry: &Entry) -> String {
    let ip = entry
        .address
        .split('%')
        .next()
        .and_then(|value| value.parse::<IpAddr>().ok());
    if entry.address == "*" || ip.is_some_and(|ip| ip.is_unspecified()) {
        t("All interfaces").into()
    } else if ip.is_some_and(|ip| ip.is_loopback()) {
        t(if cfg!(target_os = "linux") {
            "This computer"
        } else {
            "This Mac"
        })
        .into()
    } else {
        entry.family.clone()
    }
}

fn report(entry: &Entry) -> String {
    let mut report = format!(
        "{} {} ({})\n{} · PID {}",
        entry.protocol,
        endpoint(entry),
        entry.family,
        entry.process,
        entry.pid
    );
    if let Some(path) = &entry.executable {
        report.push('\n');
        report.push_str(path);
    }
    report
}

impl Render for LocalPortsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let (search, _) = self
            .search
            .get_or_insert_with(|| field("Port or process…", "", window, cx));
        let search = search.clone();
        if self.pending_focus.replace(false) {
            self.focus(window, cx);
        }
        let query = search.read(cx).value().trim().to_lowercase();
        let number = (!query.is_empty() && query.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| query.parse::<u16>().ok());
        let protocol = self.protocol;
        let mut rows = self
            .snapshot
            .iter()
            .flat_map(|snapshot| &snapshot.entries)
            .filter(|entry| protocol == "All protocols" || entry.protocol == protocol)
            .filter(|entry| match number {
                Some(port) => port == Some(entry.port),
                None => {
                    entry.process.to_lowercase().contains(&query)
                        || entry
                            .executable
                            .as_ref()
                            .is_some_and(|path| path.to_lowercase().contains(&query))
                }
            })
            .cloned()
            .collect::<Vec<_>>();
        rows.sort_by(|a, b| {
            (
                a.port,
                &a.process,
                a.pid,
                &a.protocol,
                &a.family,
                &a.address,
            )
                .cmp(&(
                    b.port,
                    &b.process,
                    b.pid,
                    &b.protocol,
                    &b.family,
                    &b.address,
                ))
        });
        let count = rows.len();
        let stale = self.error.is_some();
        let loading = self.job.is_some();

        let select = self.protocols.clone();
        let badge = if stale {
            Some(ui::badge(t("Data unavailable"), Tone::Error, theme))
        } else {
            self.snapshot.as_ref().map(|_| {
                ui::badge(
                    tf("{0} bindings", &[&ui::grouped(count)]),
                    Tone::Accent,
                    theme,
                )
            })
        };
        let toolbar = ui::toolbar(theme)
            .child(
                ui::search_box(&search, "Search local ports", theme, window, cx)
                    .w_auto()
                    .flex_1()
                    .min_w(px(180.)),
            )
            .child(select)
            .child(
                ui::actions()
                    .child(ui::filled_button(
                        "port-refresh",
                        "refresh",
                        t("Refresh"),
                        !loading,
                        theme,
                        cx.listener(|pane, _, _, cx| pane.refresh(cx)),
                    ))
                    .children(badge),
            );

        let body = if count > 0 {
            let copied = self.copied.clone();
            let weak = cx.entity().downgrade();
            uniform_list("local-port-results", count, move |range, _, _| {
                range
                    .map(|index| {
                        let entry = &rows[index];
                        let secondary = rgb(theme.secondary);
                        let detail = |text: String| {
                            div()
                                .truncate()
                                .mt(px(2.))
                                .text_size(ui_text(11.))
                                .text_color(secondary)
                                .child(text)
                        };
                        let report = report(entry);
                        let done = copied.as_ref() == Some(&report);
                        let stop = weak.clone();
                        let target = entry.clone();
                        let weak = weak.clone();
                        ui::table_row(("binding", index), theme)
                            .child(
                                ui::cell(COLUMNS[0].1)
                                    .text_color(rgb(theme.heading))
                                    .child(entry.port.to_string()),
                            )
                            .child(
                                ui::cell(COLUMNS[1].1)
                                    .child(
                                        div()
                                            .id(("binding-process", index))
                                            .truncate()
                                            .when_some(entry.executable.clone(), |name, path| {
                                                name.tooltip(move |window, cx| {
                                                    crate::ui::tooltip(path.clone())
                                                        .build(window, cx)
                                                })
                                            })
                                            .child(entry.process.clone()),
                                    )
                                    .child(detail(format!("PID {}", entry.pid))),
                            )
                            .child(
                                ui::cell(COLUMNS[2].1)
                                    .child(
                                        div().flex().child(
                                            div()
                                                .px(px(5.))
                                                .rounded(px(3.))
                                                .bg(rgb(theme.panel))
                                                .text_size(ui_text(10.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(secondary)
                                                .child(entry.protocol.clone()),
                                        ),
                                    )
                                    .child(detail(
                                        t(if entry.protocol == "TCP" {
                                            "Listening"
                                        } else {
                                            "Bound"
                                        })
                                        .into(),
                                    )),
                            )
                            .child(
                                ui::cell(COLUMNS[3].1)
                                    .child({
                                        let full =
                                            format!("{} · {}", entry.family, endpoint(entry));
                                        div()
                                            .id(("binding-address", index))
                                            .truncate()
                                            .tooltip(move |window, cx| {
                                                crate::ui::tooltip(full.clone()).build(window, cx)
                                            })
                                            .child(entry.address.clone())
                                    })
                                    .child(detail(scope(entry))),
                            )
                            .child(
                                ui::cell(COLUMNS[4].1).child(
                                    ui::row_actions()
                                        .child(ui::icon_button(
                                            ("stop-binding", index),
                                            "debug-stop",
                                            t("Terminate"),
                                            !stale && target.signal_identity.is_some(),
                                            theme,
                                            move |_, window, cx| {
                                                let _ = stop.update(cx, |pane, cx| {
                                                    pane.terminate(&target, window, cx)
                                                });
                                            },
                                        ))
                                        .child(ui::icon_button(
                                            ("copy-binding", index),
                                            if done { "check" } else { "copy" },
                                            t(if done {
                                                "Binding copied"
                                            } else {
                                                "Copy binding"
                                            }),
                                            !stale,
                                            theme,
                                            move |_, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    report.clone(),
                                                ));
                                                let _ = weak.update(cx, |pane, cx| {
                                                    pane.copied = Some(report.clone());
                                                    cx.notify();
                                                });
                                            },
                                        )),
                                ),
                            )
                    })
                    .collect()
            })
            .flex_1()
            .min_h_0()
            .into_any_element()
        } else {
            let content = if self.snapshot.is_none() && !stale {
                ui::loading(t("Loading…"), theme)
            } else if stale {
                ui::empty("warning", t("Port data unavailable"), None, theme)
            } else if !query.is_empty() {
                ui::empty("search", t("No matching ports"), None, theme)
            } else {
                ui::empty(
                    "plug",
                    t("No visible bindings"),
                    Some(
                        t(if cfg!(target_os = "linux") {
                            "Only sockets visible to this Linux account are shown."
                        } else {
                            "Only sockets visible to this macOS account are shown."
                        })
                        .into(),
                    ),
                    theme,
                )
            };
            div().flex_1().min_h_0().child(content).into_any_element()
        };

        let mut messages: Vec<String> = self.error.clone().into_iter().collect();
        messages.extend(self.stop_notice.clone());
        if !stale
            && self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.restricted)
        {
            messages
                .push("Some processes could not be inspected. Showing available bindings.".into());
        }
        let truncated = self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.truncated);

        self.toasts.show(messages, window, cx);
        ui::page(theme)
            .child(toolbar)
            .child(
                ui::table(ui::table_head(&COLUMNS, theme), body, theme)
                    .when(stale, |table| table.opacity(0.55)),
            )
            .when(truncated, |page| {
                page.child(ui::note(
                    t("Port results were limited. Some bindings are not shown.").into(),
                    theme,
                ))
            })
    }
}
