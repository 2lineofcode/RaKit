use super::*;
use std::cell::Cell;

pub(super) struct Reading {
    pub label: &'static str,
    glyph: &'static str,
    tone: u32,
    value: String,
    unit: &'static str,
    tag: String,
    pub details: Vec<(&'static str, String)>,
    level: Option<f64>,
    bars: Vec<f64>,
}

#[derive(Clone, Copy)]
struct Reorder(Metric);

impl Render for Reorder {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub(super) fn number(value: Option<f64>, precision: usize) -> String {
    let Some(value) = value else {
        return "—".into();
    };
    let formatted = format!("{value:.precision$}");
    let text = if precision > 0 {
        formatted.trim_end_matches('0').trim_end_matches('.')
    } else {
        &formatted
    };
    let (whole, fraction) = text
        .split_once('.')
        .map_or((text, None), |(whole, fraction)| (whole, Some(fraction)));
    let mut localized = whole
        .parse::<usize>()
        .map_or_else(|_| whole.to_string(), crate::network::ui::grouped);
    if let Some(fraction) = fraction {
        let separator = match rakit_core::i18n::language() {
            rakit_core::i18n::Language::English => '.',
            rakit_core::i18n::Language::Indonesian => ',',
        };
        localized.push(separator);
        localized.push_str(fraction);
    }
    localized
}

pub(super) fn gib(value: Option<u64>) -> String {
    value.map_or_else(
        || "—".into(),
        |value| format!("{} GiB", number(Some(value as f64 / 1024_f64.powi(3)), 1)),
    )
}

pub(super) fn memory(value: Option<u64>) -> String {
    match value {
        Some(bytes) if bytes < 1024_u64.pow(3) => {
            format!("{} MiB", number(Some(bytes as f64 / 1024_f64.powi(2)), 1))
        }
        value => gib(value),
    }
}

pub(super) fn uptime(seconds: u64) -> String {
    let (value, singular, plural) = if seconds >= 86400 {
        (seconds / 86400, "day", "days")
    } else if seconds >= 3600 {
        (seconds / 3600, "hour", "hours")
    } else {
        (seconds / 60, "minute", "minutes")
    };
    let unit = match (rakit_core::i18n::language(), singular) {
        (rakit_core::i18n::Language::Indonesian, "day") => "hari",
        (rakit_core::i18n::Language::Indonesian, "hour") => "jam",
        (rakit_core::i18n::Language::Indonesian, _) => "menit",
        (_, _) if value == 1 => singular,
        _ => plural,
    };
    format!("{} {unit}", crate::network::ui::grouped(value as usize))
}

impl Monitor {
    pub(super) fn reading(&self, metric: Metric, theme: Theme) -> Reading {
        let snapshot = self.snapshot.as_ref();
        let system = snapshot.map(|s| &s.system);
        let hardware = snapshot.map(|s| &s.hardware);
        let (label, glyph, tone) = match metric {
            Metric::Health => (
                "System health",
                "pulse",
                if snapshot.is_some_and(|s| s.thermal == Some("Normal")) {
                    theme.success
                } else {
                    theme.warning
                },
            ),
            Metric::Cpu => ("CPU", "circuit-board", theme.accent),
            Metric::Gpu => ("GPU", "chip", theme.accent),
            Metric::Memory => ("Memory", "server", theme.success),
            Metric::Battery => ("Battery", "plug", theme.success),
            Metric::Storage => ("Storage", "database", theme.accent),
            Metric::Network => ("Network", "globe", theme.accent),
            Metric::Fan => ("Fan", "debug-restart", theme.warning),
        };
        let mut reading = Reading {
            label,
            glyph,
            tone,
            value: "—".into(),
            unit: "",
            tag: t("Details").into(),
            details: Vec::new(),
            level: None,
            bars: Vec::new(),
        };
        let ram = system.and_then(|s| s.ram_total);
        let text = |value: Option<&str>| value.unwrap_or("—").to_string();
        match metric {
            Metric::Health => {
                let thermal = snapshot.and_then(|s| s.thermal);
                let chip = system.and_then(|s| s.chip);
                reading.value = thermal.map(t).unwrap_or("—").into();
                if let Some(chip) = chip {
                    reading.tag = chip.trim_start_matches("Apple ").into();
                }
                reading.details = vec![
                    ("Chip", text(chip)),
                    ("Memory", gib(ram)),
                    #[cfg(target_os = "linux")]
                    ("Linux", text(system.and_then(|s| s.kernel))),
                    #[cfg(target_os = "macos")]
                    ("macOS", text(system.and_then(|s| s.macos_version))),
                    (
                        "Uptime",
                        system
                            .and_then(|s| s.uptime_seconds)
                            .map(uptime)
                            .unwrap_or_else(|| "—".into()),
                    ),
                    #[cfg(target_os = "macos")]
                    ("macOS thermal state", reading.value.clone()),
                ];
            }
            Metric::Cpu | Metric::Gpu => {
                let (value, degrees, watts, bars) = if metric == Metric::Cpu {
                    (
                        system.and_then(|s| s.cpu),
                        hardware.and_then(|h| h.cpu_celsius),
                        hardware.and_then(|h| h.cpu_watts),
                        system.map(|s| &s.cpu_history),
                    )
                } else {
                    (
                        hardware.and_then(|h| h.gpu),
                        hardware.and_then(|h| h.gpu_celsius),
                        hardware.and_then(|h| h.gpu_watts),
                        snapshot.map(|s| &s.gpu_history),
                    )
                };
                reading.value = number(value, 1);
                reading.unit = "%";
                reading.tag = format!("{} °C", number(degrees, 1));
                reading.details = vec![
                    ("Temperature", reading.tag.clone()),
                    ("Average power", format!("{} W", number(watts, 3))),
                ];
                reading.bars = bars.cloned().unwrap_or_default();
            }
            Metric::Memory => {
                let used = system.and_then(|s| s.ram_used);
                let pressure = hardware.and_then(|h| h.memory_pressure).map(t);
                reading.value = number(used.map(|v| v as f64 / 1024_f64.powi(3)), 1);
                reading.unit = "GiB";
                reading.level = used.zip(ram).map(|(a, b)| a as f64 * 100. / b as f64);
                if let Some(pressure) = pressure {
                    reading.tag = pressure.into();
                }
                reading.details = vec![
                    ("Capacity", gib(ram)),
                    ("Swap", gib(hardware.and_then(|h| h.swap_used))),
                    ("Memory pressure", text(pressure)),
                ];
            }
            Metric::Battery => {
                let battery = snapshot.and_then(|s| s.battery);
                let source = battery.and_then(|b| {
                    if b.charging == Some(true) {
                        Some(t("Charging"))
                    } else {
                        b.plugged_in
                            .map(|on| t(if on { "On AC power" } else { "On battery" }))
                    }
                });
                reading.level = battery.map(|b| b.percent);
                reading.value = number(reading.level, 1);
                reading.unit = "%";
                if let Some(source) = source {
                    reading.tag = source.into();
                }
                reading.details = vec![
                    ("Power source", text(source)),
                    (
                        "Battery health",
                        format!("{}%", number(battery.and_then(|b| b.health), 1)),
                    ),
                    (
                        "Charge cycles",
                        battery
                            .and_then(|b| b.cycles)
                            .map_or_else(|| "—".into(), |n| n.to_string()),
                    ),
                ];
            }
            Metric::Storage => {
                let disk = snapshot.and_then(|s| s.disk);
                reading.value = number(disk.map(|d| d.available as f64 / 1024_f64.powi(3)), 1);
                reading.unit = "GiB";
                reading.level = disk.map(|d| d.available as f64 * 100. / d.total as f64);
                reading.tag = t("Free space").into();
                reading.details = vec![
                    ("Free space", gib(disk.map(|d| d.available))),
                    ("Capacity", gib(disk.map(|d| d.total))),
                ];
            }
            Metric::Network => {
                let traffic = system.and_then(|s| s.traffic.as_ref());
                reading.value = number(traffic.map(|r| r.download / 1000.), 1);
                reading.unit = "KB/s";
                if let Some(s) = snapshot {
                    let peak = s.download_history.iter().copied().fold(1., f64::max);
                    reading.bars = s.download_history.iter().map(|v| v / peak * 100.).collect();
                }
                reading.details = vec![
                    ("Download", format!("{} KB/s", reading.value)),
                    (
                        "Upload",
                        format!("{} KB/s", number(traffic.map(|r| r.upload / 1000.), 1)),
                    ),
                ];
            }
            Metric::Fan => {
                let fans = snapshot.and_then(|s| s.fans);
                reading.value = number(fans.and_then(|f| f.rpm), 1);
                reading.unit = "RPM";
                if fans.is_some_and(|f| f.count == 0) {
                    reading.tag = t("Fanless").into();
                }
                reading.details = vec![
                    (
                        "Fans",
                        fans.map_or_else(|| "—".into(), |f| f.count.to_string()),
                    ),
                    (
                        "Highest reported fan speed",
                        format!("{} RPM", reading.value),
                    ),
                ];
            }
        }
        reading
    }

    fn reorder(&mut self, metric: Metric, target: usize, cx: &mut Context<Self>) {
        if !self.layout_ready {
            return;
        }
        let Some(from) = self.order.iter().position(|&m| m == metric) else {
            return;
        };
        if from < target {
            self.order[from..=target].rotate_left(1);
        }
        if from > target {
            self.order[target..=from].rotate_right(1);
        }
        self.kpi_detail = None;
        self.kpi_scroll.scroll_to_item(target);
        self.persist(None, cx);
        cx.notify();
    }

    pub(super) fn metrics(&self, width: f32, theme: Theme, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id("system-monitor-metrics")
            .w(px(width))
            .flex_none()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(crate::ui::CARD_RADIUS))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .overflow_y_scroll()
            .track_scroll(&self.kpi_scroll)
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Reorder>, _, cx| {
                let position = event.event.position;
                let bounds = event.bounds;
                if bounds.contains(&position) {
                    let top = position.y - bounds.top();
                    let bottom = bounds.bottom() - position.y;
                    let delta = if top < px(24.) {
                        px(12.)
                    } else if bottom < px(24.) {
                        px(-12.)
                    } else {
                        px(0.)
                    };
                    if delta != px(0.) {
                        let offset = this.kpi_scroll.offset();
                        let y = (offset.y + delta).clamp(-this.kpi_scroll.max_offset().y, px(0.));
                        this.kpi_scroll.set_offset(point(offset.x, y));
                        cx.notify();
                    }
                }
            }))
            .on_scroll(cx.listener(|this, _, _, cx| {
                if this.kpi_detail.take().is_some() {
                    cx.notify();
                }
            }))
            .children(self.order.into_iter().enumerate().map(|(index, metric)| {
                let r = self.reading(metric, theme);
                let value_exists = r.value != "—";
                let metric_index = DEFAULT_ORDER
                    .iter()
                    .position(|&item| item == metric)
                    .unwrap_or(index);
                let focus = self.grip_focus[metric_index].clone();
                let badge_position = Rc::new(Cell::new(Point::default()));
                let layout_position = badge_position.clone();
                div()
                    .id(("metric-card", metric_index))
                    .group("monitor-card")
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(3.))
                    .px(px(10.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .hover(move |el| el.bg(rgba((theme.heading << 8) | 0x08)))
                    .drag_over::<Reorder>({
                        let order = self.order;
                        move |el, drag, _, _| match order.iter().position(|&item| item == drag.0) {
                            Some(from) if from < index => {
                                el.border_b_2().border_color(rgb(theme.accent))
                            }
                            Some(from) if from > index => {
                                el.border_t_2().border_color(rgb(theme.accent))
                            }
                            _ => el,
                        }
                    })
                    .on_drop(cx.listener(move |this, drag: &Reorder, _, cx| {
                        this.reorder(drag.0, index, cx)
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .relative()
                                    .flex_none()
                                    .size(px(22.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(crate::ui::CONTROL_RADIUS))
                                    .bg(rgba((r.tone << 8) | 0x1f))
                                    .child(icon(r.glyph, 13., r.tone))
                                    // The grip takes the icon's place on hover or focus.
                                    .child(
                                        bare_button(
                                            ("metric-grip", metric_index),
                                            "gripper",
                                            theme,
                                        )
                                        .aria_label(rakit_core::i18n::tf(
                                            "Reorder {0}. Drag or use Alt+Arrow Up/Down.",
                                            &[t(r.label)],
                                        ))
                                        .absolute()
                                        .inset_0()
                                        .size_full()
                                        .bg(rgb(theme.raised))
                                        .tooltip(|window, cx| {
                                            crate::ui::tooltip(t("Drag to reorder · Alt+↑/↓"))
                                                .build(window, cx)
                                        })
                                        // Shown while its card is hovered or it has focus.
                                        .invisible()
                                        .group_hover("monitor-card", |el| el.visible())
                                        .focus_visible(|el| el.visible())
                                        .track_focus(&focus)
                                        .focus_visible(move |el| el.bg(rgb(theme.accent_soft)))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, window, cx| {
                                                focus.focus(window, cx);
                                                if this.kpi_detail.take().is_some() {
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                        .on_key_down(cx.listener(
                                            move |this, event: &KeyDownEvent, _, cx| {
                                                let key = event.keystroke.key.as_str();
                                                if !event.is_held
                                                    && event.keystroke.modifiers.alt
                                                    && matches!(key, "up" | "down")
                                                {
                                                    let target = if key == "up" {
                                                        index.saturating_sub(1)
                                                    } else {
                                                        (index + 1).min(7)
                                                    };
                                                    this.reorder(metric, target, cx);
                                                    cx.stop_propagation();
                                                }
                                            },
                                        ))
                                        .when(
                                            self.layout_ready,
                                            |el| {
                                                el.on_drag(Reorder(metric), |drag, _, _, cx| {
                                                    cx.new(|_| *drag)
                                                })
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(ui_text(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme.secondary))
                                    .child(t(r.label)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_baseline()
                                    .gap(px(3.))
                                    .when(metric == Metric::Network && value_exists, |el| {
                                        el.child(icon("arrow-down", 11., r.tone))
                                    })
                                    .child(
                                        div()
                                            .text_size(ui_text(14.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme.heading))
                                            .child(r.value),
                                    )
                                    .when(value_exists, |el| {
                                        el.child(
                                            div()
                                                .text_size(ui_text(10.))
                                                .text_color(rgb(theme.muted))
                                                .child(r.unit),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .justify_between()
                            .gap(px(8.))
                            .pl(px(30.))
                            .child(
                                div().flex().flex_1().min_w_0().child(
                                    div()
                                        .on_children_prepainted(move |children, _, _| {
                                            if let Some(bounds) = children.first() {
                                                layout_position.set(
                                                    bounds.bottom_left() + point(px(-5.), px(2.)),
                                                );
                                            }
                                        })
                                        .id(("metric-details", metric_index))
                                        .tab_index(0)
                                        .role(Role::Button)
                                        .aria_label(format!("{} · {}", t(r.label), r.tag))
                                        .cursor_pointer()
                                        .max_w_full()
                                        .truncate()
                                        .rounded(px(4.))
                                        .text_color(rgb(theme.muted))
                                        .text_size(ui_text(11.))
                                        .hover(move |el| el.text_color(rgb(theme.accent)))
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, window, cx| {
                                                this.close_menu(window, cx);
                                                this.kpi_detail = if this
                                                    .kpi_detail
                                                    .is_some_and(|(m, _)| m == metric)
                                                {
                                                    None
                                                } else {
                                                    Some((metric, badge_position.get()))
                                                };
                                                cx.notify();
                                            },
                                        ))
                                        .child(r.tag),
                                ),
                            )
                            .when(!r.bars.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_none()
                                        .items_end()
                                        .gap(px(1.))
                                        .w(px(56.))
                                        .h(px(14.))
                                        .children(r.bars.iter().enumerate().map(|(i, v)| {
                                            div()
                                                .flex_1()
                                                .h(px(((*v as f32 / 100.) * 14.).clamp(1., 14.)))
                                                .bg(if i + 1 == r.bars.len() {
                                                    rgb(r.tone)
                                                } else {
                                                    rgba((r.tone << 8) | 0x55)
                                                })
                                        })),
                                )
                            }),
                    )
                    .when_some(r.level, |el, level| {
                        el.child(
                            div()
                                .ml(px(30.))
                                .mt(px(2.))
                                .h(px(3.))
                                .rounded_full()
                                .bg(rgb(theme.control))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative((level as f32 / 100.).clamp(0., 1.)))
                                        .rounded_full()
                                        .bg(rgb(r.tone)),
                                ),
                        )
                    })
            }))
    }
}
