use super::{
    HostTool,
    host_input::{HostInput, Submit},
    ui::{self, Col, Tone},
};
use crate::ui::{Kind, dialog_button};
use crate::{
    icons::icon,
    prefs::{Prefs, ui_text},
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use rakit_core::{
    DataDir,
    i18n::{t, translate},
    theme::Theme,
};
use rakit_network::ping::{Alert, HostSnapshot, Incident, Ping, Snapshot};
use std::{sync::Arc, time::Duration};

pub(super) struct PingPane {
    toasts: crate::ui::Toasts,
    ping: Option<Arc<Ping>>,
    background: BackgroundExecutor,
    rows: Vec<HostSnapshot>,
    data: DataDir,
    host: Option<Entity<HostInput>>,
    alias: Option<Entity<InputState>>,
    offered: Option<String>,
    adding: bool,
    added: bool,
    pending_focus: bool,
    dialog: Option<Dialog>,
    copied: bool,
    /// Width of the detail drawer, as last dragged.
    drawer_width: f32,
    loaded: bool,
    selected: Option<i64>,
    incidents: Vec<Incident>,
    error: Option<String>,
    history_error: Option<String>,
    busy: bool,
    visible: bool,
    poll: Task<()>,
    revision: u64,
    load_error: Option<String>,
    _quit: Subscription,
}

impl PingPane {
    pub(super) fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub(super) fn new(data: DataDir, cx: &mut Context<Self>) -> Self {
        let quit = cx.on_app_quit(|pane, _| {
            let ping = pane.service();
            pane.background.spawn(async move { ping.close() })
        });
        let pane = Self {
            toasts: Default::default(),
            ping: Some(Arc::new(Ping::new(data.clone()))),
            background: cx.background_executor().clone(),
            rows: Vec::new(),
            data: data.clone(),
            host: None,
            alias: None,
            offered: None,
            adding: false,
            added: false,
            pending_focus: false,
            dialog: None,
            copied: false,
            drawer_width: DRAWER.0,
            loaded: false,
            selected: None,
            incidents: Vec::new(),
            error: None,
            history_error: None,
            busy: false,
            visible: false,
            poll: Task::ready(()),
            revision: 0,
            load_error: None,
            _quit: quit,
        };
        let settings = &Prefs::get(cx).settings;
        let resume = settings.ping_resume_on_startup;
        let work = pane.configure(
            settings.ping_interval_seconds,
            settings.ping_notifications,
            settings.ping_notification_misses,
        );
        let ping = pane.service();
        let startup = pane.background.spawn(async move {
            work.await;
            let opted_in = data
                .read_small("settings.json", 1024 * 1024)
                .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                .and_then(|json| {
                    json.pointer("/ping/resumeOnStartup")
                        .and_then(serde_json::Value::as_bool)
                })
                .unwrap_or(false);
            ping.autostart(data.is_writable() && opted_in && resume)
        });
        cx.spawn(async move |this, cx| {
            if let Err(error) = startup.await {
                let _ = this.update(cx, |pane, cx| {
                    pane.error = Some(error);
                    cx.notify();
                });
            }
        })
        .detach();
        pane
    }

    pub(super) fn apply_settings(&self, interval: u64, notify: bool, misses: u64) {
        self.configure(interval, notify, misses).detach();
    }

    fn configure(&self, interval: u64, notify: bool, misses: u64) -> Task<()> {
        let ping = self.service();
        let delivery = Arc::new(deliver_alert);
        self.background.spawn(async move {
            ping.set_interval(interval);
            ping.set_notifications(notify, misses.clamp(1, 300) as u16, delivery);
        })
    }

    pub(super) fn offer_host(
        &mut self,
        address: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self
            .rows
            .iter()
            .find(|row| row.snapshot.host.eq_ignore_ascii_case(&address))
            .map(|row| row.id);
        if let Some(id) = existing {
            self.select(Some(id));
        } else if let Some(host) = &self.host {
            host.update(cx, |host, cx| {
                host.set(address, window, cx);
                host.focus(window, cx);
            });
        } else {
            self.offered = Some(address);
        }
        cx.notify();
    }

    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut App) {
        self.pending_focus = self.host.is_none();
        if let Some(host) = &self.host {
            host.clone().update(cx, |host, cx| host.focus(window, cx));
        }
    }

    pub(super) fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if !visible {
            self.poll = Task::ready(());
            return;
        }
        let executor = self.background.clone();
        self.poll = cx.spawn(async move |this, cx| {
            loop {
                let Ok(request) = this.update(cx, |pane, _| {
                    if pane.busy {
                        None
                    } else {
                        Some((pane.service(), pane.selected, pane.revision))
                    }
                }) else {
                    break;
                };
                if let Some((ping, selected, revision)) = request {
                    let (rows, history) = executor
                        .spawn(
                            async move { (ping.snapshot(), selected.map(|id| ping.history(id))) },
                        )
                        .await;
                    let _ = this.update(cx, |pane, cx| {
                        if pane.revision != revision {
                            return;
                        }
                        pane.apply_rows(rows);
                        if pane.selected == selected {
                            match history {
                                Some(Ok(rows)) => {
                                    pane.incidents = rows;
                                    pane.history_error = None;
                                }
                                Some(Err(error)) => pane.history_error = Some(error),
                                None => {}
                            }
                        }
                        cx.notify();
                    });
                }
                executor.timer(Duration::from_millis(500)).await;
            }
        });
    }

    pub(super) fn service(&self) -> Arc<Ping> {
        self.ping.as_ref().expect("live Ping pane").clone()
    }

    fn apply_rows(&mut self, rows: Result<Vec<HostSnapshot>, String>) {
        match rows {
            Ok(rows) => {
                self.loaded = true;
                self.rows = rows;
                self.load_error = None;
            }
            Err(error) => self.load_error = Some(error),
        }
    }

    fn action(
        &mut self,
        cx: &mut Context<Self>,
        action: impl FnOnce(&Ping) -> Result<(), String> + Send + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.revision += 1;
        self.error = None;
        let ping = self.service();
        let selected = self.selected;
        let work = self.background.spawn(async move {
            let result = action(&ping);
            let history = selected.map(|id| ping.history(id));
            (result, ping.snapshot(), history)
        });
        cx.spawn(async move |this, cx| {
            let (result, rows, history) = work.await;
            let _ = this.update(cx, |pane, cx| {
                pane.busy = false;
                if std::mem::take(&mut pane.adding) {
                    pane.added = result.is_ok();
                }
                pane.error = result.err();
                pane.apply_rows(rows);
                if pane.selected == selected {
                    if !pane.rows.iter().any(|host| Some(host.id) == selected) {
                        pane.select(None);
                    } else if let Some(Ok(rows)) = history {
                        pane.incidents = rows;
                        pane.history_error = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn close_details(&mut self, cx: &mut Context<Self>) {
        self.select(None);
        cx.notify();
    }

    fn select(&mut self, id: Option<i64>) {
        self.selected = id;
        self.revision += 1;
        self.alias = None;
        self.dialog = None;
        self.copied = false;
        self.incidents.clear();
        self.history_error = None;
    }
}

impl Drop for PingPane {
    fn drop(&mut self) {
        if let Some(ping) = self.ping.take() {
            self.background.spawn(async move { ping.close() }).detach();
        }
    }
}

/// The drawer's first and narrowest width, and its widest.
const DRAWER: (f32, f32) = (340., 640.);

/// Dragging the drawer's left edge.
struct DrawerResize;

impl Render for DrawerResize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Dialog {
    Alias(i64),
    Remove(i64),
    ClearHistory(i64),
}

#[derive(Clone)]
struct DragHost {
    id: i64,
    label: SharedString,
    theme: Theme,
}

impl Render for DragHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(self.theme.accent))
            .bg(rgb(self.theme.panel))
            .shadow_lg()
            .text_size(ui_text(12.))
            .text_color(rgb(self.theme.text))
            .child(self.label.clone())
    }
}

const COLUMNS: [(&str, Col, bool); 6] = [
    ("Host", Col::Flex(50.), false),
    ("Latency", Col::Flex(15.), true),
    ("Average", Col::Flex(15.), true),
    ("Loss", Col::Flex(10.), true),
    ("Probes", Col::Flex(10.), true),
    ("", Col::Fixed(64.), false),
];

impl PingPane {
    fn writable(&self) -> bool {
        self.ping.as_ref().is_some_and(|ping| ping.writable())
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.host.clone() else {
            return;
        };
        let value = host.read(cx).value(cx);
        if value.trim().is_empty() || !self.writable() || self.busy || self.rows.len() >= 20 {
            return;
        }
        let _ = window;
        self.adding = true;
        self.action(cx, move |ping| ping.add(&value));
    }

    fn run(&mut self, id: Option<i64>, start: bool, cx: &mut Context<Self>) {
        self.action(cx, move |ping| {
            if start {
                ping.start(id)
            } else {
                ping.stop_requested(id)
            }
        });
    }

    /// Moves `source` to where `target` is.
    fn reorder(&mut self, source: i64, target: i64, cx: &mut Context<Self>) {
        let mut ids: Vec<_> = self.rows.iter().map(|row| row.id).collect();
        let (Some(from), Some(to)) = (
            ids.iter().position(|id| *id == source),
            ids.iter().position(|id| *id == target),
        ) else {
            return;
        };
        if from == to {
            return;
        }
        let id = ids.remove(from);
        ids.insert(to, id);
        self.action(cx, move |ping| ping.reorder(&ids));
    }

    fn ask_alias(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let current = self
            .rows
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.alias.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("Optional alias"))
                .default_value(current)
        });
        cx.subscribe_in(&input, window, move |pane, _, event, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                pane.save_alias(id, cx);
            }
        })
        .detach();
        input.focus_handle(cx).focus(window, cx);
        self.alias = Some(input);
        self.dialog = Some(Dialog::Alias(id));
        cx.notify();
    }

    fn save_alias(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(input) = &self.alias else {
            return;
        };
        let value = input.read(cx).value().to_string();
        self.dialog = None;
        self.action(cx, move |ping| ping.set_alias(id, &value).map(|_| ()));
    }

    fn escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        if self.dialog.take().is_none() {
            if self.selected.is_none() {
                cx.propagate();
                return;
            }
            self.select(None);
        }
        cx.notify();
    }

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

    fn drawer(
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

fn card(theme: Theme) -> Div {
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

fn latency(ms: Option<f64>) -> String {
    ui::milliseconds(ms)
}

fn loss_percent(state: &Snapshot) -> Option<f64> {
    (state.completed > 0 && state.received <= state.completed)
        .then(|| (state.completed - state.received) as f64 / state.completed as f64 * 100.)
}

fn latency_tone(ms: Option<f64>) -> Option<Tone> {
    let ms = ms.filter(|ms| ms.is_finite() && *ms >= 0.)?;
    Some(if ms < 100. {
        Tone::Success
    } else if ms < 500. {
        Tone::Warning
    } else {
        Tone::Error
    })
}

fn loss_text(percent: Option<f64>) -> String {
    match percent {
        None => "—".into(),
        Some(percent) if percent > 0. && percent < 0.1 => "<0.1%".into(),
        Some(percent) => format!(
            "{}%",
            ui::localized(format!("{percent:.1}").trim_end_matches(".0").into())
        ),
    }
}

fn loss_tone(percent: Option<f64>) -> Option<Tone> {
    percent.map(|percent| match percent {
        0. => Tone::Success,
        percent if percent < 5. => Tone::Warning,
        _ => Tone::Error,
    })
}

/// The last 60 probes, placed by time, with gaps and red marks for no reply.
fn chart(state: &Snapshot, theme: Theme) -> Div {
    let card = card(theme);
    let samples: Vec<_> = state
        .samples
        .iter()
        .skip(state.samples.len().saturating_sub(60))
        .map(|sample| (sample.at, sample.latency_ms))
        .collect();
    let (Some(&(first, _)), Some(&(last, _))) = (samples.first(), samples.last()) else {
        return card
            .px(px(12.))
            .py(px(20.))
            .text_center()
            .text_color(rgb(theme.secondary))
            .child(t("No probes yet. Start ping to collect samples."));
    };
    let max = samples
        .iter()
        .filter_map(|(_, latency)| *latency)
        .fold(1.0, f64::max);
    let missed = samples.iter().any(|(_, latency)| latency.is_none());
    let count = samples.len();
    let plot = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            // The legacy chart's 600×240 view box.
            let at = |x: f32, y: f32| {
                point(
                    bounds.origin.x + bounds.size.width * (x / 600.),
                    bounds.origin.y + bounds.size.height * (y / 240.),
                )
            };
            let mut grid = PathBuilder::stroke(px(1.)).dash_array(&[px(3.), px(4.)]);
            for y in [40., 120.] {
                grid.move_to(at(12., y));
                grid.line_to(at(588., y));
            }
            if let Ok(grid) = grid.build() {
                window.paint_path(grid, rgb(theme.raised));
            }
            window.paint_quad(fill(
                Bounds::new(at(12., 200.), size(bounds.size.width * 0.96, px(1.))),
                rgb(theme.control_border),
            ));
            let span = last.saturating_sub(first);
            let points: Vec<_> = samples
                .iter()
                .enumerate()
                .map(|(index, &(time, latency))| {
                    let ratio = if span > 0 {
                        time.saturating_sub(first) as f32 / span as f32
                    } else {
                        index as f32 / (count.max(2) - 1) as f32
                    };
                    let x = 12. + ratio * 576.;
                    (x, latency.map(|ms| 200. - (ms / max * 160.) as f32))
                })
                .collect();
            // A faint area under each unbroken run of replies.
            for run in points.split(|(_, y)| y.is_none()) {
                if run.len() < 2 {
                    continue;
                }
                let mut area = PathBuilder::fill();
                area.move_to(at(run[0].0, 200.));
                for &(x, y) in run {
                    area.line_to(at(x, y.unwrap_or(200.)));
                }
                area.line_to(at(run[run.len() - 1].0, 200.));
                area.close();
                if let Ok(area) = area.build() {
                    window.paint_path(area, ui::alpha(theme.accent, 0x22));
                }
            }
            let mut line = PathBuilder::stroke(px(1.6));
            let mut connected = false;
            let mut drawn = false;
            for &(x, y) in &points {
                match y {
                    Some(y) if connected => {
                        line.line_to(at(x, y));
                        drawn = true;
                    }
                    Some(y) => line.move_to(at(x, y)),
                    None => {}
                }
                connected = y.is_some();
            }
            if drawn && let Ok(line) = line.build() {
                window.paint_path(line, rgb(theme.accent));
            }
            for (index, &(x, y)) in points.iter().enumerate() {
                match y {
                    Some(y) => {
                        let radius = if index + 1 == points.len() { 2.5 } else { 1.6 };
                        let center = at(x, y);
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(center.x - px(radius), center.y - px(radius)),
                                    size(px(radius * 2.), px(radius * 2.)),
                                ),
                                rgb(theme.accent),
                            )
                            .corner_radii(px(radius)),
                        );
                    }
                    None => {
                        let mut cross = PathBuilder::stroke(px(1.4));
                        cross.move_to(at(x - 3., 216.));
                        cross.line_to(at(x + 3., 224.));
                        cross.move_to(at(x - 3., 224.));
                        cross.line_to(at(x + 3., 216.));
                        if let Ok(cross) = cross.build() {
                            window.paint_path(cross, rgb(theme.error));
                        }
                    }
                }
            }
        },
    )
    .flex_1()
    .h(px(140.));
    let scale = div()
        .flex()
        .flex_col()
        .items_end()
        .justify_between()
        .h(px(140.))
        .py(px(10.))
        .whitespace_nowrap()
        .child(latency(Some(max)))
        .child(latency(Some(max / 2.)))
        .child(latency(Some(0.)));
    card.px(px(12.))
        .py(px(10.))
        .text_size(ui_text(10.))
        .text_color(rgb(theme.secondary))
        .child(div().flex().gap(px(5.)).child(scale).child(plot))
        .child(
            div()
                .flex()
                .justify_between()
                .pl(px(44.))
                .child(clock(first))
                .when(first != last, |times| times.child(clock(last))),
        )
        .when(missed, |chart| {
            chart.child(
                div()
                    .pl(px(44.))
                    .mt(px(5.))
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.error))
                    .child(format!("× {}", t("No reply"))),
            )
        })
}

pub(super) fn timestamp(ms: Option<i64>) -> String {
    let Some(ms) = ms else {
        return "—".into();
    };
    let seconds = ms.div_euclid(1000);
    let mut text = [0u8; 32];
    // Both buffers live across the calls and the format is NUL terminated.
    let len = unsafe {
        let mut local = std::mem::zeroed();
        if libc::localtime_r(&seconds, &mut local).is_null() {
            return "—".into();
        }
        libc::strftime(
            text.as_mut_ptr().cast(),
            text.len(),
            c"%Y-%m-%d %H:%M:%S".as_ptr(),
            &local,
        )
    };
    if len == 0 {
        return "—".into();
    }
    String::from_utf8_lossy(&text[..len]).into_owned()
}

/// The time of day of a probe.
fn clock(at: u64) -> String {
    timestamp(i64::try_from(at).ok())
        .rsplit(' ')
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[cfg(target_os = "linux")]
fn deliver_alert(event: Alert, host: &str) -> Result<(), String> {
    let title = match event {
        Alert::NoReply => t("Ping: No reply"),
        Alert::Recovered => t("Ping: Recovered"),
    };
    let mut command = std::process::Command::new("/usr/bin/notify-send");
    command.args(["--", title, host]);
    let output = rakit_core::process_wait::run_prepared(
        command,
        &std::sync::atomic::AtomicBool::new(false),
        Duration::from_secs(3),
    )?;
    if output.success {
        Ok(())
    } else {
        Err("Unable to send notification.".into())
    }
}

#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn deliver_alert(event: Alert, host: &str) -> Result<(), String> {
    use objc2_foundation::{NSBundle, NSString, NSUserNotification, NSUserNotificationCenter};
    objc2::rc::autoreleasepool(|_| {
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return Err(t("Ping notifications require a macOS app bundle.").into());
        }
        let (title, message) = match event {
            Alert::NoReply => (t("Ping: No reply"), t("{0} has stopped replying to Ping.")),
            Alert::Recovered => (t("Ping: Recovered"), t("{0} is replying to Ping again.")),
        };
        let notification = NSUserNotification::new();
        notification.setTitle(Some(&NSString::from_str(title)));
        notification.setInformativeText(Some(&NSString::from_str(&message.replace("{0}", host))));
        NSUserNotificationCenter::defaultUserNotificationCenter()
            .deliverNotification(&notification);
        Ok(())
    })
}
