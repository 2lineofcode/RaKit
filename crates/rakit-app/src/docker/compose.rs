//! The container tree shared by Dashboard, Containers and Compose.

use super::{containers::*, render::*, *};
use crate::{
    motion::Motion,
    network::ui::{self, Col},
    prefs::ui_text,
    ui as controls,
};
use rakit_core::{i18n::translate, theme::Theme};

const FILTER_LABELS: [&str; 3] = ["All", "Running", "Stopped"];

pub(super) const COLUMNS: [(&str, Col, bool); 5] = [
    ("Name", Col::Flex(1.), false),
    ("Status", Col::Fixed(88.), false),
    ("Ports", Col::Fixed(104.), false),
    ("Usage", Col::Fixed(80.), true),
    ("Actions", Col::Fixed(100.), true),
];

/// The open ⋯ menu: a project by name or a container by ID, where it was asked.
pub(super) struct RowMenu {
    project: bool,
    key: String,
    at: Point<Pixels>,
}

enum Row {
    Project {
        project: Project,
        running: usize,
        total: usize,
        folded: bool,
        /// Why Compose cannot run it; `None` inside means it can.
        checked: Option<Option<String>>,
    },
    Container {
        container: Box<Container>,
        ordinal: usize,
        stats: Option<Stats>,
        /// Whether it closes its project's branch; `None` outside Compose.
        last: Option<bool>,
    },
}

type MenuRun = Box<dyn Fn(&mut DockerView, &mut Window, &mut Context<DockerView>)>;

pub(super) fn tile(glyph: &'static str, color: u32, theme: Theme) -> Div {
    div()
        .size(px(32.))
        .flex_none()
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.panel))
        .flex()
        .items_center()
        .justify_center()
        .child(crate::icons::icon(glyph, 16., color))
}

/// The lines joining a container to its project.
pub(super) fn branch(last: bool, theme: Theme) -> Div {
    div()
        .relative()
        .flex_none()
        .w(px(30.))
        .h(px(58.))
        .child(
            div()
                .absolute()
                .left(px(10.))
                .top_0()
                .w(px(1.))
                .h(px(if last { 29. } else { 58. }))
                .bg(rgb(theme.control_border)),
        )
        .child(
            div()
                .absolute()
                .left(px(10.))
                .top(px(29.))
                .w(px(14.))
                .h(px(1.))
                .bg(rgb(theme.control_border)),
        )
}

impl DockerView {
    pub(super) fn compose_action(
        &mut self,
        verb: ComposeVerb,
        label: &'static str,
        project: &Project,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = tf("{0} {1}?", &[t(label), &project.name]);
        // An empty service means every service of the project.
        let action = Action::Compose(verb, project.clone(), String::new());
        self.request(action, title, label, window, cx);
    }

    pub(super) fn compose(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut toolbar = self
            .search_toolbar("Search Compose", theme, window, cx)
            .gap_x(px(6.));
        let query = self.query(cx);
        let Some(data) = &self.data else {
            return ui::page(theme);
        };
        let mut members: Vec<&Container> = data
            .containers
            .iter()
            .filter(|c| c.project.is_some())
            .collect();
        if members.is_empty() {
            return ui::page(theme).child(ui::empty(
                "docker-compose",
                t("No Compose projects"),
                Some(t("Containers started by Docker Compose appear here.").into()),
                theme,
            ));
        }
        let total = members.len();
        let stopped = members.iter().filter(|c| c.state == State::Stopped).count();
        for (index, (count, color)) in [
            (total, theme.accent),
            (total - stopped, theme.success),
            (stopped, theme.muted),
        ]
        .into_iter()
        .enumerate()
        {
            toolbar = toolbar.child(
                filter_pill(
                    ("compose-state", index),
                    (FILTER_LABELS[index], count),
                    (index != 0).then_some(color),
                    self.compose_filter == index,
                    theme,
                )
                .debug_selector(move || format!("docker-compose-filter-{index}"))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.compose_filter = index;
                    cx.notify();
                })),
            );
        }

        members.retain(|c| match self.compose_filter {
            1 => c.state != State::Stopped,
            2 => c.state == State::Stopped,
            _ => true,
        });
        members.retain(|c| {
            query.is_empty()
                || [
                    c.project.as_ref().map_or("", |p| p.name.as_str()),
                    &c.name,
                    &c.service,
                ]
                .iter()
                .any(|field| field.to_lowercase().contains(&query))
        });
        let project = |c: &&Container| c.project.as_ref().map(|p| p.name.clone());
        members.sort_by(|a, b| (project(a), &a.name).cmp(&(project(b), &b.name)));
        ui::page(theme)
            .child(toolbar)
            .child(self.tree_table(members, theme, cx))
            .children(self.row_menu(theme, cx))
    }

    /// Projects in the order their first container comes, the rest after them.
    fn tree(&self, containers: Vec<&Container>, searching: bool) -> Vec<Row> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let name = |c: &Container| c.project.as_ref().map(|p| p.name.clone());
        let mut groups: Vec<(Option<String>, Vec<&Container>)> = Vec::new();
        for c in containers {
            let key = name(c);
            match groups.iter_mut().find(|group| group.0 == key) {
                Some(group) => group.1.push(c),
                None => groups.push((key, vec![c])),
            }
        }
        groups.sort_by_key(|group| group.0.is_none());
        let mut rows = Vec::new();
        let mut ordinal = 0;
        for (key, shown) in groups {
            let grouped = key.is_some();
            if let Some(project) = shown[0].project.clone() {
                // Counts and Start/Stop cover the project, not just what is shown.
                let all = || {
                    data.containers
                        .iter()
                        .filter(|c| name(c).as_deref() == Some(project.name.as_str()))
                };
                let folded = !searching && self.collapsed_projects.contains(&project.name);
                rows.push(Row::Project {
                    running: all().filter(|c| c.state != State::Stopped).count(),
                    total: all().count(),
                    folded,
                    checked: data.projects.get(&project.name).cloned(),
                    project,
                });
                if folded {
                    continue;
                }
            }
            let count = shown.len();
            for (index, c) in shown.into_iter().enumerate() {
                rows.push(Row::Container {
                    container: Box::new(c.clone()),
                    ordinal,
                    stats: self.stats.get(&c.id).cloned(),
                    last: grouped.then_some(index + 1 == count),
                });
                ordinal += 1;
            }
        }
        rows
    }

    pub(super) fn tree_table(
        &self,
        containers: Vec<&Container>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let rows = self.tree(containers, !self.query(cx).is_empty());
        let body = if rows.is_empty() {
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
            let count = rows.len();
            let weak = cx.entity().downgrade();
            let idle = !self.busy();
            let remote = self.remote();
            let now = docker::now();
            let (arriving, unfolding) = (self.arriving(), self.unfolding());
            let turn = self.entered.2;
            uniform_list("docker-tree", count, move |range, _, _| {
                // Headings are numbered among themselves, for tests.
                let mut projects = rows[..range.start]
                    .iter()
                    .filter(|row| matches!(row, Row::Project { .. }))
                    .count();
                range
                    .map(|index| {
                        // Children of a project just unfolded arrive too.
                        let opened = matches!(&rows[index], Row::Container { container, .. }
                            if container.project.as_ref().map(|p| &p.name) == unfolding.as_ref());
                        let enter = arriving.or(opened.then_some(turn));
                        let row = match &rows[index] {
                            Row::Project {
                                project,
                                running,
                                total,
                                folded,
                                checked,
                            } => {
                                projects += 1;
                                project_row(
                                    projects - 1,
                                    project,
                                    (*running, *total, *folded, idle),
                                    checked.as_ref(),
                                    weak.clone(),
                                    theme,
                                )
                            }
                            Row::Container {
                                container,
                                ordinal,
                                stats,
                                last,
                            } => service_row(
                                *ordinal,
                                container,
                                stats.as_ref(),
                                (*last, idle, remote, now),
                                weak.clone(),
                                theme,
                            ),
                        };
                        arrive(row, enter, index)
                    })
                    .collect()
            })
            .size_full()
            .into_any_element()
        };
        ui::resource_table(&COLUMNS, body, theme)
    }

    pub(super) fn row_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Deferred> {
        let menu = self.menu.as_ref()?;
        let data = self.data.as_ref()?;
        let mut items: Vec<(&'static str, MenuRun)> = Vec::new();
        if menu.project {
            let members: Vec<&Container> = data
                .containers
                .iter()
                .filter(|c| c.project.as_ref().is_some_and(|p| p.name == menu.key))
                .collect();
            let project = members.first()?.project.clone()?;
            let sources: Vec<(String, String)> = members
                .iter()
                .map(|c| (c.id.clone(), c.name.clone()))
                .collect();
            let name = project.name.clone();
            let opened = name.clone();
            items.push((
                "Open project",
                Box::new(move |view, window, cx| view.open_project(opened.clone(), window, cx)),
            ));
            items.push((
                "Project logs",
                Box::new(move |view, window, cx| {
                    view.open_logs(name.clone(), sources.clone(), window, cx)
                }),
            ));
            if matches!(data.projects.get(&menu.key), Some(None)) && !self.busy() {
                let project = project.clone();
                items.push((
                    "Restart all",
                    Box::new(move |view, window, cx| {
                        view.compose_action(ComposeVerb::Restart, "Restart", &project, window, cx)
                    }),
                ));
            }
            items.push((
                "Copy directory",
                Box::new(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(project.directory.clone()))
                }),
            ));
        } else {
            let c = data.containers.iter().find(|c| c.id == menu.key)?;
            let source = (c.id.clone(), c.name.clone());
            let id = c.id.clone();
            items.push((
                "Details",
                Box::new(move |view, window, cx| view.open_container(id.clone(), window, cx)),
            ));
            let logs = source.clone();
            items.push((
                "Logs",
                Box::new(move |view, window, cx| {
                    // From a project page, its logs belong to the container's own.
                    if view.page.project.is_some() {
                        view.open_container(logs.0.clone(), window, cx);
                    }
                    view.open_logs(logs.1.clone(), vec![logs.clone()], window, cx)
                }),
            ));
            if c.state == State::Running {
                let shell = source.clone();
                items.push((
                    "Shell",
                    Box::new(move |view, _, cx| view.open_shell(&shell.0, &shell.1, cx)),
                ));
            }
            let inspect = source.clone();
            items.push((
                "Inspect",
                Box::new(move |view, _, cx| view.inspect(inspect.0.clone(), inspect.1.clone(), cx)),
            ));
            let change = match c.state {
                State::Running => Some((Verb::Pause, "Pause")),
                State::Stopped => Some((Verb::Remove, "Remove")),
                _ => None,
            };
            if let Some((verb, label)) = change.filter(|_| !self.busy()) {
                let target = source.clone();
                items.push((
                    label,
                    Box::new(move |view, window, cx| {
                        view.change(verb, label, &target.0, &target.1, window, cx)
                    }),
                ));
            }
            let id = c.id.clone();
            items.push((
                "Copy ID",
                Box::new(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))
                }),
            ));
        }
        let rows = items.into_iter().enumerate().map(|(index, (label, run))| {
            controls::menu_item(("row-menu", index), t(label), false, false, theme)
                .tab_index(0)
                .hover(move |item| item.bg(rgb(theme.raised)))
                .debug_selector(move || format!("docker-menu-{index}"))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.menu = None;
                    run(view, window, cx);
                    cx.notify();
                }))
        });
        let list = controls::menu(theme)
            .on_mouse_down_out(cx.listener(|view, _, _, cx| {
                view.menu = None;
                cx.notify();
            }))
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(menu.at)
                    .snap_to_window_with_margin(px(8.))
                    .child(list.pop_in("docker-row-menu")),
            )
            .with_priority(2),
        )
    }
}

fn open_menu(
    weak: WeakEntity<DockerView>,
    project: bool,
    key: String,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) {
    move |event, _, cx| {
        cx.stop_propagation();
        let at = event.position();
        let _ = weak.update(cx, |view, cx| {
            view.menu = Some(RowMenu {
                project,
                key: key.clone(),
                at,
            });
            cx.notify();
        });
    }
}

fn project_row(
    index: usize,
    project: &Project,
    (running, total, folded, idle): (usize, usize, bool, bool),
    checked: Option<&Option<String>>,
    weak: WeakEntity<DockerView>,
    theme: Theme,
) -> Stateful<Div> {
    let name = project.name.clone();
    let runnable = matches!(checked, Some(None));
    let problem = checked.and_then(Option::as_ref);
    let (verb, label, glyph, color) = if running == 0 {
        (ComposeVerb::Start, "Start", "docker-start", theme.success)
    } else {
        (ComposeVerb::Stop, "Stop", "docker-stop", theme.error)
    };
    let (target, view) = (project.clone(), weak.clone());
    let key = name.clone();
    let toggle = weak.clone();
    let (open, opened) = (weak.clone(), name.clone());
    ui::resource_row(("compose-project", index), theme)
        .debug_selector(move || format!("docker-project-{index}"))
        .h(px(58.))
        .tab_index(0)
        .aria_label(name.clone())
        .cursor_pointer()
        .child(
            ui::cell(Col::Flex(1.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    controls::icon_button(
                        ("project-fold", index),
                        if folded {
                            "chevron-right"
                        } else {
                            "chevron-down"
                        },
                        t(if folded { "Expand" } else { "Collapse" }),
                        theme,
                    )
                    .debug_selector(move || format!("docker-fold-{index}"))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let _ = toggle.update(cx, |view, cx| {
                            if view.collapsed_projects.remove(&key) {
                                view.unfolded = Some((key.clone(), std::time::Instant::now()));
                            } else {
                                view.collapsed_projects.insert(key.clone());
                            }
                            cx.notify();
                        });
                    }),
                )
                .child(tile("docker-compose", theme.secondary, theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(primary(name.clone(), theme))
                        .child(match problem {
                            Some(problem) => {
                                detail(translate(problem), theme).text_color(rgb(theme.warning))
                            }
                            None => detail(
                                tf(
                                    "Compose · {0} of {1} running",
                                    &[&running.to_string(), &total.to_string()],
                                ),
                                theme,
                            ),
                        }),
                ),
        )
        .child(
            ui::cell(COLUMNS[4].1)
                .pr(px(0.))
                .flex()
                .justify_end()
                .gap(px(4.))
                .child(controls::outlined(
                    ui::icon_button(
                        ("project-power", index),
                        glyph,
                        t(label),
                        idle && runnable,
                        Theme {
                            secondary: color,
                            ..theme
                        },
                        move |_, window, cx| {
                            cx.stop_propagation();
                            let _ = view.update(cx, |view, cx| {
                                view.compose_action(verb, label, &target, window, cx)
                            });
                        },
                    ),
                    theme,
                ))
                .child(controls::outlined(
                    ui::icon_button(
                        ("project-more", index),
                        "ellipsis",
                        t("More"),
                        true,
                        theme,
                        open_menu(weak, true, name),
                    )
                    .debug_selector(move || format!("docker-project-more-{index}")),
                    theme,
                )),
        )
        .on_click(move |_, window, cx| {
            let _ = open.update(cx, |view, cx| view.open_project(opened.clone(), window, cx));
        })
}

pub(super) fn service_row(
    index: usize,
    c: &Container,
    stats: Option<&Stats>,
    (last, idle, remote, now): (Option<bool>, bool, bool, i64),
    weak: WeakEntity<DockerView>,
    theme: Theme,
) -> Stateful<Div> {
    let (label, _, color) = state_label(c, theme);
    let status = match c.age(now) {
        Some(age) if c.state == State::Running && c.health != "unhealthy" => {
            tf("Up {0}", &[&duration(age)])
        }
        _ => t(label).to_owned(),
    };
    let (verb, verb_label, glyph) = DockerView::power(c.state);
    let tint = if c.state == State::Stopped || c.state == State::Paused {
        theme.success
    } else {
        theme.error
    };
    let button = |element: &'static str,
                  glyph: &'static str,
                  label: &'static str,
                  enabled: bool,
                  theme: Theme,
                  verb: Verb| {
        let (weak, id, name) = (weak.clone(), c.id.clone(), c.name.clone());
        controls::outlined(
            ui::icon_button(
                (element, index),
                glyph,
                t(label),
                enabled,
                theme,
                move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = weak.update(cx, |view, cx| {
                        view.change(verb, label, &id, &name, window, cx)
                    });
                },
            ),
            theme,
        )
    };
    let (open, id) = (weak.clone(), c.id.clone());
    ui::resource_row(("compose-service", index), theme)
        .h(px(58.))
        .tab_index(0)
        .cursor_pointer()
        .child(
            ui::cell(COLUMNS[0].1)
                .flex()
                .items_center()
                .gap(px(8.))
                .children(last.map(|last| branch(last, theme)))
                .child(tile("docker-container", color, theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(primary(c.name.clone(), theme).text_color(rgb(theme.accent)))
                        .child(detail(
                            if c.service.is_empty() {
                                image_name(&c.image).to_owned()
                            } else {
                                format!("{} · {}", c.service, image_name(&c.image))
                            },
                            theme,
                        )),
                ),
        )
        .child(
            ui::cell(COLUMNS[1].1)
                .flex()
                .items_center()
                .gap(px(6.))
                .child(dot(color))
                .child(div().truncate().child(status)),
        )
        .child(
            ui::cell(COLUMNS[2].1).text_size(ui_text(11.)).children(
                published(c)
                    .into_iter()
                    .take(2)
                    .enumerate()
                    .map(|(port_index, port)| {
                        port_chip(
                            ("compose-port", index * 100 + port_index),
                            port,
                            remote,
                            theme,
                        )
                    }),
            ),
        )
        .child(
            ui::cell(COLUMNS[3].1)
                .text_right()
                .child(stats.map_or_else(|| "—".into(), |s| memory(s.memory)))
                .children(stats.map(|s| detail(format!("CPU {}", percent(s.cpu)), theme))),
        )
        .child(
            ui::cell(COLUMNS[4].1)
                .pr(px(0.))
                .flex()
                .justify_end()
                .gap(px(4.))
                .child(button(
                    "service-restart",
                    "docker-restart",
                    "Restart",
                    idle && c.state != State::Stopped,
                    theme,
                    Verb::Restart,
                ))
                .child(button(
                    "service-power",
                    glyph,
                    verb_label,
                    idle,
                    Theme {
                        secondary: tint,
                        ..theme
                    },
                    verb,
                ))
                .child(controls::outlined(
                    ui::icon_button(
                        ("service-more", index),
                        "ellipsis",
                        t("More"),
                        true,
                        theme,
                        open_menu(weak.clone(), false, c.id.clone()),
                    )
                    .debug_selector(move || format!("docker-more-{index}")),
                    theme,
                )),
        )
        .on_click(move |_, window, cx| {
            let _ = open.update(cx, |view, cx| view.open_container(id.clone(), window, cx));
        })
}

/// A rounded filter with its count, as the list pages use.
pub(super) fn filter_pill(
    id: impl Into<ElementId>,
    (label, count): (&'static str, usize),
    color: Option<u32>,
    on: bool,
    theme: Theme,
) -> Stateful<Div> {
    controls::chip(id, format!("{}  {count}", t(label)), on, true, theme)
        .h(px(controls::CONTROL_HEIGHT))
        .rounded_full()
        .gap(px(6.))
        .when_some(color, |pill, color| {
            pill.flex_row_reverse().child(dot(color))
        })
}
