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
            let work = cx.background_spawn(async move { workspaces(index, &data) });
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

    fn detail<const N: usize>(
        &self,
        label: &'static str,
        tag: String,
        badge: Option<(&'static str, u32)>,
        rows: [(&'static str, String); N],
        theme: Theme,
        cx: &Context<Self>,
    ) -> Popover {
        details(label, tag, badge, rows, theme)
            .open(self.details == Some(label))
            .on_open_change(cx.listener(move |this, open: &bool, _, cx| {
                if *open {
                    this.details = Some(label);
                } else if this.details == Some(label) {
                    this.details = None;
                }
                cx.notify();
            }))
    }

    fn section(&self, index: usize, theme: Theme, id: bool, cx: &mut Context<Self>) -> Div {
        let label = t(POPUP_SECTIONS[index].1);
        let expanded = self.expanded[index];
        let glyph = ["list", "pulse", "terminal", "notebook", "database"][index];
        let title = div()
            .id(("toggle-section", index))
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(expanded)
            .tab_stop(true)
            .cursor_pointer()
            .w_full()
            .flex()
            .items_center()
            .gap(px(5.))
            .font_weight(FontWeight::MEDIUM)
            .child(icon(glyph, 13., theme.accent))
            .child(div().flex_1().child(label))
            .child(chevron(expanded, self.requests[index], theme))
            .hover(move |title| title.text_color(rgb(theme.heading)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(index, cx)));
        let section = div().flex().flex_col().px(px(10.)).py(px(8.)).child(title);
        if !expanded {
            return section;
        }
        // Replayed when the rows arrive after the section opens.
        let loaded = match index {
            0 => self.sample.is_some(),
            1 => self.ping.is_some(),
            _ => self.rows[index].is_some(),
        };
        let turn = self.requests[index] * 2 + u64::from(loaded);
        section.child(
            self.section_body(index, theme, id)
                .fade_up(("section-body", turn as usize * 8 + index)),
        )
    }

    fn section_body(&self, index: usize, theme: Theme, id: bool) -> Div {
        let mut section = div().flex().flex_col();
        if index == 0 {
            let rows = self
                .sample
                .as_ref()
                .and_then(|sample| sample.system.processes.as_ref());
            if let Some(rows) = rows.filter(|rows| !rows.is_empty()) {
                let total = self
                    .sample
                    .as_ref()
                    .and_then(|sample| sample.system.ram_total);
                section = section.child(div().h(px(5.))).child(process_row(
                    t("Process").into(),
                    None,
                    "CPU".into(),
                    "RAM".into(),
                    theme,
                ));
                return section.children(rows.iter().map(|process| {
                    process_row(
                        process.name.clone(),
                        Some(process.icon.as_deref()),
                        process.cpu.map_or_else(|| "—".into(), |cpu| fixed(cpu, id)),
                        process.memory_bytes.zip(total).map_or_else(
                            || "—".into(),
                            |(mem, total)| fixed(100. * mem as f64 / total as f64, id),
                        ),
                        theme,
                    )
                }));
            }
            return section.child(placeholder(
                if rows.is_some() {
                    "No readable processes."
                } else {
                    "Collecting process samples…"
                },
                theme,
            ));
        }
        let rows = if index == 1 {
            self.ping.as_ref().map(Result::as_ref)
        } else {
            self.rows[index].as_ref().map(Result::as_ref)
        };
        section = section.child(match rows {
            Some(Ok(rows)) if !rows.is_empty() => div().mt(px(5.)).children(
                rows.iter()
                    .map(|(name, detail)| workspace_row(name, detail, theme)),
            ),
            Some(Ok(_)) => placeholder("No saved workspaces.", theme),
            Some(Err(_)) => placeholder("Unable to load workspaces.", theme),
            None => placeholder("Loading…", theme),
        });
        if index == 4 {
            return section.child(
                div()
                    .py(px(3.))
                    .text_color(rgb(theme.accent))
                    .opacity(0.35)
                    .child(t("Open Database")),
            );
        }
        let sender = self.sender.clone();
        let open = t(["", "Open Ping", "Open SSH", "Open Notes"][index]);
        section.child(
            div()
                .id(("open-workspace", index))
                .role(Role::Button)
                .aria_label(open)
                .tab_stop(true)
                .cursor_pointer()
                .py(px(3.))
                .text_color(rgb(theme.accent))
                .hover(|style| style.underline())
                .child(open)
                .on_click(move |_, _, _| {
                    let _ = sender.try_send(Event::Workspace(index));
                }),
        )
    }
}

impl Render for Popup {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = &Prefs::get(cx).settings;
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let theme = theme::resolve(settings, dark);
        let is_id = settings.language == "id";
        window.set_rem_size(px(16. * settings.ui_font_scale as f32 / 100.));
        let sample = self.sample.as_ref();
        let system = sample.map(|sample| &sample.system);
        let hardware = sample.map(|sample| &sample.hardware);
        let gib = |bytes: u64| decimal(bytes as f64 / 1024_f64.powi(3), is_id);
        let total = system.and_then(|system| system.ram_total);
        let used = system.and_then(|system| system.ram_used);
        let traffic = system.and_then(|system| system.traffic);
        let chips = [
            system
                .and_then(|system| system.chip)
                .map(|chip| chip.trim_start_matches("Apple ").to_owned()),
            total.map(|total| format!("{} GB", gib(total))),
            system
                .and_then(|system| system.macos_version)
                .map(|version| format!("macOS {version}")),
            system
                .and_then(|system| system.uptime_seconds)
                .map(|seconds| uptime(seconds, is_id)),
        ];
        let dot_color = match dot(self.latency).0 {
            Dot::Green => theme.success,
            Dot::Orange => theme.warning,
            Dot::Red => theme.error,
            Dot::Gray => theme.muted,
        };
        let sender = self.sender.clone();
        let close = div()
            .id("close-popup")
            .role(Role::Button)
            .aria_label(t("Close"))
            .tab_stop(true)
            .cursor_pointer()
            .size(px(23.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .hover(move |style| style.bg(rgb(theme.raised)))
            .child(icon("x", 13., theme.secondary))
            .tooltip(|window, cx| crate::ui::tooltip(t("Close")).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)));
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .mb(px(8.))
            .child(img("app-icon.png").size(px(28.)).rounded(px(8.)))
            .child(
                div()
                    .flex_1()
                    .text_size(ui_text(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.heading))
                    .child(t("System Monitor")),
            )
            .child(close);
        let info = div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .mb(px(10.))
            .font_weight(FontWeight::MEDIUM)
            .children(chips.into_iter().flatten().map(|label| {
                div()
                    .px(px(7.))
                    .py(px(2.))
                    .max_w_full()
                    .truncate()
                    .text_size(ui_text(10.))
                    .rounded_full()
                    .bg(rgb(theme.control))
                    .child(label)
            }));
        let kpi_header = |label: &'static str, glyph: &'static str, badge: Popover| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(2.))
                .child(metric_label(label, glyph, 13., theme.accent).gap(px(3.)))
                .child(badge)
        };
        let cpus = [
            (
                "CPU",
                "circuit-board",
                system.and_then(|system| system.cpu),
                system.map_or(&[][..], |system| &system.cpu_history),
                hardware.and_then(|h| h.cpu_celsius),
                hardware.and_then(|h| h.cpu_watts),
            ),
            (
                "GPU",
                "chip",
                self.gpu_reading,
                sample.map_or(&[][..], |sample| &sample.gpu_history),
                hardware.and_then(|h| h.gpu_celsius),
                hardware.and_then(|h| h.gpu_watts),
            ),
        ];
        let memory = |bytes: Option<u64>| {
            bytes.map_or_else(|| "—".into(), |bytes| format!("{} GiB", gib(bytes)))
        };
        let pressure = hardware.and_then(|h| h.memory_pressure);
        let badge = match pressure {
            Some("Warning") => ("warning", theme.warning),
            Some("Critical") => ("error", theme.error),
            Some("Normal") => ("check", theme.success),
            _ => ("info", theme.muted),
        };
        let pressure_name: String = pressure.map_or_else(|| "—".into(), |name| t(name).into());
        let (previous, tick) = (self.previous, self.tick);
        let top = div()
            .flex()
            .gap(px(6.))
            .children(
                cpus.into_iter()
                    .map(|(label, glyph, usage, history, celsius, watts)| {
                        let temperature = |number: Option<String>| {
                            format!("{} °C", number.as_deref().unwrap_or("—"))
                        };
                        let power = watts.map_or_else(
                            || "— W".into(),
                            |value| {
                                let watts = format!("{value:.3}");
                                format!(
                                    "{} W",
                                    watts
                                        .trim_end_matches('0')
                                        .trim_end_matches('.')
                                        .replace('.', if is_id { "," } else { "." })
                                )
                            },
                        );
                        let detail = self.detail(
                            label,
                            temperature(celsius.map(|value| format!("{}", value.round()))),
                            None,
                            [
                                (
                                    "Temperature",
                                    temperature(celsius.map(|value| decimal(value, is_id))),
                                ),
                                ("Average power", power),
                            ],
                            theme,
                            cx,
                        );
                        // Eight fixed slots, so a few samples still read as a chart.
                        let empty = 8_usize.saturating_sub(history.len());
                        let bars = std::iter::repeat_n(None, empty)
                            .chain(history.iter().rev().take(8).rev().map(|v| Some(*v)));
                        let slot = usize::from(label == "GPU");
                        let from = previous[slot];
                        let reading = match usage {
                            Some(usage) => {
                                tween(("usage", tick * 2 + slot), from, usage, move |shown| {
                                    value(fixed(shown, is_id), Some("%".into()), 1., 20., theme)
                                })
                            }
                            None => value("—".into(), None, 1., 20., theme).into_any_element(),
                        };
                        let bars: Vec<Option<f64>> = bars.collect();
                        let tall = |usage: Option<f64>| {
                            usage.map_or(2., |v| (v.clamp(0., 100.) * 0.16).max(2.) as f32)
                        };
                        card(theme)
                            .flex_1()
                            .child(kpi_header(label, glyph, detail))
                            .child(reading)
                            .child(div().flex().items_end().gap(px(2.)).h(px(16.)).children(
                                bars.iter().enumerate().map(|(at, &usage)| {
                                    // The chart moves left, so each slot starts
                                    // at the height of the one before it.
                                    let from = tall(at.checked_sub(1).and_then(|at| bars[at]));
                                    let height = tall(usage);
                                    div()
                                        .flex_1()
                                        .rounded(px(1.5))
                                        .bg(rgba(
                                            (theme.accent << 8)
                                                | if usage.is_some() { 0xcc } else { 0x26 },
                                        ))
                                        .with_animation(
                                            ("bar", tick * 16 + slot * 8 + at),
                                            timing(SETTLE),
                                            move |bar, delta| {
                                                bar.h(px(from + (height - from) * delta))
                                            },
                                        )
                                }),
                            ))
                    }),
            )
            .child(
                card(theme)
                    .flex_1()
                    .child(kpi_header(
                        "RAM",
                        "server",
                        self.detail(
                            "RAM",
                            String::new(),
                            Some(badge),
                            [
                                ("Capacity", memory(total)),
                                ("Swap", memory(hardware.and_then(|h| h.swap_used))),
                                ("Memory pressure", pressure_name),
                            ],
                            theme,
                            cx,
                        ),
                    ))
                    .child(match used {
                        Some(used) => {
                            let of = total.map(|total| format!(" / {} GB", gib(total)));
                            tween(("ram", tick), previous[2], used as f64, move |shown| {
                                let shown = decimal(shown / 1024_f64.powi(3), is_id);
                                value(shown, of.clone(), 1., 20., theme)
                            })
                        }
                        None => value("—".into(), None, 1., 20., theme).into_any_element(),
                    })
                    // WebKit draws RaKit's <meter> itself, so it keeps the system green.
                    .when_some(used.zip(total), |card, (used, total)| {
                        let full = total.max(1) as f32;
                        let from = (previous[2] as f32 / full).min(1.);
                        let to = (used as f32 / full).min(1.);
                        card.child(
                            div()
                                .mt_auto()
                                .mb(px(5.))
                                .h(px(5.))
                                .rounded_full()
                                .bg(rgb(theme.control))
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .bg(rgb(METER_GREEN))
                                        .with_animation(
                                            ("meter", tick),
                                            timing(SETTLE),
                                            move |fill, delta| {
                                                fill.w(relative(from + (to - from) * delta))
                                            },
                                        ),
                                ),
                        )
                    }),
            );
        let rate = |bytes: Option<f64>| split_unit(speed_title(bytes, is_id));
        let network = card(theme)
            .gap(px(8.))
            .child(metric_label("Network", "radio-tower", 13., theme.accent))
            .child(
                div().flex().gap(px(6.)).children(
                    [
                        (
                            "Download",
                            "arrow-down",
                            rate(traffic.map(|rate| rate.download)),
                        ),
                        ("Upload", "arrow-up", rate(traffic.map(|rate| rate.upload))),
                        (
                            "Latency",
                            "",
                            split_unit(measurement(self.latency, "ms", is_id)),
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (label, glyph, (number, unit)))| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .when(index > 0, |row| {
                                row.border_l_1().border_color(rgb(theme.line)).pl(px(7.))
                            })
                            .child(if index == 2 {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(div().size(px(6.)).rounded_full().bg(rgb(dot_color)))
                                    .child(t(label))
                            } else {
                                metric_label(label, glyph, 11., theme.secondary)
                            })
                            .child(value(number, unit, 4., 16., theme).mt(px(2.)))
                    }),
                ),
            );
        let open = div()
            .id("open-rakit")
            .role(Role::Button)
            .aria_label(t("Open RaKit"))
            .tab_stop(true)
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .py(px(6.))
            .rounded(px(crate::ui::CONTROL_RADIUS))
            .font_weight(FontWeight::MEDIUM)
            .hover(move |style| style.bg(rgb(theme.raised)).text_color(rgb(theme.heading)))
            .child(icon("link-external", 13., theme.secondary))
            .child(t("Open RaKit"))
            .on_click(move |_, _, _| {
                let _ = sender.try_send(Event::Open);
            });
        // The sections read as one list in a single card.
        let sections = (0..5)
            .filter(|index| self.enabled[*index])
            .enumerate()
            .map(|(position, index)| {
                self.section(index, theme, is_id, cx)
                    .when(position > 0, |section| {
                        section.border_t_1().border_color(rgb(theme.line))
                    })
            })
            .collect::<Vec<_>>();
        let sections = (!sections.is_empty()).then(|| {
            card(theme)
                .p_0()
                .gap_0()
                .overflow_hidden()
                .children(sections)
        });
        div()
            .on_children_prepainted(|bounds, window, _| {
                if let Some(bounds) = bounds.first() {
                    let height = bounds.size.height.ceil().clamp(px(140.), px(520.));
                    if (window.viewport_size().height - height).abs() >= px(1.) {
                        window.resize(size(px(super::WIDTH as f32), height));
                    }
                }
            })
            .id("menu-bar-popup")
            .size_full()
            .overflow_y_scroll()
            .track_focus(&self.focus)
            .key_context("MenuBarPopup")
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.dismiss(window, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.dismiss(window, cx);
                    cx.stop_propagation();
                }
            }))
            .font_family(".SystemUIFont")
            .line_height(relative(1.18))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.secondary))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .p(px(12.))
                    .rounded(px(14.))
                    .bg(rgb(theme.panel))
                    .child(header)
                    .child(info)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(top)
                            .child(network)
                            .children(sections)
                            .child(open),
                    ),
            )
    }
}

fn details<const N: usize>(
    label: &'static str,
    tag: String,
    badge: Option<(&'static str, u32)>,
    rows: [(&'static str, String); N],
    theme: Theme,
) -> Popover {
    let button = Button::new("details-trigger")
        .ghost()
        .xsmall()
        .h(px(18.))
        .min_w_0()
        .px(px(3.))
        .rounded_full()
        .bg(rgb(theme.control))
        .child(match badge {
            Some((glyph, color)) => icon(glyph, 10., color).into_any_element(),
            None => div()
                .text_size(ui_text(10.))
                .text_color(rgb(theme.muted))
                .child(tag)
                .into_any_element(),
        });
    Popover::new(label)
        .trigger(button)
        .appearance(false)
        .anchor(if label == "RAM" {
            Anchor::TopRight
        } else {
            Anchor::TopLeft
        })
        .offset(px(4.))
        .content(move |_, _, _| {
            div()
                .min_w(px(180.))
                .max_w(px(320.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(theme.control_border))
                .bg(rgb(theme.panel))
                .shadow_lg()
                .font_family(".SystemUIFont")
                .line_height(relative(1.18))
                .text_size(ui_text(12.))
                .text_color(rgb(theme.text))
                .children(rows.iter().map(|(label, value)| {
                    div()
                        .flex()
                        .justify_between()
                        .items_baseline()
                        .gap(px(12.))
                        .py(px(4.))
                        .child(div().text_color(rgb(theme.muted)).child(t(label)))
                        .child(value.clone())
                }))
        })
}

fn card(theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .min_w_0()
        .px(px(9.))
        .py(px(8.))
        .rounded(px(crate::ui::CARD_RADIUS))
        .bg(rgb(theme.card))
        .border_1()
        .border_color(rgb(theme.line))
        .hover(move |card| card.border_color(rgba((theme.accent << 8) | 0x66)))
}

/// Turns a quarter as its section opens or closes.
fn chevron(open: bool, turn: u64, theme: Theme) -> AnyElement {
    let (glyph, from) = if open {
        ("chevron-down", -std::f32::consts::FRAC_PI_2)
    } else {
        ("chevron-right", std::f32::consts::FRAC_PI_2)
    };
    let icon = icon(glyph, 13., theme.secondary);
    if turn == 0 {
        return icon.into_any_element();
    }
    icon.with_animation(
        ("chevron", turn as usize),
        timing(180),
        move |icon, delta| {
            icon.with_transformation(Transformation::rotate(radians(from * (1. - delta))))
        },
    )
    .into_any_element()
}

/// Counts from the last reading to the new one; `id` changes with each sample.
fn tween(
    id: (&'static str, usize),
    from: f64,
    to: f64,
    draw: impl Fn(f64) -> Div + 'static,
) -> AnyElement {
    div()
        .with_animation(id, timing(SETTLE), move |slot, delta| {
            slot.child(draw(from + (to - from) * f64::from(delta)))
        })
        .into_any_element()
}

fn fixed(value: f64, id: bool) -> String {
    format!("{value:.1}").replace('.', if id { "," } else { "." })
}

fn metric_label(label: &'static str, glyph: &'static str, size: f32, color: u32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .font_weight(FontWeight::MEDIUM)
        .child(icon(glyph, size, color))
        .child(t(label))
}

/// A heading number with its smaller unit, `gap` apart.
fn value(number: String, unit: Option<String>, gap: f32, points: f32, theme: Theme) -> Div {
    div()
        .flex()
        .items_baseline()
        .whitespace_nowrap()
        .overflow_hidden()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.heading))
        .text_size(ui_text(points))
        .line_height(relative(1.14))
        .child(number)
        .when_some(unit, |row, unit| {
            row.child(
                div()
                    .ml(px(gap))
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.secondary))
                    .child(unit),
            )
        })
}

fn split_unit(text: String) -> (String, Option<String>) {
    match text.split_once('\u{2009}') {
        Some((number, unit)) => (number.to_owned(), Some(unit.to_owned())),
        None => (text, None),
    }
}

fn placeholder(label: &'static str, theme: Theme) -> Div {
    div()
        .pt(px(8.))
        .pb(px(4.))
        .text_color(rgb(theme.secondary))
        .child(t(label))
}

fn process_row(
    name: String,
    image: Option<Option<&str>>,
    cpu: String,
    ram: String,
    theme: Theme,
) -> Div {
    let header = image.is_none();
    let thumbnail = image.map(|image| {
        image
            .and_then(rakit_network::system_monitor::icon_bytes)
            .map_or_else(
                || icon("window", 14., theme.secondary).into_any_element(),
                |bytes| {
                    img(std::sync::Arc::new(Image::from_bytes(
                        ImageFormat::Png,
                        bytes,
                    )))
                    .size(px(14.))
                    .flex_none()
                    .into_any_element()
                },
            )
    });
    let column = || {
        div()
            .flex_1()
            .text_right()
            .whitespace_nowrap()
            .text_color(rgb(theme.secondary))
    };
    div()
        .flex()
        .items_center()
        .py(px(4.))
        .font_weight(if header {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .when(!header, |row| {
            row.border_t_1().border_color(rgb(theme.line))
        })
        .child(
            div()
                .w(relative(0.52))
                .pr(px(8.))
                .flex()
                .items_center()
                .gap(px(5.))
                .children(thumbnail)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(if header { theme.secondary } else { theme.text }))
                        .child(name),
                ),
        )
        .child(column().child(cpu))
        .child(column().child(ram))
}

fn workspace_row(name: &str, detail: &str, theme: Theme) -> Div {
    div()
        .flex()
        .justify_between()
        .gap(px(8.))
        .py(px(4.))
        .border_t_1()
        .border_color(rgb(theme.line))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(rgb(theme.text))
                .child(name.to_owned()),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(rgb(theme.secondary))
                .child(detail.to_owned()),
        )
}

fn uptime(seconds: u64, id: bool) -> String {
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    let unit = |value: u64, english: &str, indonesian: &str| {
        if id {
            format!("{value} {indonesian}")
        } else if english == "day" && value != 1 {
            format!("{value} days")
        } else {
            format!("{value} {english}")
        }
    };
    let join = |large: String, rest: u64, small: String| {
        if rest == 0 {
            large
        } else {
            format!("{large}, {small}")
        }
    };
    let value = if days > 0 {
        join(
            unit(days, "day", "hr"),
            hours % 24,
            unit(hours % 24, "hr", "j"),
        )
    } else if hours > 0 {
        join(
            unit(hours, "hr", "j"),
            minutes % 60,
            unit(minutes % 60, "min", "mnt"),
        )
    } else {
        unit(minutes, "min", "mnt")
    };
    tf("Up {0}", &[&value])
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

fn workspaces(index: usize, data: &DataDir) -> Result<Rows, ()> {
    match index {
        2 => Ok(rakit_core::ssh::hosts(data)
            .map_err(|_| ())?
            .into_iter()
            .take(20)
            .map(|host| (host.label, host.address))
            .collect()),
        3 => {
            let path = data.root().join("notes");
            if !path.exists() {
                return Ok(Vec::new());
            }
            Ok(rakit_core::notes::Vault::new(path)
                .tray_folders()
                .map_err(|_| ())?
                .into_iter()
                .take(20)
                .map(|(folder, count)| {
                    (
                        folder.unwrap_or_else(|| t("Notes").into()),
                        tf(
                            if count == 1 { "{0} note" } else { "{0} notes" },
                            &[&count.to_string()],
                        ),
                    )
                })
                .collect())
        }
        4 => {
            let Some(db) = rakit_core::layout::open_read(data).map_err(|_| ())? else {
                return Ok(Vec::new());
            };
            let mut statement = db.prepare("SELECT label, json_extract(target, '$.kind') FROM database_profiles ORDER BY id LIMIT 20").map_err(|_| ())?;
            statement
                .query_map([], |row| {
                    let kind: Option<String> = row.get(1)?;
                    let detail = match kind.as_deref() {
                        Some("sqlite") => "SQLite",
                        Some("postgres") => "PostgreSQL",
                        Some("mysql") => "MySQL",
                        Some("mongodb") => "MongoDB",
                        Some(other) => other,
                        None => "",
                    };
                    Ok((row.get(0)?, detail.to_owned()))
                })
                .map_err(|_| ())?
                .collect::<Result<_, _>>()
                .map_err(|_| ())
        }
        _ => Ok(Vec::new()),
    }
}
