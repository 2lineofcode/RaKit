//! Connect the AppKit status item to the existing Ping service and the GPUI popup.
mod popup;

use crate::{prefs::Prefs, quake::native_window, workspace::Workspace};
use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Global, WeakEntity, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, point, px,
    size,
};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAnimatablePropertyContainer, NSAnimationContext, NSWindow};
use objc2_foundation::{NSPoint, NSRect};
use popup::Popup;
use rakit_core::{DataDir, i18n::t, settings::MenuBar};
use rakit_network::{
    ping::{HostSnapshot, Ping},
    system_monitor::menu_bar::{Popup as Sample, Rate, Sampler},
};
use rakit_platform::menu_bar::{Anchor, Dot, Event, Metric, Status};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const WIDTH: f64 = 360.;
/// The popup fades in while it drops out of the menu bar, and leaves faster.
const SHOW: Duration = Duration::from_millis(220);
const HIDE: Duration = Duration::from_millis(160);
/// Points it travels on the way in and out.
const DROP: f64 = 10.;
/// Time for the first frame to size the window before it shows.
const SETTLE: Duration = Duration::from_millis(48);
const UNITS: &[&str] = &["KB/s", "MB/s", "GB/s", "TB/s"];
const REFRESH: Duration = Duration::from_millis(500);
/// With the popup closed only the title changes, once per probe.
const TITLE_REFRESH: Duration = Duration::from_secs(1);

pub struct MenuBarState {
    main: AnyWindowHandle,
    sender: async_channel::Sender<Event>,
    pub ping: Arc<Ping>,
    pub hosts: Vec<(i64, String)>,
    pub failed: bool,
    available: bool,
}

impl Global for MenuBarState {}

pub fn refresh(cx: &App) {
    if cx.has_global::<MenuBarState>() {
        let _ = cx.global::<MenuBarState>().sender.try_send(Event::Refresh);
    }
}

pub fn refresh_hosts(cx: &mut gpui::Context<crate::settings::SettingsPanel>) {
    if !cx.has_global::<MenuBarState>() {
        return;
    }
    let ping = cx.global::<MenuBarState>().ping.clone();
    let work = cx.background_spawn(async move {
        ping.snapshot().map(|rows| {
            rows.into_iter()
                .map(|row| (row.id, name(&row).to_owned()))
                .collect()
        })
    });
    cx.spawn(async move |this, cx| {
        if let Ok(hosts) = work.await {
            let _ = this.update(cx, |_, cx| {
                cx.global_mut::<MenuBarState>().hosts = hosts;
                cx.notify();
            });
        }
    })
    .detach();
}

pub fn can_hide(cx: &App) -> bool {
    let menu = Prefs::get(cx).settings.menu_bar;
    menu.close_to_tray
        && enabled(menu)
        && cx.has_global::<MenuBarState>()
        && cx.global::<MenuBarState>().available
}

fn enabled(menu: MenuBar) -> bool {
    menu.show_icon || menu.latency_host.is_some() || menu.network_speed
}

pub fn hide_main(window: &Window, cx: &mut App) {
    if let Some(native) = native_window(window) {
        cx.spawn(async move |_| native.orderOut(None)).detach();
    }
}

pub fn reopen(cx: &mut App) {
    if cx.has_global::<MenuBarState>() {
        show_main(cx.global::<MenuBarState>().main, cx);
    }
}

fn show_main(main: AnyWindowHandle, cx: &mut App) {
    let native = main
        .update(cx, |_, window, _| native_window(window))
        .ok()
        .flatten();
    if let Some(native) = native {
        cx.spawn(async move |cx| {
            if let Some(mtm) = MainThreadMarker::new() {
                objc2_app_kit::NSApplication::sharedApplication(mtm).unhide(None);
            }
            native.deminiaturize(None);
            native.makeKeyAndOrderFront(None);
            cx.update(|cx| cx.activate(true));
        })
        .detach();
    }
}

pub fn start(
    main: AnyWindowHandle,
    workspace: WeakEntity<Workspace>,
    ping: Arc<Ping>,
    data: DataDir,
    cx: &mut App,
) {
    let (sender, events) = async_channel::bounded(16);
    cx.set_global(MenuBarState {
        main,
        sender: sender.clone(),
        ping: ping.clone(),
        hosts: Vec::new(),
        failed: false,
        available: false,
    });
    cx.on_app_quit({
        let sender = sender.clone();
        move |_| {
            sender.close();
            gpui::Task::ready(())
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let dev = data.is_isolated();
        let mut status = None;
        let mut dock = None;
        let mut pane: Option<WindowHandle<Popup>> = None;
        let mut sampler = Sampler::default();
        let mut latency = Latency::default();
        // What the popup showed last, so it opens full instead of filling in.
        let mut last_sample: Option<(Sample, Option<f64>)> = None;
        let mut previous: Option<MenuBar> = None;
        let mut scope = [false; 5];
        let mut last_title = None;
        let mut dismissed: Option<Instant> = None;
        let mut event = Some(Event::Refresh);

        while !events.is_closed() {
            let (menu, id) = cx.update(|cx| {
                let prefs = &Prefs::get(cx).settings;
                (prefs.menu_bar, prefs.language == "id")
            });
            if previous.is_some_and(|old| {
                old.latency_host != menu.latency_host || old.latency_dot != menu.latency_dot
            }) {
                latency = Latency::default();
            }
            if previous.is_some_and(|old| {
                old.network_speed != menu.network_speed || old.speed_seconds != menu.speed_seconds
            }) {
                sampler.reset_speed();
            }
            let retry = matches!(event, Some(Event::Refresh));
            // Hiding both the Dock icon and every menu bar item would strand the app.
            let hide = menu.hide_from_dock && enabled(menu);
            if (retry || previous.is_none()) && dock != Some(hide) {
                let success = rakit_platform::menu_bar::dock_visible(!hide, mtm);
                dock = success.then_some(hide);
            }
            if enabled(menu) {
                if status.is_none() && retry {
                    status = Status::new(sender.clone(), mtm);
                    last_title = None;
                }
            } else {
                status = None;
                close_popup(&mut pane, cx);
            }
            let available = status.is_some();
            let failed = dock.is_none() || (enabled(menu) && !available);
            cx.update(|cx| {
                let state = cx.global::<MenuBarState>();
                if state.failed != failed || state.available != available {
                    let state = cx.global_mut::<MenuBarState>();
                    state.failed = failed;
                    state.available = available;
                    cx.refresh_windows();
                }
            });
            previous = Some(menu);

            match event {
                Some(Event::Toggle(anchor)) if status.is_some() => {
                    if !close_popup(&mut pane, cx)
                        && dismissed.is_none_or(|at| at.elapsed() >= Duration::from_millis(200))
                    {
                        pane = open_popup(
                            anchor,
                            menu.sections,
                            sender.clone(),
                            data.clone(),
                            last_sample.clone(),
                            cx,
                        )
                        .await;
                    }
                }
                Some(Event::Blurred(at)) => dismissed = Some(at),
                Some(Event::Context) => {
                    close_popup(&mut pane, cx);
                    if let Some(status) = &status {
                        status.context_menu(t("Open RaKit"), t("Exit"));
                    }
                }
                Some(Event::Open | Event::Quit | Event::Workspace(_)) => {
                    close_popup(&mut pane, cx);
                    cx.update(|cx| show_main(main, cx));
                    cx.update(|cx| {
                        let _ = main.update(cx, |_, window, cx| {
                            let _ = workspace.update(cx, |workspace, cx| {
                                if matches!(event, Some(Event::Quit)) {
                                    workspace.request_quit(window, cx);
                                } else {
                                    workspace.open_menu_bar_workspace(
                                        event.and_then(|event| match event {
                                            Event::Workspace(index) => Some(index),
                                            _ => None,
                                        }),
                                        window,
                                        cx,
                                    );
                                }
                            });
                        });
                    });
                }
                _ => {}
            }
            let active = pane.as_ref().and_then(|handle| {
                cx.update(|cx| handle.update(cx, |popup, _, _| popup.expanded))
                    .ok()
            });
            if active.is_none() {
                pane = None;
            }
            let expanded = active.unwrap_or_default();
            let changed = scope != expanded;
            let force = changed || matches!(event, Some(Event::Toggle(_)));
            let visible = active.is_some();
            let selected = menu.latency_host;
            let speed = (status.is_some() && menu.network_speed)
                .then(|| Duration::from_secs(menu.speed_seconds));
            if status.is_some() && (selected.is_some() || visible || speed.is_some()) {
                let ping = ping.clone();
                let read = cx.update(|cx| {
                    cx.background_spawn(async move {
                        let ping = if selected.is_some() || visible {
                            ping.tray_status(selected, expanded[1]).ok()
                        } else {
                            None
                        };
                        let (rate, popup) = sampler.sample(speed, visible, expanded[0], force);
                        (sampler, ping, rate, popup)
                    })
                });
                let (next_sampler, ping, rate, sample) = read.await;
                sampler = next_sampler;
                if selected.is_some() {
                    latency.record(
                        ping.as_ref().and_then(|(latency, _)| *latency),
                        menu.latency_dot,
                        Instant::now(),
                    );
                }
                if let Some(status) = &status {
                    set_title(status, menu, dev, id, latency.value, rate, &mut last_title);
                }
                if let Some(sample) = &sample {
                    let reply = ping.as_ref().and_then(|(latency, _)| *latency);
                    last_sample = Some((sample.clone(), reply));
                }
                if let Some(handle) = pane
                    && (sample.is_some() || changed)
                {
                    let _ = cx.update(|cx| {
                        handle.update(cx, |pane, _, cx| {
                            if let Some(sample) = sample {
                                pane.update_sample(sample);
                                pane.latency = ping.as_ref().and_then(|(latency, _)| *latency);
                            }
                            if expanded[1] {
                                pane.ping = Some(
                                    ping.map(|(_, hosts)| popup::ping_rows(hosts, id)).ok_or(()),
                                );
                            }
                            cx.notify();
                        })
                    });
                }
            } else {
                sampler = std::mem::take(&mut sampler).idle();
                if let Some(status) = &status {
                    set_title(status, menu, dev, id, None, None, &mut last_title);
                }
            }
            scope = expanded;
            let delay = if pane.is_some() {
                Some(REFRESH)
            } else if status.is_some() && selected.is_some() {
                Some(TITLE_REFRESH)
            } else {
                speed
            };
            let next = if let Some(delay) = delay {
                futures_lite::future::race(async { Some(events.recv().await) }, async {
                    cx.background_executor().timer(delay).await;
                    None
                })
                .await
            } else {
                Some(events.recv().await)
            };
            event = match next {
                Some(Ok(event)) => Some(event),
                Some(Err(_)) => break,
                None => None,
            };
        }
    })
    .detach();
}

fn close_popup(pane: &mut Option<WindowHandle<Popup>>, cx: &gpui::AsyncApp) -> bool {
    pane.take().is_some_and(|pane| {
        cx.update(|cx| pane.update(cx, |popup, window, cx| popup.close(window, cx)))
            .is_ok()
    })
}

async fn open_popup(
    anchor: Anchor,
    sections: [bool; 5],
    sender: async_channel::Sender<Event>,
    data: DataDir,
    last: Option<(Sample, Option<f64>)>,
    cx: &gpui::AsyncApp,
) -> Option<WindowHandle<Popup>> {
    let x = (anchor.center - WIDTH / 2.)
        .clamp(anchor.left, (anchor.right - WIDTH).max(anchor.left))
        .round();
    let handle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                    point(px(0.), px(0.)),
                    size(px(WIDTH as f32), px(260.)),
                ))),
                titlebar: None,
                focus: false,
                show: false,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_minimizable: false,
                is_resizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    let mut popup = Popup::new(sections, sender, data, window, cx);
                    if let Some((sample, latency)) = last {
                        popup.update_sample(sample);
                        popup.latency = latency;
                    }
                    popup
                })
            },
        )
        .await
        .ok()?;
    let native = cx
        .update(|cx| handle.update(cx, |_, window, _| native_window(window)))
        .ok()
        .flatten()?;
    native.setAnimationBehavior(objc2_app_kit::NSWindowAnimationBehavior::None);
    native.setAlphaValue(0.);
    native.setFrameTopLeftPoint(NSPoint::new(x, (anchor.bottom - 8.).round()));
    native.makeKeyAndOrderFront(None);
    cx.background_executor().timer(SETTLE).await;
    let rest = native.frame();
    let still = cx.update(|cx| cx.reduce_motion());
    if !still {
        native.setFrame_display(raised(rest, DROP), false);
    }
    animate(&native, rest, 1., if still { Duration::ZERO } else { SHOW });
    Some(handle)
}

fn raised(mut frame: NSRect, by: f64) -> NSRect {
    frame.origin.y += by;
    frame
}

/// Core Animation moves the whole window, shadow and all, off the main thread.
fn animate(window: &NSWindow, frame: NSRect, alpha: f64, duration: Duration) {
    NSAnimationContext::beginGrouping();
    NSAnimationContext::currentContext().setDuration(duration.as_secs_f64());
    let animator = window.animator();
    animator.setAlphaValue(alpha);
    animator.setFrame_display(frame, true);
    NSAnimationContext::endGrouping();
}

fn name(row: &HostSnapshot) -> &str {
    if row.alias.is_empty() {
        &row.snapshot.host
    } else {
        &row.alias
    }
}

#[derive(Default)]
struct Latency {
    value: Option<f64>,
    changed: Option<Instant>,
}

impl Latency {
    fn record(&mut self, value: Option<f64>, dot: bool, now: Instant) {
        let new_status = self.value.is_some() != value.is_some();
        let interval_elapsed = self
            .changed
            .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(5));
        if self.value != value && (dot || new_status || interval_elapsed) {
            self.value = value;
            self.changed = Some(now);
        }
    }
}

fn dot(ms: Option<f64>) -> (Dot, &'static str) {
    match ms {
        Some(ms) if ms >= 1000. => (Dot::Red, "Ping at least 1000 ms"),
        Some(ms) if ms >= 100. => (Dot::Orange, "Ping at least 100 ms and below 1000 ms"),
        Some(_) => (Dot::Green, "Ping below 100 ms"),
        None => (Dot::Gray, "Ping reply unavailable"),
    }
}

fn decimal(value: f64, id: bool) -> String {
    let formatted = format!("{value:.1}");
    let trimmed = formatted.strip_suffix(".0").unwrap_or(&formatted);
    if id {
        trimmed.replace('.', ",")
    } else {
        trimmed.to_owned()
    }
}

fn measurement(value: Option<f64>, unit: &str, id: bool) -> String {
    value.map_or_else(
        || "—".into(),
        |value| format!("{}\u{2009}{unit}", decimal(value, id)),
    )
}

fn speed_title(rate: Option<f64>, id: bool) -> String {
    let Some(rate) = rate else {
        return "—".into();
    };
    let mut scaled = rate / 1000.;
    let mut unit = 0;
    while scaled >= 999.95 && unit < UNITS.len() - 1 {
        scaled /= 1000.;
        unit += 1;
    }
    measurement(Some(scaled), UNITS[unit], id)
}

#[derive(PartialEq, Eq)]
struct Title {
    menu: MenuBar,
    latency: String,
    speed: String,
    description: &'static str,
}

fn set_title(
    status: &Status,
    menu: MenuBar,
    dev: bool,
    id: bool,
    latency: Option<f64>,
    speed: Option<Rate>,
    last: &mut Option<Title>,
) {
    let latency_text = if menu.latency_host.is_none() {
        String::new()
    } else if menu.latency_dot {
        "●".into()
    } else {
        measurement(latency, "ms", id)
    };
    let speed_text = if menu.network_speed {
        speed_title(speed.map(|speed| speed.download + speed.upload), id)
    } else {
        String::new()
    };
    let (color, dot_description) = dot(latency);
    let dot = (!latency_text.is_empty() && menu.latency_dot).then_some(color);
    let description = if dot.is_some() {
        t(dot_description)
    } else {
        ""
    };
    let next = Title {
        menu,
        latency: latency_text,
        speed: speed_text,
        description,
    };
    if last.as_ref() == Some(&next) {
        return;
    }
    let Title {
        latency,
        speed,
        description,
        ..
    } = &next;
    let base = if dev { "RaKit (Dev)" } else { "RaKit" };
    let spoken = [
        base,
        if dot.is_some() { description } else { latency },
        speed,
    ]
    .into_iter()
    .filter(|piece| !piece.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    let metrics = [
        Metric {
            text: latency,
            dot,
            width: "8888",
            units: &["ms"],
        },
        Metric {
            text: speed,
            dot: None,
            width: "888",
            units: UNITS,
        },
    ];
    let metrics = metrics
        .into_iter()
        .filter(|metric| !metric.text.is_empty())
        .collect::<Vec<_>>();
    status.update(menu.show_icon, dev, menu.font_size, &metrics, &spoken);
    *last = Some(next);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_rounds_units_and_latency_recovers_without_waiting() {
        assert_eq!(speed_title(Some(0.), false), "0\u{2009}KB/s");
        assert_eq!(speed_title(Some(999_960.), false), "1\u{2009}MB/s");
        assert_eq!(speed_title(Some(1_500.), true), "1,5\u{2009}KB/s");
        assert!(matches!(dot(Some(100.)).0, Dot::Orange));
        assert!(matches!(dot(Some(1000.)).0, Dot::Red));
        let start = Instant::now();
        let mut latency = Latency::default();
        latency.record(Some(5.), false, start);
        latency.record(Some(6.), false, start + Duration::from_secs(1));
        assert_eq!(latency.value, Some(5.));
        latency.record(None, false, start + Duration::from_secs(2));
        assert_eq!(latency.value, None);
        latency.record(Some(7.), false, start + Duration::from_secs(3));
        assert_eq!(latency.value, Some(7.));
    }
}
