use super::{
    port_scan::{ScanJob, field},
    ui::{self, Col, Tone},
};
use crate::dropdown::{Dropdown, Picked};
use crate::{
    icons::icon,
    prefs::{Prefs, ui_text},
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState};
use rakit_core::{
    DataDir,
    i18n::{t, tf},
};
use rakit_network::ip_scanner::{self, Snapshot, Subnet};
use std::{cell::Cell, net::Ipv4Addr, rc::Rc, time::Duration};

type Field = (Entity<InputState>, Subscription);

const COLUMNS: [(&str, Col, bool); 6] = [
    ("IP address", Col::Fixed(130.), false),
    ("Device", Col::Flex(25.), false),
    ("Response", Col::Fixed(135.), false),
    ("ICMP latency", Col::Fixed(90.), true),
    ("Open ports", Col::Flex(20.), false),
    ("", Col::Fixed(40.), false),
];

pub(super) struct IpScannerPane {
    toasts: crate::ui::Toasts,
    target: Option<Field>,
    ports: Option<Field>,
    search: Option<Field>,
    snapshot: Snapshot,
    job: Option<ScanJob<Snapshot>>,
    polling: Option<Task<()>>,
    visible: bool,
    enter: Vec<Subscription>,
    pending_focus: Cell<bool>,
    _quit: Subscription,
    responding_only: bool,
    subnets: Vec<Subnet>,
    subnet_picker: Entity<Dropdown>,
    loading_subnets: bool,
    error: Option<String>,
}

impl IpScannerPane {
    pub(super) fn new(_: DataDir, cx: &mut Context<Self>) -> Self {
        let quit = cx.on_app_quit(|pane, _| {
            let finished = pane.job.as_ref().map(ScanJob::finish);
            async move {
                if let Some(finished) = finished {
                    let _ = finished.recv().await;
                }
            }
        });

        let subnet_picker =
            cx.new(|cx| Dropdown::new(Vec::new(), "Local subnet", 140., cx).action());

        Self {
            toasts: Default::default(),
            subnet_picker,
            target: None,
            ports: None,
            search: None,
            snapshot: Snapshot::default(),
            job: None,
            polling: None,
            visible: false,
            enter: Vec::new(),
            pending_focus: Cell::new(false),
            _quit: quit,
            responding_only: true,
            subnets: Vec::new(),
            loading_subnets: false,
            error: None,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some((input, _)) = &self.target {
            input.focus_handle(cx).focus(window, cx);
        } else {
            self.pending_focus.set(true);
        }
    }

    fn load_subnets(&mut self, cx: &mut Context<Self>) {
        if self.loading_subnets {
            return;
        }
        self.loading_subnets = true;
        let task = cx.background_spawn(async { ip_scanner::local_subnets() });
        cx.spawn(async move |pane, cx| {
            let result = task.await;
            let _ = pane.update(cx, |pane, cx| {
                pane.loading_subnets = false;
                match result {
                    Ok(subnets) => pane.subnets = subnets,
                    Err(error) => pane.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible != visible {
            self.visible = visible;
            if visible {
                self.load_subnets(cx);
            }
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
        let (Some((target, _)), Some((ports, _))) = (&self.target, &self.ports) else {
            return;
        };
        let initial = match ip_scanner::initial(
            target.read(cx).value().as_ref(),
            ports.read(cx).value().as_ref(),
        ) {
            Ok(initial) => initial,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return;
            }
        };
        self.error = None;
        self.snapshot = initial.clone();
        let (job, finished) = ScanJob::new(initial);
        let target = self.snapshot.target.clone();
        let ports = self.snapshot.ports.clone();
        let cancel = job.cancel.clone();
        let state = job.state.clone();
        let done = cx.background_spawn(async move {
            let _finished = finished;
            ip_scanner::run(&target, &ports, &cancel, &state)?;
            state
                .lock()
                .map(|state| state.clone())
                .map_err(|_| "IP scan state lock failed.".to_string())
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

impl IpScannerPane {
    fn inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> [Entity<InputState>; 3] {
        let (target, _) = self
            .target
            .get_or_insert_with(|| field("IPv4 subnet or range", "", window, cx));
        let target = target.clone();
        let (ports, _) = self.ports.get_or_insert_with(|| {
            field("22, 80, 443", "22, 80, 443, 445, 3389, 8080", window, cx)
        });
        let ports = ports.clone();
        let (search, _) = self
            .search
            .get_or_insert_with(|| field("Search…", "", window, cx));
        let search = search.clone();
        if self.enter.is_empty() {
            let picker = self.subnet_picker.clone();
            self.enter.push(cx.subscribe_in(
                &picker,
                window,
                |pane, _, picked: &Picked, window, cx| {
                    if let (Some(subnet), Some((target, _))) =
                        (pane.subnets.get(picked.0), &pane.target)
                    {
                        let cidr = subnet.cidr.clone();
                        target.update(cx, |input, cx| input.set_value(cidr, window, cx));
                    }
                },
            ));
            for input in [&target, &ports] {
                self.enter
                    .push(cx.subscribe(input, |pane, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            pane.start(cx);
                        }
                    }));
            }
        }
        [target, ports, search]
    }
}

fn evidence(row: &ip_scanner::Host) -> &'static str {
    if row.latency_ms.is_some() {
        "ICMP reply"
    } else if !row.open_ports.is_empty() {
        "TCP open"
    } else if row.refused > 0 {
        "TCP refused"
    } else if row.status == "error" {
        "Probe error"
    } else {
        "No response"
    }
}

impl Render for IpScannerPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let [target, ports, search] = self.inputs(window, cx);
        if self.pending_focus.replace(false) {
            self.focus(window, cx);
        }
        let running = self.job.is_some();
        let typed = target.read(cx).value().trim().to_string();
        let query = search.read(cx).value().trim().to_lowercase();
        let only = self.responding_only;
        let snapshot = &self.snapshot;
        let mut rows = snapshot
            .results
            .iter()
            .filter(|row| !only || row.status == "responded")
            .filter(|row| {
                query.is_empty()
                    || row.address.contains(&query)
                    || row
                        .hostname
                        .as_ref()
                        .is_some_and(|name| name.to_lowercase().contains(&query))
                    || row
                        .device_model
                        .as_ref()
                        .is_some_and(|model| model.to_lowercase().contains(&query))
                    || row
                        .open_ports
                        .iter()
                        .any(|port| port.to_string().contains(&query))
            })
            .cloned()
            .collect::<Vec<_>>();
        rows.sort_unstable_by_key(|row| row.address.parse::<Ipv4Addr>().ok());
        let count = rows.len();

        let toggle = ui::run_button(
            "ip-toggle",
            running,
            t(if running { "Stop scan" } else { "Start scan" }),
            running || !typed.is_empty(),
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
        let subnets: Vec<SharedString> = self
            .subnets
            .iter()
            .map(|subnet| format!("{} · {}", subnet.interface, subnet.cidr).into())
            .collect();
        self.subnet_picker.update(cx, |picker, _| {
            picker.disabled = running || subnets.is_empty();
            picker.items = subnets;
        });
        // What to scan on one row, how to scan it on the next.
        let toolbar = ui::toolbar(theme)
            .flex_col()
            .items_stretch()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        ui::input_box(&target, "IPv4 subnet or range", running, theme, window, cx)
                            .flex_1(),
                    )
                    .child(self.subnet_picker.clone())
                    .child(toggle),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .child(div().flex_none().child(t("TCP ports")))
                    .child(ui::input_box(&ports, "TCP ports", running, theme, window, cx).flex_1()),
            );

        let status = match snapshot.status {
            "running" if snapshot.total == 0 => Some(("Scanning", Tone::Accent)),
            "completed" => Some(("Completed", Tone::Success)),
            "cancelled" => Some(("Stopped", Tone::Warning)),
            "error" => Some(("Error", Tone::Error)),
            _ => None,
        };
        let has_result = !snapshot.status.is_empty();
        let clear: ui::Clear = {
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
        let counters = has_result.then(|| {
            ui::stats(
                vec![
                    (
                        "Responding",
                        ui::grouped(snapshot.responding),
                        Tone::Success,
                    ),
                    ("Checked", ui::grouped(snapshot.tested), Tone::Accent),
                    ("Addresses", ui::grouped(snapshot.total), Tone::Neutral),
                ],
                theme,
            )
        });
        let heading = ui::summary()
            .child(ui::title(t("Hosts")))
            .children(status.map(|(label, tone)| ui::badge(t(label), tone, theme)));
        let results = ui::results_toolbar().child(heading).child(
            ui::actions()
                .when(!snapshot.results.is_empty(), |actions| {
                    actions.child(ui::search_box(
                        &search,
                        "Search scan results",
                        theme,
                        window,
                        cx,
                    ))
                })
                .child(
                    ui::icon_button(
                        "ip-responding",
                        "filter",
                        t("Responding only"),
                        true,
                        theme,
                        cx.listener(|pane, _, _, cx| {
                            pane.responding_only = !pane.responding_only;
                            cx.notify();
                        }),
                    )
                    .when(only, |button| {
                        button
                            .bg(rgb(theme.accent_soft))
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.))
                                    .bg(rgb(theme.accent_soft))
                                    .child(icon("filter", 15., theme.accent)),
                            )
                            .relative()
                    }),
                )
                .child(ui::host_actions(
                    "ip-clear",
                    String::new(),
                    None,
                    Some((has_result && !running, clear)),
                )),
        );

        let body = if count > 0 {
            uniform_list("ip-scanner-results", count, move |range, _, _| {
                range
                    .map(|index| {
                        let row = &rows[index];
                        let secondary = rgb(theme.secondary);
                        let source = match row.name_source {
                            Some("local") => Some(t("This Mac")),
                            Some("mdns") => Some(t("Bonjour name")),
                            _ => row.hostname.as_ref().map(|_| t("System name")),
                        };
                        let source = source.map(|source| match &row.device_model {
                            Some(model) => format!("{source} · {model}"),
                            None => source.to_owned(),
                        });
                        let name = row.hostname.clone().unwrap_or_else(|| {
                            t(if row.name_source == Some("local") {
                                "This Mac"
                            } else {
                                "Unknown device"
                            })
                            .to_owned()
                        });
                        let detail = |text: String| {
                            div()
                                .truncate()
                                .mt(px(2.))
                                .text_size(ui_text(11.))
                                .text_color(secondary)
                                .child(text)
                        };
                        let ports = if row.open_ports.is_empty() {
                            "—".to_owned()
                        } else {
                            row.open_ports
                                .iter()
                                .map(u16::to_string)
                                .collect::<Vec<_>>()
                                .join(", ")
                        };
                        ui::table_row(("ip-host", index), theme)
                            .child(
                                ui::cell(COLUMNS[0].1)
                                    .text_color(secondary)
                                    .child(row.address.clone()),
                            )
                            .child(
                                ui::cell(COLUMNS[1].1)
                                    .child(div().truncate().child(name))
                                    .children(source.map(detail)),
                            )
                            .child(
                                ui::cell(COLUMNS[2].1).child(t(evidence(row))).children(
                                    row.error
                                        .as_ref()
                                        .map(|_| detail(t("Partial result").into())),
                                ),
                            )
                            .child(
                                ui::cell(COLUMNS[3].1)
                                    .flex()
                                    .justify_end()
                                    .child(ui::milliseconds(row.latency_ms)),
                            )
                            .child(ui::cell(COLUMNS[4].1).truncate().child(ports))
                            .child(ui::cell(COLUMNS[5].1).child(ui::row_actions().child(
                                ui::host_actions(
                                    ("ip-actions", index),
                                    row.address.clone(),
                                    None,
                                    None,
                                ),
                            )))
                    })
                    .collect()
            })
            .flex_1()
            .min_h_0()
            .into_any_element()
        } else {
            let title = if !query.is_empty() {
                "No matching hosts"
            } else if running {
                "Scanning IPv4 addresses…"
            } else if snapshot.total > 0 {
                "No hosts match this filter"
            } else {
                "Enter a subnet or IPv4 address."
            };
            div()
                .flex_1()
                .min_h_0()
                .child(ui::empty("search", t(title), None, theme))
                .into_any_element()
        };
        let messages: Vec<String> = self
            .error
            .clone()
            .or_else(|| snapshot.error.clone())
            .into_iter()
            .collect();

        self.toasts.show(messages, window, cx);
        ui::page(theme)
            .child(toolbar)
            .when(running && snapshot.total > 0, |page| {
                page.child(ui::progress(
                    Some(snapshot.tested as f32 / snapshot.total as f32),
                    tf(
                        "{0} / {1} addresses checked",
                        &[&ui::grouped(snapshot.tested), &ui::grouped(snapshot.total)],
                    ),
                    theme,
                ))
            })
            .children(counters)
            .child(results)
            .child(ui::table(ui::table_head(&COLUMNS, theme), body, theme))
    }
}
