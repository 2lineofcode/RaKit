use super::*;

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
        let close = crate::ui::icon_button("close-popup", "x", t("Close"), theme)
            .tab_stop(true)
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
        let open = crate::ui::action_button(
            "open-rakit",
            "link-external",
            t("Open RaKit"),
            theme.secondary,
            theme,
        )
        .justify_center()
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
                        window.resize(size(px(super::super::WIDTH as f32), height));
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
