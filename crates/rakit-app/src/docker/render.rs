//! The page frame and its tabs.

use super::*;
use crate::{
    network::ui::{self, Col, Tone},
    prefs::{Prefs, ui_text},
    ui as controls,
};
use rakit_core::{i18n::translate, theme::Theme};
use std::collections::BTreeMap;

const NARROW: f32 = 1100.;

fn state_badge(container: &Container, theme: Theme) -> Div {
    let (label, tone) = match container.state {
        State::Running if container.health == "unhealthy" => ("Unhealthy", Tone::Error),
        State::Running => ("Running", Tone::Success),
        State::Paused => ("Paused", Tone::Warning),
        State::Restarting => ("Restarting", Tone::Warning),
        State::Stopped if container.status == "created" => ("Created", Tone::Neutral),
        State::Stopped if container.exit_code != 0 => ("Exited", Tone::Error),
        State::Stopped => ("Stopped", Tone::Neutral),
    };
    ui::badge(t(label), tone, theme)
}

/// `95s` as `1m`, the two largest parts at most.
pub(super) fn duration(seconds: i64) -> String {
    let (days, hours, minutes) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60);
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        format!("{seconds}s")
    }
}

pub(super) fn memory(bytes: u64) -> String {
    const GIB: f64 = 1024. * 1024. * 1024.;
    let value = bytes as f64;
    ui::localized(if value >= GIB {
        format!("{:.2} GiB", value / GIB)
    } else {
        format!("{:.1} MiB", value / (1024. * 1024.))
    })
}

fn percent(value: f64) -> String {
    ui::localized(format!("{value:.1}%"))
}

fn ports(container: &Container) -> String {
    container
        .ports
        .iter()
        .map(|port| match &port.host {
            Some((_, host)) => format!("{host}→{}/{}", port.container, port.protocol),
            None => format!("{}/{}", port.container, port.protocol),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The second, muted line of a table cell.
fn detail(text: String, theme: Theme) -> Div {
    div()
        .truncate()
        .text_size(ui_text(11.))
        .text_color(rgb(theme.secondary))
        .child(text)
}

fn resource_icon(glyph: &'static str, theme: Theme) -> Div {
    div()
        .size(px(32.))
        .flex_none()
        .rounded(px(8.))
        .bg(ui::alpha(theme.accent, 0x13))
        .flex()
        .items_center()
        .justify_center()
        .child(crate::icons::icon(glyph, 18., theme.accent))
}

fn primary(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .truncate()
        .text_size(ui_text(13.))
        .text_color(rgb(theme.heading))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}

#[derive(Clone)]
struct Resource {
    /// Four cells: main text and an optional second line.
    cells: [(String, String); 4],
    /// The change and the name to confirm it with; `None` when it must stay.
    remove: Option<(Action, String)>,
}

struct Listing {
    id: &'static str,
    columns: [(&'static str, Col, bool); 4],
    glyph: &'static str,
    empty: &'static str,
}

fn usage(users: &[&str]) -> (String, String) {
    if users.is_empty() {
        (t("Unused").into(), String::new())
    } else {
        (
            tf("In use ({0})", &[&users.len().to_string()]),
            users.join(", "),
        )
    }
}

impl DockerView {
    pub(super) fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        if keys.key == "c"
            && (keys.modifiers.platform || keys.modifiers.control)
            && matches!(self.overlay, Overlay::Logs(_))
        {
            self.copy_logs(cx);
            cx.stop_propagation();
        }
    }

    pub(super) fn page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let compact = window.viewport_size().width < px(820.);
        let mut sidebar = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(4.))
            .w(px(if compact { 54. } else { 178. }))
            .p(px(8.))
            .bg(rgb(theme.panel))
            .border_r_1()
            .border_color(rgb(theme.line))
            .when(!compact, |bar| {
                bar.child(
                    div()
                        .px(px(10.))
                        .py(px(12.))
                        .text_size(ui_text(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.heading))
                        .child("DOCKER"),
                )
            });
        for (index, (tab, glyph, label)) in TABS.into_iter().enumerate() {
            let active = self.tab == tab;
            let id = ("docker-tab", index);
            let label = t(label);
            let item = if compact {
                controls::icon_segment(id, glyph, label, label, active, theme)
            } else {
                controls::list_row(id, active, theme)
                    .aria_label(label)
                    .tab_index(0)
                    .px(px(10.))
                    .gap(px(10.))
                    .child(crate::icons::icon(
                        glyph,
                        18.,
                        if active {
                            theme.accent
                        } else {
                            theme.secondary
                        },
                    ))
                    .text_size(ui_text(13.))
                    .text_color(rgb(theme.secondary))
                    .child(label)
                    .children(self.data.as_ref().and_then(|data| {
                        let count = match tab {
                            Tab::Containers => data.containers.len(),
                            Tab::Compose => data
                                .containers
                                .iter()
                                .filter_map(|c| c.project.as_ref().map(|p| &p.name))
                                .collect::<HashSet<_>>()
                                .len(),
                            Tab::Images if !data.images.is_empty() => data.images.len(),
                            Tab::Volumes if !data.volumes.is_empty() => data.volumes.len(),
                            Tab::Networks if !data.networks.is_empty() => data.networks.len(),
                            _ => return None,
                        };
                        Some(detail(count.to_string(), theme).ml_auto())
                    }))
                    .when(active, |row| {
                        row.font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.heading))
                    })
            };
            sidebar = sidebar.child(
                item.debug_selector(move || format!("docker-nav-{index}"))
                    .h(px(34.))
                    .on_click(
                        cx.listener(move |view, _, window, cx| view.show_tab(tab, window, cx)),
                    ),
            );
        }
        if !compact && let Some(data) = &self.data {
            let running = data
                .containers
                .iter()
                .filter(|c| c.state == State::Running)
                .count();
            sidebar = sidebar.child(
                div()
                    .mt_auto()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().size(px(7.)).rounded_full().bg(rgb(theme.success)))
                            .child(primary(t("Daemon"), theme)),
                    )
                    .child(detail(
                        tf(
                            "{0}/{1} running",
                            &[&running.to_string(), &data.containers.len().to_string()],
                        ),
                        theme,
                    )),
            );
        }
        let title = match self.overlay {
            Overlay::Logs(_) => "Logs",
            Overlay::Inspect(_) => "Inspect",
            Overlay::None => TABS[self.tab as usize].2,
        };
        // Where changes go, always in view.
        let endpoint = self.context.as_ref().map(|c| c.endpoint.clone());
        let destination = ui::results_toolbar()
            .py(px(12.))
            .mb(px(12.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .text_size(ui_text(18.))
                    .line_height(ui_text(24.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.heading))
                    .child(t(title)),
            )
            .child(div().ml_auto().child(self.contexts_menu.clone()))
            .children(
                self.remote()
                    .then(|| ui::badge(t("Remote daemon"), Tone::Warning, theme)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(
                        self.action
                            .as_ref()
                            .map(|(_, title)| ui::loading(title.clone(), theme).py(px(0.))),
                    )
                    .child(ui::filled_button(
                        "docker-refresh",
                        "refresh",
                        t("Refresh"),
                        // Polling would dim it every few seconds.
                        true,
                        theme,
                        cx.listener(|view, _, _, cx| {
                            view.notice = None;
                            view.refresh(cx);
                        }),
                    )),
            );

        let body = if let Some(problem) = self.problem.clone() {
            self.problem_page(&problem, theme, cx)
        } else if self.data.is_none() {
            ui::page(theme).child(ui::loading(t("Loading…"), theme))
        } else {
            match self.overlay {
                Overlay::Logs(_) => self.logs_page(theme, window, cx),
                Overlay::Inspect(_) => self.inspect_page(theme, cx),
                Overlay::None => match self.tab {
                    Tab::Dashboard => self.dashboard(theme, window, cx),
                    Tab::Containers => self.containers(theme, window, cx),
                    Tab::Compose => self.compose(theme, window, cx),
                    Tab::Images => self.images(theme, window, cx),
                    Tab::Volumes => self.volumes(theme, window, cx),
                    Tab::Networks => self.networks(theme, window, cx),
                },
            }
        };
        let notice = self.notice.clone().into_iter().collect();
        ui::page(theme)
            .gap(px(0.))
            .flex_row()
            .child(
                div()
                    .id("docker-navigation")
                    .flex_none()
                    .flex()
                    .overflow_y_scroll()
                    .bg(rgb(theme.panel))
                    .child(sidebar),
            )
            .child(
                ui::page(theme)
                    .flex_1()
                    .gap(px(0.))
                    .child(destination)
                    .child(div().flex_1().min_h_0().child(body))
                    .children(ui::notice(notice, theme))
                    .children(endpoint.map(|endpoint| {
                        ui::results_toolbar()
                            .border_t_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.panel))
                            .child(crate::icons::icon("docker-network", 14., theme.secondary))
                            .child(detail(endpoint, theme).flex_1())
                            .children(
                                self.data
                                    .as_ref()
                                    .and_then(|data| data.version.as_ref())
                                    .map(|v| {
                                        detail(
                                            format!(
                                                "Docker Engine {}   ·   CLI {}",
                                                v.server, v.client
                                            ),
                                            theme,
                                        )
                                    }),
                            )
                    })),
            )
    }

    fn problem_page(
        &mut self,
        problem: &docker::Error,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let (glyph, title, help) = match problem {
            docker::Error::NotInstalled => (
                "warning",
                "Docker is not installed.",
                "Install the Docker CLI, then refresh.",
            ),
            docker::Error::DaemonDown(_) => (
                "docker-stop",
                "The Docker daemon is not running.",
                "Start Docker Desktop or the docker service, then refresh.",
            ),
            docker::Error::PermissionDenied(_) => (
                "error",
                "Permission to use Docker was denied.",
                "Give your account access to the Docker socket. RaKit never runs sudo.",
            ),
            docker::Error::Context(_) => (
                "warning",
                "This Docker context is not available.",
                "Choose another context or fix it with the docker context command.",
            ),
            _ => ("error", "Docker data unavailable", "Refresh to try again."),
        };
        let mut text = t(help).to_owned();
        if !problem.detail().is_empty() {
            text.push('\n');
            text.push_str(problem.detail());
        }
        ui::page(theme).child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(ui::empty(glyph, t(title), Some(text.into()), theme).h_auto())
                .child(ui::text_button(
                    "docker-retry",
                    Some("refresh"),
                    t("Try again"),
                    self.refresh.is_none(),
                    theme,
                    cx.listener(|view, _, _, cx| view.refresh(cx)),
                )),
        )
    }

    fn dashboard(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(data) = &self.data else {
            return ui::page(theme);
        };
        let Some((cpus, total)) = data.host else {
            return ui::page(theme).child(ui::loading(t("Loading…"), theme));
        };
        let cpu = self.stats.values().map(|s| s.cpu).sum::<f64>() / f64::from(cpus.max(1));
        let used = self.stats.values().map(|s| s.memory).sum::<u64>();
        let meter = |label, value: String, capacity: String, ratio: f64, color| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(8.))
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
                                .child(if self.stats.is_empty() {
                                    "—".to_owned()
                                } else {
                                    value
                                }),
                        )
                        .child(detail(capacity, theme)),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(5.))
                        .rounded_full()
                        .bg(rgb(theme.line))
                        .overflow_hidden()
                        .when(!self.stats.is_empty() && ratio.is_finite(), |track| {
                            track.child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(color))
                                    .w(relative(ratio.clamp(0., 1.) as f32)),
                            )
                        }),
                )
        };
        let mut filters = ui::results_toolbar();
        let paused = data
            .containers
            .iter()
            .filter(|c| c.state == State::Paused)
            .count();
        let stopped = data
            .containers
            .iter()
            .filter(|c| c.state == State::Stopped)
            .count();
        let all = data.containers.len();
        for (index, count) in [all, all - paused - stopped, paused, stopped]
            .into_iter()
            .enumerate()
        {
            let label = if index == 0 {
                "Containers"
            } else {
                FILTERS[index]
            };
            filters = filters.child(
                controls::chip(
                    ("docker-state", index),
                    format!("{}  {count}", t(label)),
                    false,
                    true,
                    theme,
                )
                .debug_selector(move || format!("docker-filter-{index}"))
                .tab_index(0)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.filter.update(cx, |filter, cx| {
                        filter.selected = index;
                        cx.notify();
                    });
                    view.selected = None;
                    view.show_tab(Tab::Containers, window, cx);
                })),
            );
        }
        let mut rows: Vec<_> = data.containers.iter().collect();
        rows.sort_by_key(|c| std::cmp::Reverse(self.stats.get(&c.id).map(|s| s.memory)));
        ui::page(theme)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(28.))
                    .mx(px(ui::PAGE))
                    .py(px(6.))
                    .child(meter(
                        "Container CPU",
                        percent(cpu),
                        format!("{} · {cpus}", t("Host CPUs")),
                        cpu / 100.,
                        theme.accent,
                    ))
                    .child(meter(
                        "Container memory",
                        memory(used),
                        format!("/ {}", memory(total)),
                        used as f64 / total as f64,
                        theme.success,
                    )),
            )
            .child(filters)
            .child(self.container_table(rows, theme, window, cx))
    }

    fn search_toolbar(
        &mut self,
        label: &'static str,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let search = Self::input(&mut self.search, "Search…", window, cx);
        ui::results_toolbar().gap_x(px(8.)).child(
            ui::search_box(&search, label, theme, window, cx)
                .w_auto()
                .flex_1()
                .min_w(px(180.)),
        )
    }

    fn containers(&mut self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let toolbar = self
            .search_toolbar("Search containers", theme, window, cx)
            .child(self.filter.clone())
            .child(self.sort.clone());
        let rows = self.visible_containers(cx);
        let selection = rows
            .iter()
            .find(|c| self.selected.as_ref() == Some(&c.id))
            .map(|c| self.selection_bar(c, theme, cx));
        ui::page(theme)
            .child(toolbar)
            .child(self.container_table(rows, theme, window, cx))
            .children(selection)
    }

    fn container_table(
        &self,
        containers: Vec<&Container>,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let overview = self.tab == Tab::Dashboard;
        let narrow = f32::from(window.viewport_size().width) < NARROW;
        let columns: Vec<(&'static str, Col, bool)> = [
            Some(("Name", Col::Flex(30.), false)),
            Some(("Status", Col::Fixed(106.), false)),
            (!narrow).then_some(("Ports", Col::Flex(23.), false)),
            Some(("CPU", Col::Fixed(70.), true)),
            Some(("Memory", Col::Fixed(104.), true)),
            Some(("Actions", Col::Fixed(108.), true)),
        ]
        .into_iter()
        .flatten()
        .collect();
        let now = docker::now();
        let rows: Vec<(Container, Option<Stats>)> = containers
            .into_iter()
            .map(|c| (c.clone(), self.stats.get(&c.id).cloned()))
            .collect();
        let count = rows.len();
        let selected = self.selected.clone().filter(|_| !overview);
        let idle = !self.busy();
        let body = if count == 0 {
            let title = if self.data.as_ref().is_none_or(|d| d.containers.is_empty()) {
                "No containers yet"
            } else {
                "No matching containers"
            };
            div()
                .flex_1()
                .min_h_0()
                .child(ui::empty("docker-container", t(title), None, theme))
                .into_any_element()
        } else {
            let weak = cx.entity().downgrade();
            let widths = columns.clone();
            uniform_list("docker-containers", count, move |range, _, _| {
                range
                    .map(|index| {
                        let (c, stats) = &rows[index];
                        let id = c.id.clone();
                        let weak = weak.clone();
                        let log_view = weak.clone();
                        let shell_view = weak.clone();
                        let action_view = weak.clone();
                        let shell = (id.clone(), c.name.clone());
                        let target = (id.clone(), c.name.clone());
                        let (verb, label, glyph) = if c.state == State::Stopped {
                            (Verb::Start, "Start", "docker-start")
                        } else {
                            (Verb::Stop, "Stop", "docker-stop")
                        };
                        let source = (id.clone(), c.name.clone());
                        let mut cells = widths.iter().map(|&(_, col, right)| {
                            ui::cell(col).when(right, |cell| cell.flex().justify_end())
                        });
                        let mut cell = || cells.next().unwrap_or_else(div);
                        ui::resource_row(("container", index), theme)
                            .tab_index(0)
                            .cursor_pointer()
                            .when(selected.as_deref() == Some(c.id.as_str()), |row| {
                                row.bg(rgb(theme.raised))
                            })
                            .child(
                                cell()
                                    .flex()
                                    .gap(px(10.))
                                    .items_center()
                                    .child(resource_icon("docker-container", theme))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(primary(c.name.clone(), theme))
                                            .child(detail(c.image.clone(), theme)),
                                    ),
                            )
                            .child(
                                cell()
                                    .child(div().flex().child(state_badge(c, theme)))
                                    .when(c.state != State::Stopped, |status| {
                                        status.child(detail(
                                            c.age(now).map_or_else(|| "—".into(), duration),
                                            theme,
                                        ))
                                    }),
                            )
                            .when(!narrow, |row| {
                                row.child(cell().child(div().truncate().child(ports(c))))
                            })
                            .child(
                                cell().child(
                                    stats
                                        .as_ref()
                                        .map_or_else(|| "—".into(), |s| percent(s.cpu)),
                                ),
                            )
                            .child(
                                cell().child(
                                    stats
                                        .as_ref()
                                        .map_or_else(|| "—".into(), |s| memory(s.memory)),
                                ),
                            )
                            .child(
                                cell()
                                    .gap(px(3.))
                                    .child(
                                        ui::icon_button(
                                            ("logs", index),
                                            "docker-logs",
                                            t("Logs"),
                                            true,
                                            theme,
                                            move |_, window, cx| {
                                                cx.stop_propagation();
                                                let _ = log_view.update(cx, |view, cx| {
                                                    view.open_logs(
                                                        source.1.clone(),
                                                        vec![source.clone()],
                                                        window,
                                                        cx,
                                                    )
                                                });
                                            },
                                        )
                                        .debug_selector(move || format!("docker-logs-{index}")),
                                    )
                                    .child(ui::icon_button(
                                        ("shell", index),
                                        "docker-shell",
                                        t("Shell"),
                                        c.state == State::Running,
                                        theme,
                                        move |_, _, cx| {
                                            cx.stop_propagation();
                                            let _ = shell_view.update(cx, |view, cx| {
                                                view.open_shell(&shell.0, &shell.1, cx)
                                            });
                                        },
                                    ))
                                    .child(ui::icon_button(
                                        ("power", index),
                                        glyph,
                                        t(label),
                                        idle,
                                        Theme {
                                            secondary: if c.state == State::Stopped {
                                                theme.success
                                            } else {
                                                theme.error
                                            },
                                            ..theme
                                        },
                                        move |_, window, cx| {
                                            cx.stop_propagation();
                                            let _ = action_view.update(cx, |view, cx| {
                                                view.request(
                                                    Action::Container(verb, target.0.clone()),
                                                    tf("{0} {1}?", &[t(label), &target.1]),
                                                    label,
                                                    window,
                                                    cx,
                                                )
                                            });
                                        },
                                    )),
                            )
                            .on_click(move |_, window, cx| {
                                let _ = weak.update(cx, |view, cx| {
                                    if overview {
                                        view.filter.update(cx, |filter, cx| {
                                            filter.selected = 0;
                                            cx.notify();
                                        });
                                        view.show_tab(Tab::Containers, window, cx);
                                    }
                                    view.selected = Some(id.clone());
                                    cx.notify();
                                });
                            })
                    })
                    .collect()
            })
            .size_full()
            .into_any_element()
        };
        ui::resource_table(&columns, body, theme)
    }

    fn selection_bar(&self, c: &Container, theme: Theme, cx: &Context<Self>) -> Div {
        let (id, name, state) = (c.id.clone(), c.name.clone(), c.state);
        let url = c
            .ports
            .iter()
            .find_map(Port::url)
            .filter(|_| state == State::Running && !self.remote());
        let idle = !self.busy();
        let mut bar = ui::results_toolbar()
            .pb(px(10.))
            .gap_x(px(6.))
            .child(primary(name.clone(), theme).flex_1().min_w_0());
        if state != State::Stopped {
            let (verb, label, glyph) = if state == State::Paused {
                (Verb::Unpause, "Resume", "docker-start")
            } else {
                (Verb::Pause, "Pause", "docker-pause")
            };
            for (verb, label, glyph) in [
                (Verb::Restart, "Restart", "docker-restart"),
                (verb, label, glyph),
            ] {
                let (id, name) = (id.clone(), name.clone());
                bar = bar.child(ui::icon_button(
                    glyph,
                    glyph,
                    t(label),
                    idle,
                    theme,
                    cx.listener(move |view, _, window, cx| {
                        view.request(
                            Action::Container(verb, id.clone()),
                            tf("{0} {1}?", &[t(label), &name]),
                            label,
                            window,
                            cx,
                        );
                    }),
                ));
            }
        }
        let inspect = (id.clone(), name.clone());
        bar = bar.child(ui::text_button(
            "c-inspect",
            Some("info"),
            t("Inspect"),
            self.inspecting.is_none(),
            theme,
            cx.listener(move |view, _, _, cx| {
                view.inspect(inspect.0.clone(), inspect.1.clone(), cx);
            }),
        ));
        let copy = id.clone();
        bar = bar.child(ui::text_button(
            "c-copy",
            Some("copy"),
            t("Copy ID"),
            true,
            theme,
            move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())),
        ));
        if let Some(url) = url {
            bar = bar.child(ui::text_button(
                "c-open",
                Some("link-external"),
                t("Open port"),
                true,
                theme,
                move |_, _, cx| cx.open_url(&url),
            ));
        }
        if state == State::Stopped {
            bar = bar.child(ui::icon_button(
                "c-remove",
                "trash",
                t("Remove"),
                idle,
                theme,
                cx.listener(move |view, _, window, cx| {
                    view.request(
                        Action::Container(Verb::Remove, id.clone()),
                        tf("{0} {1}?", &[t("Remove"), &name]),
                        "Remove",
                        window,
                        cx,
                    );
                }),
            ));
        }
        bar
    }

    fn compose(&mut self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let toolbar = self.search_toolbar("Search Compose", theme, window, cx);
        let query = self.query(cx);
        let Some(data) = &self.data else {
            return ui::page(theme);
        };
        // project → service → containers
        type Services<'a> = BTreeMap<&'a str, Vec<&'a Container>>;
        let mut projects: BTreeMap<&str, (&Project, Services)> = BTreeMap::new();
        for c in &data.containers {
            if let Some(project) = &c.project {
                if !query.is_empty()
                    && ![&project.name, &c.service]
                        .iter()
                        .any(|field| field.to_lowercase().contains(&query))
                {
                    continue;
                }
                projects
                    .entry(&project.name)
                    .or_insert_with(|| (project, Services::new()))
                    .1
                    .entry(&c.service)
                    .or_default()
                    .push(c);
            }
        }
        if projects.is_empty() && !query.is_empty() {
            return ui::page(theme).child(toolbar).child(ui::empty(
                "docker-compose",
                t("No matches"),
                None,
                theme,
            ));
        }
        if projects.is_empty() {
            return ui::page(theme).child(ui::empty(
                "docker-compose",
                t("No Compose projects"),
                Some(t("Containers started by Docker Compose appear here.").into()),
                theme,
            ));
        }
        let idle = !self.busy();
        let mut row_index = 0usize;
        let mut cards = Vec::new();
        for (name, (project, services)) in projects {
            // Missing until the files were checked.
            let checked = data.projects.get(name);
            let runnable = matches!(checked, Some(None));
            let collapsed = self.collapsed_projects.contains(name);
            let key = name.to_owned();
            let header = controls::list_row(("compose-project", cards.len()), false, theme)
                .debug_selector({
                    let index = cards.len();
                    move || format!("docker-project-{index}")
                })
                .tab_index(0)
                .aria_label(name.to_owned())
                .h(px(44.))
                .gap(px(10.))
                .child(crate::icons::icon(
                    if collapsed {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                    14.,
                    theme.muted,
                ))
                .child(resource_icon("docker-compose", theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(primary(name.to_owned(), theme))
                        .child(detail(project.directory.clone(), theme)),
                )
                .child(controls::badge(services.len().to_string(), None, theme))
                .on_click(cx.listener(move |view, _, _, cx| {
                    if !view.collapsed_projects.remove(&key) {
                        view.collapsed_projects.insert(key.clone());
                    }
                    cx.notify();
                }));
            let mut card = ui::toolbar(theme)
                .flex_col()
                .flex_nowrap()
                .items_stretch()
                .gap(px(4.))
                .child(header)
                .children(checked.cloned().flatten().map(|problem| {
                    div()
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.warning))
                        .child(translate(&problem))
                }));
            if collapsed {
                cards.push(card);
                continue;
            }
            for (service, containers) in services {
                row_index += 1;
                let running = containers
                    .iter()
                    .filter(|c| c.state != State::Stopped)
                    .count();
                let button = |element: &'static str,
                              glyph: &'static str,
                              label: &'static str,
                              verb: ComposeVerb,
                              enabled: bool,
                              cx: &mut Context<Self>| {
                    let project = project.clone();
                    let service = service.to_owned();
                    ui::icon_button(
                        (element, row_index),
                        glyph,
                        t(label),
                        idle && runnable && enabled,
                        theme,
                        cx.listener(move |view, _, window, cx| {
                            let target = format!("{}/{service}", project.name);
                            let title = tf("{0} {1}?", &[t(label), &target]);
                            let action = Action::Compose(verb, project.clone(), service.clone());
                            view.request(action, title, label, window, cx);
                        }),
                    )
                };
                let sources: Vec<(String, String)> = containers
                    .iter()
                    .map(|c| (c.id.clone(), c.name.clone()))
                    .collect();
                let title = format!("{name}/{service}");
                let tone = if running == containers.len() {
                    Tone::Success
                } else if running == 0 {
                    Tone::Neutral
                } else {
                    Tone::Warning
                };
                let label = tf(
                    "{0}/{1} running",
                    &[&running.to_string(), &containers.len().to_string()],
                );
                card = card.child(
                    ui::table_row(("service", row_index), theme)
                        .h(px(46.))
                        .pl(px(32.))
                        .border_t_1()
                        .border_color(rgb(theme.line))
                        .gap(px(8.))
                        .child(crate::icons::icon("docker-container", 14., theme.muted))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(primary(service.to_owned(), theme))
                                .child(detail(containers[0].image.clone(), theme)),
                        )
                        .child(ui::badge(label, tone, theme))
                        .child(button(
                            "s-start",
                            "docker-start",
                            "Start",
                            ComposeVerb::Start,
                            running < containers.len(),
                            cx,
                        ))
                        .child(button(
                            "s-stop",
                            "docker-stop",
                            "Stop",
                            ComposeVerb::Stop,
                            running > 0,
                            cx,
                        ))
                        .child(button(
                            "s-restart",
                            "docker-restart",
                            "Restart",
                            ComposeVerb::Restart,
                            true,
                            cx,
                        ))
                        .child(ui::icon_button(
                            ("s-logs", row_index),
                            "docker-logs",
                            t("Logs"),
                            true,
                            theme,
                            cx.listener(move |view, _, window, cx| {
                                view.open_logs(title.clone(), sources.clone(), window, cx);
                            }),
                        )),
                );
            }
            cards.push(card);
        }
        ui::page(theme).child(toolbar).child(
            div()
                .id("docker-compose")
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .gap(px(8.))
                .pb(px(12.))
                .children(cards),
        )
    }

    /// A searchable list with a remove button, for images, volumes and networks.
    fn resources(
        &mut self,
        listing: Listing,
        rows: Vec<Resource>,
        toolbar: Div,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let query = self.query(cx);
        let rows: Vec<Resource> = rows
            .into_iter()
            .filter(|row| {
                query.is_empty()
                    || row.cells.iter().any(|(a, b)| {
                        a.to_lowercase().contains(&query) || b.to_lowercase().contains(&query)
                    })
            })
            .collect();
        let columns: Vec<_> = listing
            .columns
            .into_iter()
            .chain([("", Col::Fixed(40.), false)])
            .collect();
        let count = rows.len();
        let idle = !self.busy();
        let body = if count == 0 {
            let title = if query.is_empty() {
                listing.empty
            } else {
                "No matches"
            };
            let content = if query.is_empty() && self.refresh.is_some() {
                // A tab just opened has nothing to show until it is read.
                ui::loading(t("Loading…"), theme)
            } else {
                ui::empty(listing.glyph, t(title), None, theme)
            };
            div().flex_1().min_h_0().child(content).into_any_element()
        } else {
            let weak = cx.entity().downgrade();
            let widths = columns.clone();
            let id = listing.id;
            uniform_list(id, count, move |range, _, _| {
                range
                    .map(|index| {
                        let row = &rows[index];
                        let weak = weak.clone();
                        let remove = row.remove.clone();
                        ui::resource_row((id, index), theme)
                            .children(row.cells.iter().zip(&widths).enumerate().map(
                                |(column, ((main, sub), &(_, width, _)))| {
                                    let text = div()
                                        .min_w_0()
                                        .flex_1()
                                        .child(if column == 0 {
                                            primary(main.clone(), theme)
                                        } else {
                                            div().truncate().child(main.clone())
                                        })
                                        .when(!sub.is_empty(), |cell| {
                                            cell.child(detail(sub.clone(), theme))
                                        });
                                    ui::cell(width)
                                        .flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .when(column == 0, |cell| {
                                            cell.child(resource_icon(listing.glyph, theme))
                                        })
                                        .child(text)
                                },
                            ))
                            .child(ui::cell(Col::Fixed(40.)).child(ui::icon_button(
                                ("remove", index),
                                "trash",
                                t(if remove.is_some() {
                                    "Remove"
                                } else {
                                    "In use or built in"
                                }),
                                idle && remove.is_some(),
                                Theme {
                                    secondary: if remove.is_some() {
                                        theme.error
                                    } else {
                                        theme.muted
                                    },
                                    ..theme
                                },
                                move |_, window, cx| {
                                    let Some((action, name)) = remove.clone() else {
                                        return;
                                    };
                                    let _ = weak.update(cx, |view, cx| {
                                        let title = tf("{0} {1}?", &[t("Remove"), &name]);
                                        view.request(action, title, "Remove", window, cx);
                                    });
                                },
                            )))
                    })
                    .collect()
            })
            .size_full()
            .into_any_element()
        };
        ui::page(theme)
            .child(toolbar)
            .child(ui::resource_table(&columns, body, theme))
    }

    fn images(&mut self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let reference = Self::input(
            &mut self.reference,
            "Image to pull, e.g. nginx:latest",
            window,
            cx,
        );
        let pulling = self.pull.is_some();
        let progress = self
            .pull
            .as_ref()
            .map(|(_, progress, _)| progress.lock().unwrap().clone())
            .or_else(|| self.pull_status.clone());
        let weak = cx.entity().downgrade();
        let toolbar = self
            .search_toolbar("Search images", theme, window, cx)
            .child(
                ui::form()
                    .child(
                        ui::input_box(&reference, "Image reference", pulling, theme, window, cx)
                            .flex_1(),
                    )
                    .child(ui::action(
                        controls::dialog_button(
                            "docker-pull",
                            t(if pulling { "Cancel" } else { "Pull" }),
                            if pulling {
                                controls::Kind::Danger
                            } else {
                                controls::Kind::Primary
                            },
                            true,
                            theme,
                        )
                        .flex_row_reverse()
                        .gap(px(6.))
                        .child(crate::icons::icon(
                            if pulling {
                                "docker-stop"
                            } else {
                                "cloud-download"
                            },
                            16.,
                            if pulling {
                                theme.error
                            } else {
                                theme.accent_contrast
                            },
                        )),
                        true,
                        theme,
                        move |_, window, cx| {
                            let _ = weak.update(cx, |view, cx| view.pull(window, cx));
                        },
                    )),
            );
        let rows = self.data.as_ref().map_or_else(Vec::new, |data| {
            data.images
                .iter()
                .map(|image| {
                    let users: Vec<&str> = data
                        .containers
                        .iter()
                        .filter(|c| c.image_id == image.id)
                        .map(|c| c.name.as_str())
                        .collect();
                    let short = image.id.trim_start_matches("sha256:");
                    let name = if image.repository == "<none>" {
                        t("Untagged").to_owned()
                    } else {
                        format!("{}:{}", image.repository, image.tag)
                    };
                    Resource {
                        remove: users
                            .is_empty()
                            .then(|| (Action::RemoveImage(image.reference()), name.clone())),
                        cells: [
                            (name, short.chars().take(12).collect()),
                            (image.size.clone(), String::new()),
                            (image.created.clone(), String::new()),
                            usage(&users),
                        ],
                    }
                })
                .collect()
        });
        let listing = Listing {
            id: "docker-images",
            columns: [
                ("Repository:tag", Col::Flex(40.), false),
                ("Size", Col::Flex(12.), false),
                ("Created", Col::Flex(18.), false),
                ("Usage", Col::Flex(30.), false),
            ],
            glyph: "docker-layers",
            empty: "No images yet",
        };
        self.resources(listing, rows, toolbar, theme, cx).children(
            progress
                .filter(|line| !line.is_empty())
                .map(|line| ui::note(line, theme)),
        )
    }

    fn volumes(&mut self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let toolbar = self.search_toolbar("Search volumes", theme, window, cx);
        let rows = self.data.as_ref().map_or_else(Vec::new, |data| {
            data.volumes
                .iter()
                .map(|volume| {
                    let users: Vec<&str> = data
                        .containers
                        .iter()
                        .filter(|c| c.mounts.iter().any(|m| m.volume && m.source == volume.name))
                        .map(|c| c.name.as_str())
                        .collect();
                    Resource {
                        remove: users.is_empty().then(|| {
                            let name = volume.name.clone();
                            (Action::RemoveVolume(name.clone()), name)
                        }),
                        cells: [
                            (volume.name.clone(), String::new()),
                            (volume.driver.clone(), String::new()),
                            (volume.project.clone(), String::new()),
                            usage(&users),
                        ],
                    }
                })
                .collect()
        });
        let listing = Listing {
            id: "docker-volumes",
            columns: [
                ("Name", Col::Flex(40.), false),
                ("Driver", Col::Flex(12.), false),
                ("Compose project", Col::Flex(18.), false),
                ("Usage", Col::Flex(30.), false),
            ],
            glyph: "docker-volume",
            empty: "No volumes yet",
        };
        self.resources(listing, rows, toolbar, theme, cx)
    }

    fn networks(&mut self, theme: Theme, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let toolbar = self.search_toolbar("Search networks", theme, window, cx);
        let rows = self.data.as_ref().map_or_else(Vec::new, |data| {
            data.networks
                .iter()
                .map(|network| {
                    let users: Vec<&str> = data
                        .containers
                        .iter()
                        .filter(|c| c.networks.contains(&network.name))
                        .map(|c| c.name.as_str())
                        .collect();
                    Resource {
                        remove: (users.is_empty() && !network.builtin()).then(|| {
                            (
                                Action::RemoveNetwork(network.id.clone()),
                                network.name.clone(),
                            )
                        }),
                        cells: [
                            (network.name.clone(), network.id.chars().take(12).collect()),
                            (network.driver.clone(), network.scope.clone()),
                            (network.project.clone(), String::new()),
                            usage(&users),
                        ],
                    }
                })
                .collect()
        });
        let listing = Listing {
            id: "docker-networks",
            columns: [
                ("Name", Col::Flex(34.), false),
                ("Driver", Col::Flex(16.), false),
                ("Compose project", Col::Flex(18.), false),
                ("Usage", Col::Flex(32.), false),
            ],
            glyph: "docker-network",
            empty: "No networks",
        };
        self.resources(listing, rows, toolbar, theme, cx)
    }

    fn inspect_page(&mut self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let Overlay::Inspect(inspect) = &self.overlay else {
            return ui::page(theme);
        };
        let lines = inspect.lines.clone();
        let scroll = inspect.scroll.clone();
        let text = lines.join("\n");
        let widest = lines
            .iter()
            .enumerate()
            .max_by_key(|(_, line)| line.len())
            .map(|(index, _)| index);
        let title = inspect.title.clone();
        let font: SharedString = Prefs::get(cx).terminal_font(cx).into();
        let toolbar = ui::toolbar(theme)
            .child(ui::icon_button(
                "inspect-back",
                "arrow-left",
                t("Back"),
                true,
                theme,
                cx.listener(|view, _, window, cx| view.back(window, cx)),
            ))
            .child(ui::title(title))
            .child(
                div()
                    .text_color(rgb(theme.muted))
                    .child(t("Secrets are hidden.")),
            )
            .child(ui::actions().child(ui::text_button(
                "inspect-copy",
                Some("copy"),
                t("Copy"),
                true,
                theme,
                move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())),
            )));
        let list = uniform_list("docker-inspect", lines.len(), move |range, _, _| {
            range
                .map(|index| {
                    div()
                        .h(px(18.))
                        .px(px(12.))
                        .whitespace_nowrap()
                        .child(lines[index].clone())
                })
                .collect()
        })
        .with_width_from_item(widest)
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&scroll)
        .size_full()
        .font_family(font)
        .text_size(ui_text(11.));
        let list = crate::ui::sideways_list("docker-inspect-across", list, &scroll);
        let head = div().h(px(4.));
        ui::page(theme)
            .child(toolbar)
            .child(ui::table(head, list, theme))
    }
}
