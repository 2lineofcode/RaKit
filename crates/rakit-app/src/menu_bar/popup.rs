mod metrics;
mod render;
mod sections;
use super::{decimal, dot, measurement, speed_title};
use crate::{
    icons::icon,
    motion::{Motion, timing},
    prefs::{Prefs, ui_text},
    quake::native_window,
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Sizable,
    button::{Button, ButtonVariants},
    input::Escape,
    popover::Popover,
};
use metrics::*;
use rakit_core::{
    DataDir,
    i18n::{t, tf},
    settings::POPUP_SECTIONS,
    theme::{self, Theme},
};
use rakit_network::{ping::TrayHost, system_monitor::menu_bar};
use rakit_platform::menu_bar::{Dot, Event};

type Rows = Vec<(String, String)>;

/// How long a reading takes to reach its new value.
const SETTLE: u64 = 420;

/// macOS's own meter fill, which RaKit's RAM meter shows in both appearances.
const METER_GREEN: u32 = 0x49d158;

pub struct Popup {
    focus: FocusHandle,
    enabled: [bool; 5],
    pub expanded: [bool; 5],
    pub sample: Option<menu_bar::Popup>,
    pub latency: Option<f64>,
    pub ping: Option<Result<Rows, ()>>,
    rows: [Option<Result<Rows, ()>>; 5],
    requests: [u64; 5],
    data: DataDir,
    sender: async_channel::Sender<Event>,
    gpu_reading: Option<f64>,
    /// CPU, GPU, and used RAM before the newest sample, to move on from.
    previous: [f64; 3],
    /// Counts the samples, so each plays its change once.
    tick: usize,
    details: Option<&'static str>,
    closing: bool,
    _activation: Subscription,
}

impl Popup {
    pub fn new(
        enabled: [bool; 5],
        sender: async_channel::Sender<Event>,
        data: DataDir,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() && !this.closing {
                let _ = this
                    .sender
                    .try_send(Event::Blurred(std::time::Instant::now()));
                this.close(window, cx);
            }
        });
        Self {
            focus,
            enabled,
            expanded: [false; 5],
            sample: None,
            latency: None,
            ping: None,
            rows: std::array::from_fn(|_| None),
            requests: [0; 5],
            data,
            sender,
            previous: [0.; 3],
            tick: 0,
            gpu_reading: None,
            details: None,
            closing: false,
            _activation: activation,
        }
    }

    pub fn update_sample(&mut self, sample: menu_bar::Popup) {
        let system = self.sample.as_ref().map(|sample| &sample.system);
        self.previous = [
            system.and_then(|system| system.cpu),
            self.gpu_reading,
            system
                .and_then(|system| system.ram_used)
                .map(|bytes| bytes as f64),
        ]
        .map(|value| value.unwrap_or_default());
        self.tick += 1;
        self.gpu_reading = sample.hardware.gpu;
        self.sample = Some(sample);
    }

    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        self.expanded[index] = !self.expanded[index];
        self.rows[index] = None;
        self.requests[index] += 1;
        if index >= 2 && self.expanded[index] {
            let request = self.requests[index];
            let data = self.data.clone();
            let work = cx.background_spawn(async move { sections::workspaces(index, &data) });
            cx.spawn(async move |this, cx| {
                let rows = work.await;
                let _ = this.update(cx, |pane, cx| {
                    if pane.requests[index] == request {
                        pane.rows[index] = Some(rows);
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            let _ = self.sender.try_send(Event::Refresh);
        }
        cx.notify();
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.details.take().is_some() {
            cx.notify();
        } else {
            self.close(window, cx);
        }
    }

    /// Play the closing motion, then remove the window.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.closing, true) {
            return;
        }
        let native = native_window(window);
        let still = cx.reduce_motion();
        cx.spawn_in(window, async move |this, cx| {
            // Outside the update, since moving the window calls back into GPUI.
            if let Some(native) = native.filter(|_| !still) {
                let away = super::raised(native.frame(), super::DROP);
                super::animate(&native, away, 0., super::HIDE);
                cx.background_executor().timer(super::HIDE).await;
            }
            let _ = this.update_in(cx, |_, window, _| window.remove_window());
        })
        .detach();
    }
}

pub(super) fn ping_rows(rows: Vec<TrayHost>, id: bool) -> Rows {
    rows.into_iter()
        .map(|row| {
            let detail = row.latency.map_or_else(
                || t(row.status).into(),
                |ms| format!("{} ms", decimal(ms, id)),
            );
            (row.name, detail)
        })
        .collect()
}
