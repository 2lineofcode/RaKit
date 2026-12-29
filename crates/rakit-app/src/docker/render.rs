//! The page frame and its tabs.

use super::*;
use crate::{
    network::ui::{self, Col, Tone},
    prefs::{Prefs, ui_text},
    ui as controls,
};
use rakit_core::{i18n::translate, theme::Theme};
use std::collections::BTreeMap;

const NARROW: f32 = 1000.;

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

fn primary(text: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .truncate()
        .text_color(rgb(theme.heading))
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
        let tabs: Vec<_> = TABS
            .iter()
            .enumerate()
            .map(|(index, &(tab, glyph, label))| {
                controls::page_tab(
                    ("docker-tab", index),
                    glyph,
                    t(label),
                    self.tab == tab,
                    theme,
                )
                .tab_index(0)
                .on_click(cx.listener(move |view, _, window, cx| view.show_tab(tab, window, cx)))
            })
            .collect();

        // Where changes go, always in view.
        let endpoint = self.context.as_ref().map(|c| c.endpoint.clone());
        let destination = ui::results_toolbar()
            .py(px(8.))
            .child(
                div()
                    .text_color(rgb(theme.muted))
                    .child(t("Docker context")),
            )
            .child(self.contexts_menu.clone())
            .children(endpoint.map(|endpoint| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(theme.secondary))
                    .child(endpoint)
            }))
            .children(
                self.remote()
                    .then(|| ui::badge(t("Remote daemon"), Tone::Warning, theme)),
            )
            .child(
                ui::actions()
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
                    Tab::Dashboard => self.dashboard(theme),
                    Tab::Containers => self.containers(theme, window, cx),
                    Tab::Compose => self.compose(theme, cx),
                    Tab::Images => self.images(theme, window, cx),
                    Tab::Volumes => self.volumes(theme, window, cx),
                    Tab::Networks => self.networks(theme, window, cx),
                },
            }
        };
        let notice = self.notice.clone().into_iter().collect();
        ui::page(theme)
            .gap(px(0.))
            .child(controls::page_tabs(tabs, theme))
            .child(destination)
            .child(div().flex_1().min_h_0().child(body))
            .children(ui::notice(notice, theme))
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
                "debug-stop",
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

    fn dashboard(&mut self, theme: Theme) -> Div {
        let Some(data) = &self.data else {
            return ui::page(theme);
        };
        let count =
            |wanted: fn(State) -> bool| data.containers.iter().filter(|c| wanted(c.state)).count();
        let running = count(|s| matches!(s, State::Running | State::Restarting));
        let cpu: f64 = self.stats.values().map(|s| s.cpu).sum();
        let used: u64 = self.stats.values().map(|s| s.memory).sum();
        let sampled = !self.stats.is_empty();
        let dash = || "—".to_owned();
        let (cpus, total) = data.host.unwrap_or_default();
        let version = data.version.as_ref();
        ui::page(theme)
            .child(ui::stats(
                vec![
                    ("Daemon", t("Running").into(), Tone::Success),
                    (
                        "Server version",
                        version.map_or_else(dash, |v| v.server.clone()),
                        Tone::Neutral,
                    ),
                    (
                        "CLI version",
                        version.map_or_else(dash, |v| v.client.clone()),
                        Tone::Neutral,
                    ),
                    ("Context", self.context_name().to_owned(), Tone::Neutral),
                ],
                theme,
            ))
            .child(ui::stats(
                vec![
                    ("Running", running.to_string(), Tone::Success),
                    (
                        "Paused",
                        count(|s| s == State::Paused).to_string(),
                        Tone::Warning,
                    ),
                    (
                        "Stopped",
                        count(|s| s == State::Stopped).to_string(),
                        Tone::Neutral,
                    ),
                ],
                theme,
            ))
            .child(ui::stats(
                vec![
                    (
                        "Container CPU",
                        if !sampled {
                            dash()
                        } else if cpus > 0 {
                            // `docker stats` counts one full CPU as 100%.
                            percent(cpu / f64::from(cpus))
                        } else {
                            percent(cpu)
                        },
                        Tone::Accent,
                    ),
                    (
                        "Container memory",
                        if sampled { memory(used) } else { dash() },
                        Tone::Accent,
                    ),
                    (
                        "Host CPUs",
                        if cpus > 0 { cpus.to_string() } else { dash() },
                        Tone::Neutral,
                    ),
                    (
                        "Host memory",
                        if total > 0 { memory(total) } else { dash() },
                        Tone::Neutral,
                    ),
                ],
                theme,
            ))
    }

    fn search_toolbar(
        &mut self,
        label: &'static str,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let search = Self::input(&mut self.search, "Search…", window, cx);
        ui::toolbar(theme).child(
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
        let narrow = f32::from(window.viewport_size().width) < NARROW;
        let columns: Vec<(&'static str, Col, bool)> = [
            Some(("Name", Col::Flex(30.), false)),
            Some(("Status", Col::Flex(14.), false)),
            Some(("Uptime", Col::Flex(11.), false)),
            (!narrow).then_some(("Ports", Col::Flex(23.), false)),
            Some(("CPU", Col::Flex(9.), true)),
            Some(("Memory", Col::Flex(13.), true)),
        ]
        .into_iter()
        .flatten()
        .collect();
        let now = docker::now();
        let rows: Vec<(Container, Option<Stats>)> = self
            .visible_containers(cx)
            .into_iter()
            .map(|c| (c.clone(), self.stats.get(&c.id).cloned()))
            .collect();
        let count = rows.len();
        let selected = self.selected.clone();
        let body = if count == 0 {
            let title = if self.data.as_ref().is_none_or(|d| d.containers.is_empty()) {
                "No containers yet"
            } else {
                "No matching containers"
            };
            div()
                .flex_1()
                .min_h_0()
                .child(ui::empty("server", t(title), None, theme))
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
                        let mut cells = widths.iter().map(|&(_, col, right)| {
                            ui::cell(col).when(right, |cell| cell.flex().justify_end())
                        });
                        let mut cell = || cells.next().unwrap_or_else(div);
                        ui::table_row(("container", index), theme)
                            .tab_index(0)
                            .cursor_pointer()
                            .when(selected.as_deref() == Some(c.id.as_str()), |row| {
                                row.bg(rgb(theme.raised))
                            })
                            .child(
                                cell()
                                    .child(primary(c.name.clone(), theme))
                                    .child(detail(c.image.clone(), theme)),
                            )
                            .child(cell().child(div().flex().child(state_badge(c, theme))))
                            .child(cell().child(match c.state {
                                State::Stopped => "—".into(),
                                _ => c.age(now).map_or_else(|| "—".into(), duration),
                            }))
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
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |view, cx| {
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
        let selection = self
            .selection_bar(theme, cx)
            .unwrap_or_else(|| self.selection_hint(theme));
        ui::page(theme)
            .child(toolbar)
            .child(selection)
            .child(ui::table(ui::table_head(&columns, theme), body, theme))
    }

    /// Holds the selection bar's place, so the clicked row does not move away
    /// from under the pointer when the actions appear.
    fn selection_hint(&self, theme: Theme) -> Div {
        ui::results_toolbar().child(
            div()
                .h(px(crate::ui::CONTROL_HEIGHT))
                .flex()
                .items_center()
                .text_color(rgb(theme.secondary))
                .child(t("Select a container to see its actions.")),
        )
    }

    /// What can be done with the clicked container.
    fn selection_bar(&mut self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let id = self.selected.as_ref()?;
        let c = self
            .data
            .as_ref()?
            .containers
            .iter()
            .find(|c| &c.id == id)?;
        let (id, name, state) = (c.id.clone(), c.name.clone(), c.state);
        let url = c
            .ports
            .iter()
            .find_map(Port::url)
            .filter(|_| state == State::Running && !self.remote());
        let idle = !self.busy();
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
                    let title = tf("{0} {1}?", &[t(label), &name]);
                    let action = Action::Container(verb, id.clone());
                    view.request(action, title, label, window, cx);
                }),
            )
        };
        let mut bar = ui::results_toolbar().child(ui::title(name.clone()));
        if state == State::Stopped {
            bar = bar.child(change("c-start", "play", "Start", Verb::Start, cx));
        } else {
            bar = bar
                .child(change("c-stop", "debug-stop", "Stop", Verb::Stop, cx))
                .child(change(
                    "c-restart",
                    "debug-restart",
                    "Restart",
                    Verb::Restart,
                    cx,
                ))
                .child(if state == State::Paused {
                    change("c-resume", "play", "Resume", Verb::Unpause, cx)
                } else {
                    change("c-pause", "clock", "Pause", Verb::Pause, cx)
                });
        }
        let logs = (id.clone(), name.clone());
        bar = bar.child(ui::text_button(
            "c-logs",
            Some("list"),
            t("Logs"),
            true,
            theme,
            cx.listener(move |view, _, window, cx| {
                view.open_logs(logs.1.clone(), vec![logs.clone()], window, cx);
            }),
        ));
        if state == State::Running {
            let (id, name) = (id.clone(), name.clone());
            bar = bar.child(ui::text_button(
                "c-shell",
                Some("terminal"),
                t("Shell"),
                true,
                theme,
                cx.listener(move |view, _, _, cx| view.open_shell(&id, &name, cx)),
            ));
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
            bar = bar.child(change("c-remove", "trash", "Remove", Verb::Remove, cx));
        }
        Some(bar)
    }

    fn compose(&mut self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let Some(data) = &self.data else {
            return ui::page(theme);
        };
        // project → service → containers
        type Services<'a> = BTreeMap<&'a str, Vec<&'a Container>>;
        let mut projects: BTreeMap<&str, (&Project, Services)> = BTreeMap::new();
        for c in &data.containers {
            if let Some(project) = &c.project {
                projects
                    .entry(&project.name)
                    .or_insert_with(|| (project, Services::new()))
                    .1
                    .entry(&c.service)
                    .or_default()
                    .push(c);
            }
        }
        if projects.is_empty() {
            return ui::page(theme).child(ui::empty(
                "list-tree",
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
            let mut card = ui::toolbar(theme)
                .flex_col()
                .flex_nowrap()
                .items_stretch()
                .gap(px(4.))
                .child(primary(name.to_owned(), theme).font_weight(FontWeight::SEMIBOLD))
                .child(detail(project.directory.clone(), theme))
                .children(checked.cloned().flatten().map(|problem| {
                    div()
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.warning))
                        .child(translate(&problem))
                }));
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
                        .h(px(34.))
                        .gap(px(10.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(primary(service.to_owned(), theme)),
                        )
                        .child(ui::badge(label, tone, theme))
                        .child(button(
                            "s-start",
                            "play",
                            "Start",
                            ComposeVerb::Start,
                            running < containers.len(),
                            cx,
                        ))
                        .child(button(
                            "s-stop",
                            "debug-stop",
                            "Stop",
                            ComposeVerb::Stop,
                            running > 0,
                            cx,
                        ))
                        .child(button(
                            "s-restart",
                            "debug-restart",
                            "Restart",
                            ComposeVerb::Restart,
                            true,
                            cx,
                        ))
                        .child(ui::icon_button(
                            ("s-logs", row_index),
                            "list",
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
        ui::page(theme).child(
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
                        ui::table_row((id, index), theme)
                            .children(row.cells.iter().zip(&widths).enumerate().map(
                                |(column, ((main, sub), &(_, width, _)))| {
                                    ui::cell(width)
                                        .child(if column == 0 {
                                            primary(main.clone(), theme)
                                        } else {
                                            div().truncate().child(main.clone())
                                        })
                                        .when(!sub.is_empty(), |cell| {
                                            cell.child(detail(sub.clone(), theme))
                                        })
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
                                theme,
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
        ui::page(theme).child(toolbar).child(ui::table(
            ui::table_head(&columns, theme),
            body,
            theme,
        ))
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
                    .child(ui::run_button(
                        "docker-pull",
                        pulling,
                        t(if pulling { "Cancel" } else { "Pull" }),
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
            glyph: "file-zip",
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
            glyph: "database",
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
            glyph: "globe",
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
