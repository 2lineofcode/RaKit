mod chart;
mod drawer;
mod notifications;
mod render;

use super::formatting::timestamp;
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
use chart::chart;
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use notifications::deliver_alert;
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
