//! Containers: the Dashboard, the list grouped by Compose project, and one container.

use super::{render::*, *};
use crate::{
    network::ui::{self, Tone},
    prefs::ui_text,
    ui as controls,
};
use rakit_core::theme::Theme;

pub(super) fn state_label(container: &Container, theme: Theme) -> (&'static str, Tone, u32) {
    let (label, tone) = match container.state {
        State::Running if container.health == "unhealthy" => ("Unhealthy", Tone::Error),
        State::Running => ("Running", Tone::Success),
        State::Paused => ("Paused", Tone::Warning),
        State::Restarting => ("Restarting", Tone::Warning),
        State::Stopped if container.status == "created" => ("Created", Tone::Neutral),
        State::Stopped if container.exit_code != 0 => ("Exited", Tone::Error),
        State::Stopped => ("Stopped", Tone::Neutral),
    };
    let color = match tone {
        Tone::Success => theme.success,
        Tone::Warning => theme.warning,
        Tone::Error => theme.error,
        _ => theme.muted,
    };
    (label, tone, color)
}

pub(super) fn dot(color: u32) -> Div {
    div().size(px(7.)).flex_none().rounded_full().bg(rgb(color))
}

/// Published ports once each: the daemon lists IPv4 and IPv6 separately.
pub(super) fn published(container: &Container) -> Vec<&Port> {
    let mut seen = HashSet::new();
    container
        .ports
        .iter()
        .filter(|port| {
            port.host.as_ref().is_some_and(|(_, host)| {
                seen.insert((*host, port.container, port.protocol.as_str()))
            })
        })
        .collect()
}

/// `8080→80`, as a link when a browser here can open it.
pub(super) fn port_chip(
    id: impl Into<ElementId>,
    port: &Port,
    remote: bool,
    theme: Theme,
) -> AnyElement {
    let host = port.host.as_ref().map_or(0, |(_, host)| *host);
    let text = format!("{host}→{}", port.container);
    match port.url().filter(|_| !remote) {
        Some(url) => div()
            .id(id)
            .flex_none()
            .cursor_pointer()
            .text_color(rgb(theme.accent))
            .hover(|link| link.underline())
            .tooltip({
                let hint = url.clone();
                move |window, cx| controls::tooltip(hint.clone()).build(window, cx)
            })
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                cx.open_url(&url);
            })
            .child(text)
            .into_any_element(),
        None => div().flex_none().child(text).into_any_element(),
    }
}

fn surface_card(theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .p(px(14.))
        .gap(px(8.))
        .rounded(px(controls::CARD_RADIUS))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.panel))
}

fn meter(
    label: &'static str,
    value: String,
    capacity: String,
    ratio: Option<f64>,
    color: u32,
    theme: Theme,
) -> Div {
    surface_card(theme)
        .flex_1()
        .child(div().text_color(rgb(theme.secondary)).child(t(label)))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(ui_text(20.))
                        .line_height(ui_text(26.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.heading))
                        .child(value),
                )
                .child(detail(capacity, theme)),
        )
        .children(ratio.map(|ratio| {
            div()
                .w_full()
                .h(px(5.))
                .rounded_full()
                .bg(rgb(theme.line))
                .overflow_hidden()
                .when(ratio.is_finite(), |track| {
                    track.child(
                        div()
                            .h_full()
                            .rounded_full()
                            .bg(rgb(color))
                            .w(relative(ratio.clamp(0., 1.) as f32)),
                    )
                })
        }))
}

impl DockerView {
    /// Start, stop or resume, whichever the state calls for.
    pub(super) fn power(state: State) -> (Verb, &'static str, &'static str) {
        match state {
            State::Stopped => (Verb::Start, "Start", "docker-start"),
            State::Paused => (Verb::Unpause, "Resume", "docker-start"),
            _ => (Verb::Stop, "Stop", "docker-stop"),
        }
    }

    pub(super) fn change(
        &mut self,
        verb: Verb,
        label: &'static str,
        id: &str,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.request(
            Action::Container(verb, id.to_owned()),
            tf("{0} {1}?", &[t(label), name]),
            label,
            window,
            cx,
        );
    }

    pub(super) fn dashboard(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let Some(data) = &self.data else {
            return ui::page(theme);
        };
        let Some((cpus, total)) = data.host else {
            return ui::page(theme).child(ui::loading(t("Loading…"), theme));
        };
        let cpu = self.stats.values().map(|s| s.cpu).sum::<f64>() / f64::from(cpus.max(1));
        let used = self.stats.values().map(|s| s.memory).sum::<u64>();
        let shown = |value: String| {
            if self.stats.is_empty() {
                "—".to_owned()
            } else {
                value
            }
        };
        let count = |state| data.containers.iter().filter(|c| c.state == state).count();
        let (paused, stopped) = (count(State::Paused), count(State::Stopped));
        let all = data.containers.len();
        let mut filters = ui::results_toolbar().gap_x(px(6.));
        for (index, (count, color)) in [
            (all, theme.accent),
            (all - paused - stopped, theme.success),
            (paused, theme.warning),
            (stopped, theme.muted),
        ]
        .into_iter()
        .enumerate()
        {
            let label = if index == 0 { "All" } else { FILTERS[index] };
            filters = filters.child(
                controls::chip(
                    ("docker-state", index),
                    format!("{}  {count}", t(label)),
                    self.dashboard_filter == index,
                    true,
                    theme,
                )
                .flex_row_reverse()
                .gap(px(6.))
                .child(dot(color))
                .debug_selector(move || format!("docker-filter-{index}"))
                .tab_index(0)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.dashboard_filter = index;
                    cx.notify();
                })),
            );
        }
        let mut rows: Vec<_> = data
            .containers
            .iter()
            .filter(|c| state_matches(self.dashboard_filter, c.state))
            .collect();
        rows.sort_by_key(|c| std::cmp::Reverse(self.stats.get(&c.id).map(|s| s.memory)));
        ui::page(theme)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(12.))
                    .mx(px(ui::PAGE))
                    .child(meter(
                        "Container CPU",
                        shown(percent(cpu)),
                        format!("{} · {cpus}", t("Host CPUs")),
                        Some(if self.stats.is_empty() {
                            0.
                        } else {
                            cpu / 100.
                        }),
                        theme.accent,
                        theme,
                    ))
                    .child(meter(
                        "Container memory",
                        shown(memory(used)),
                        format!("/ {}", memory(total)),
                        Some(used as f64 / total as f64),
                        theme.success,
                        theme,
                    )),
            )
            .child(filters)
            .child(self.tree_table(rows, theme, cx))
            .children(self.row_menu(theme, cx))
    }

    pub(super) fn containers(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        // Compose projects have their own page; this one lists what is outside them.
        let in_projects = self
            .data
            .as_ref()
            .map_or(0, |data| data.containers.len())
            .saturating_sub(self.standalone());
        if in_projects > 0 && self.standalone() == 0 {
            return ui::page(theme).child(all_in_compose(in_projects, theme, cx));
        }
        let toolbar = self
            .search_toolbar("Search containers", theme, window, cx)
            .child(self.filter.clone())
            .child(self.sort.clone());
        let mut rows = self.visible_containers(cx);
        rows.retain(|c| c.project.is_none());
        ui::page(theme)
            .child(toolbar)
            .child(self.tree_table(rows, theme, cx))
            .children(self.row_menu(theme, cx))
    }

    /// Containers outside any Compose project.
    pub(super) fn standalone(&self) -> usize {
        self.data.as_ref().map_or(0, |data| {
            data.containers
                .iter()
                .filter(|c| c.project.is_none())
                .count()
        })
    }

    pub(super) fn container_page(
        &self,
        c: &Container,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let (id, name) = (c.id.clone(), c.name.clone());
        let idle = !self.busy();
        let remote = self.remote();
        let (label, tone, _) = state_label(c, theme);
        let age = c.age(docker::now()).map_or_else(|| "—".into(), duration);
        let stats = self.stats.get(&c.id);

        let mut actions = ui::results_toolbar().gap_x(px(6.));
        let change = |element: &'static str,
                      glyph: &'static str,
                      label: &'static str,
                      verb: Verb,
                      cx: &mut Context<Self>| {
            let (id, name) = (id.clone(), name.clone());
            ui::text_button(
                element,
                Some(glyph),
                t(label),
                idle,
                theme,
                cx.listener(move |view, _, window, cx| {
                    view.change(verb, label, &id, &name, window, cx);
                }),
            )
            .bg(rgb(theme.control))
        };
        let (verb, verb_label, glyph) = Self::power(c.state);
        actions = actions.child(change("c-power", glyph, verb_label, verb, cx));
        if c.state != State::Stopped {
            actions = actions.child(change(
                "c-restart",
                "docker-restart",
                "Restart",
                Verb::Restart,
                cx,
            ));
        }
        if c.state == State::Running {
            actions = actions.child(change("c-pause", "docker-pause", "Pause", Verb::Pause, cx));
        }
        if c.state == State::Paused {
            actions = actions.child(change("c-stop", "docker-stop", "Stop", Verb::Stop, cx));
        }
        let shell = (id.clone(), name.clone());
        let logs = (id.clone(), name.clone());
        let inspect = (id.clone(), name.clone());
        actions = actions
            .child(
                ui::text_button(
                    "c-logs",
                    Some("docker-logs"),
                    t("Logs"),
                    true,
                    theme,
                    cx.listener(move |view, _, window, cx| {
                        view.open_logs(logs.1.clone(), vec![logs.clone()], window, cx);
                    }),
                )
                .bg(rgb(theme.control)),
            )
            .child(
                ui::text_button(
                    "c-shell",
                    Some("docker-shell"),
                    t("Shell"),
                    c.state == State::Running,
                    theme,
                    cx.listener(move |view, _, _, cx| view.open_shell(&shell.0, &shell.1, cx)),
                )
                .bg(rgb(theme.control)),
            )
            .child(
                ui::text_button(
                    "c-inspect",
                    Some("info"),
                    t("Inspect"),
                    self.inspecting.is_none(),
                    theme,
                    cx.listener(move |view, _, _, cx| {
                        view.inspect(inspect.0.clone(), inspect.1.clone(), cx);
                    }),
                )
                .bg(rgb(theme.control)),
            );
        if c.state == State::Stopped {
            actions = actions.child(change("c-remove", "trash", "Remove", Verb::Remove, cx));
        }

        let header = ui::results_toolbar()
            .child(ui::icon_button(
                "c-back",
                "arrow-left",
                t("Back"),
                true,
                theme,
                cx.listener(|view, _, window, cx| view.close_container(window, cx)),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(primary(c.name.clone(), theme).text_size(ui_text(16.)))
                    .child(detail(image_name(&c.image).to_owned(), theme)),
            )
            .child(ui::badge(t(label), tone, theme));

        let numbers = div()
            .flex_none()
            .flex()
            .gap(px(12.))
            .mx(px(ui::PAGE))
            .child(meter(
                "CPU",
                stats.map_or_else(|| "—".into(), |s| percent(s.cpu)),
                String::new(),
                None,
                theme.accent,
                theme,
            ))
            .child(meter(
                "Memory",
                stats.map_or_else(|| "—".into(), |s| memory(s.memory)),
                String::new(),
                None,
                theme.success,
                theme,
            ))
            .child(meter(
                if c.state == State::Stopped {
                    "Stopped for"
                } else {
                    "Uptime"
                },
                age,
                String::new(),
                None,
                theme.success,
                theme,
            ));

        let property = |label: &'static str, value: AnyElement| {
            div()
                .flex()
                .gap(px(12.))
                .py(px(4.))
                .child(
                    div()
                        .flex_none()
                        .w(px(110.))
                        .text_color(rgb(theme.secondary))
                        .child(t(label)),
                )
                .child(div().flex_1().min_w_0().child(value))
        };
        let text = |value: String| div().child(value).into_any_element();
        let copy = c.id.clone();
        let mut about = surface_card(theme)
            .gap(px(0.))
            .child(property(
                "ID",
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(c.short_id().to_owned())
                    .child(ui::icon_button(
                        "c-copy",
                        "copy",
                        t("Copy ID"),
                        true,
                        theme,
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                        },
                    ))
                    .into_any_element(),
            ))
            .child(property("Image", text(c.image.clone())))
            .child(property(
                "Created",
                text(tf(
                    "{0} ago",
                    &[&duration((docker::now() - c.created).max(0))],
                )),
            ));
        if !c.health.is_empty() {
            about = about.child(property("Health", text(c.health.clone())));
        }
        if c.state == State::Stopped {
            about = about.child(property("Exit code", text(c.exit_code.to_string())));
        }
        if let Some(project) = &c.project {
            about = about
                .child(property(
                    "Compose",
                    text(format!("{} / {}", project.name, c.service)),
                ))
                .child(property("Directory", text(project.directory.clone())));
        }
        let ports = published(c);
        if !ports.is_empty() {
            about = about.child(property(
                "Ports",
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.))
                    .children(
                        ports
                            .iter()
                            .enumerate()
                            .map(|(index, port)| port_chip(("c-port", index), port, remote, theme)),
                    )
                    .into_any_element(),
            ));
        }
        if !c.networks.is_empty() {
            about = about.child(property("Networks", text(c.networks.join(", "))));
        }
        if !c.mounts.is_empty() {
            about = about.child(property(
                "Mounts",
                div()
                    .children(
                        c.mounts
                            .iter()
                            .map(|mount| div().truncate().child(mount.source.clone())),
                    )
                    .into_any_element(),
            ));
        }

        ui::page(theme)
            .child(header)
            .child(actions)
            .child(numbers)
            .child(
                div()
                    .id("docker-container-about")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(ui::PAGE))
                    .pb(px(12.))
                    .child(about),
            )
    }
}

fn all_in_compose(count: usize, theme: Theme, cx: &mut Context<DockerView>) -> Div {
    let title = if count == 1 {
        t("The only container is in a Compose project").to_owned()
    } else {
        tf(
            "All {0} containers are in Compose projects",
            &[&count.to_string()],
        )
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(12.))
        .child(crate::icons::icon("docker-container", 56., theme.muted))
        .child(
            div()
                .text_size(ui_text(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.heading))
                .child(title),
        )
        .child(
            controls::button("containers-to-compose", t("Open Compose"), theme)
                .debug_selector(|| "docker-to-compose".into())
                .text_color(rgb(theme.accent))
                .on_click(
                    cx.listener(|view, _, window, cx| view.show_tab(Tab::Compose, window, cx)),
                ),
        )
}
