//! One Compose project and one container, each with its own tabs.

use super::{compose::*, containers::*, render::*, *};
use crate::motion::Motion as _;
use crate::{
    git::date,
    network::ui,
    prefs::{Prefs, ui_text},
    ui as controls,
};
use gpui_kit::component::input::EditorState;
use rakit_core::{docker::Detail, theme::Theme};

/// The services a compose file declares, each with its line.
pub(super) type Outline = Vec<(SharedString, u32)>;

/// What the tabs of the open page have read.
#[derive(Default)]
pub(super) struct Page {
    /// The project page's name; a container page may be open on top of it.
    pub project: Option<String>,
    /// The tab other than Logs, which is the log overlay itself.
    pub section: usize,
    /// Environment and command of the open container, never kept past its page.
    pub detail: Option<(String, Result<Detail, String>)>,
    pub revealed: HashSet<usize>,
    pub reveal_all: bool,
    /// Which compose file, and its text.
    pub file: Option<(usize, Result<SharedString, String>)>,
    /// The editor showing that text, with the services it declares.
    pub editor: Option<(Entity<EditorState>, Outline)>,
    /// Services tab filter: all, running or stopped.
    pub show: usize,
    /// Structure tab: its search field and the card under the pointer.
    pub find: Option<(Entity<InputState>, Subscription)>,
    pub hover: Option<String>,
    pub job: Option<ScanJob<()>>,
}

const PROJECT_TABS: [&str; 4] = ["Structure", "Services", "Compose file", "Logs"];
const CONTAINER_TABS: [&str; 2] = ["Overview", "Logs"];
const HIDDEN: &str = "••••••••";

/// The tabs of a page, with what acts on the open tab at their right.
fn tab_bar(
    (id, labels): (&'static str, &[&'static str]),
    active: usize,
    trailing: Option<Div>,
    slide: &mut controls::Slide,
    theme: Theme,
    cx: &mut Context<DockerView>,
    pick: fn(&mut DockerView, usize, &mut Window, &mut Context<DockerView>),
) -> Div {
    let tabs = labels
        .iter()
        .enumerate()
        .map(|(index, &label)| {
            div()
                .id((id, index))
                .debug_selector(move || format!("{id}-{index}"))
                .tab_index(0)
                .px(px(10.))
                .py(px(8.))
                .cursor_pointer()
                // The sliding bar draws the selection under this space.
                .border_b_2()
                .border_color(transparent_black())
                .text_color(rgb(if index == active {
                    theme.heading
                } else {
                    theme.secondary
                }))
                .when(index == active, |tab| tab.font_weight(FontWeight::SEMIBOLD))
                .hover(move |tab| tab.text_color(rgb(theme.heading)))
                .child(t(label))
                .on_click(cx.listener(move |view, _, window, cx| pick(view, index, window, cx)))
        })
        .collect();
    div()
        .flex_none()
        .mx(px(ui::PAGE))
        .flex()
        .flex_wrap()
        .items_end()
        .gap(px(4.))
        .border_b_1()
        .border_color(rgb(theme.line))
        .relative()
        .children(controls::sliding_underline(slide, active, tabs, theme))
        .children(trailing.map(|trailing| trailing.ml_auto().pb(px(5.))))
}

/// The home directory written short, so the end of a path stays in view.
fn short_path(path: &str) -> String {
    std::env::var("HOME")
        .ok()
        .filter(|home| !home.is_empty())
        .and_then(|home| {
            let rest = path.strip_prefix(&home)?;
            rest.starts_with('/').then(|| format!("~{rest}"))
        })
        .unwrap_or_else(|| path.to_owned())
}

impl DockerView {
    /// The project whose page shows, with its containers, while it has any.
    pub(super) fn opened_project(&self) -> Option<(Project, Vec<&Container>)> {
        let name = self.page.project.as_ref()?;
        let members: Vec<&Container> = self
            .data
            .as_ref()?
            .containers
            .iter()
            .filter(|c| c.project.as_ref().is_some_and(|p| &p.name == name))
            .collect();
        Some((members.first()?.project.clone()?, members))
    }

    pub(super) fn open_project(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.leave_page();
        self.page.project = Some(name);
        self.focus.focus(window, cx);
        self.sample(cx);
        cx.notify();
    }

    /// Drops what a page read, secrets included.
    pub(super) fn leave_page(&mut self) {
        self.page = Page::default();
        self.selected = None;
        self.overlay = Overlay::None;
    }

    /// The path back, such as Compose › shop › web-1, while a page is open.
    pub(super) fn crumbs(&self, theme: Theme, cx: &mut Context<Self>) -> Option<Div> {
        let (project, leaf) = match (self.opened(), self.opened_project()) {
            (Some(c), _) => (c.project.as_ref().map(|p| p.name.clone()), c.name.clone()),
            (None, Some((project, _))) => (None, project.name),
            (None, None) => return None,
        };
        let title = |text: String| {
            div()
                .text_size(ui_text(18.))
                .line_height(ui_text(24.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(text)
        };
        let link = |id: &'static str, text: String| {
            title(text)
                .id(id)
                .debug_selector(move || id.into())
                .tab_index(0)
                .flex_none()
                .cursor_pointer()
                .text_color(rgb(theme.accent))
                .hover(|link| link.underline())
        };
        let separator = || crate::icons::icon("chevron-right", 14., theme.muted);
        let mut bar = div().flex().items_center().min_w_0().gap(px(8.)).child(
            link("crumb-root", t(TABS[self.tab as usize].2).into()).on_click(cx.listener(
                |view, _, window, cx| {
                    view.leave_page();
                    view.focus.focus(window, cx);
                    cx.notify();
                },
            )),
        );
        if let Some(name) = project {
            bar = bar
                .child(separator())
                .child(link("crumb-project", name.clone()).on_click(cx.listener(
                    move |view, _, window, cx| view.open_project(name.clone(), window, cx),
                )));
        }
        Some(
            bar.child(separator()).child(
                title(leaf)
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(theme.heading)),
            ),
        )
    }

    fn pick_project_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index == 3 {
            let Some((project, members)) = self.opened_project() else {
                return;
            };
            let sources = members
                .iter()
                .map(|c| (c.id.clone(), c.service.clone()))
                .collect();
            self.open_logs(project.name, sources, window, cx);
        } else {
            self.overlay = Overlay::None;
            self.page.section = index;
            if index == 2 {
                let at = self.page.file.as_ref().map_or(0, |(at, _)| *at);
                self.read_file(at, cx);
            }
            cx.notify();
        }
    }

    pub(super) fn project_page(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let logs = matches!(self.overlay, Overlay::Logs(_));
        let Some((project, members)) = self.opened_project() else {
            return ui::page(theme);
        };
        let running = members.iter().filter(|c| c.state != State::Stopped).count();
        let (status, color) = if running == 0 {
            (t("Stopped").to_owned(), theme.muted)
        } else if running == members.len() {
            (t("Running").to_owned(), theme.success)
        } else {
            let counts = [running.to_string(), members.len().to_string()];
            (
                tf("{0}/{1} running", &[&counts[0], &counts[1]]),
                theme.warning,
            )
        };
        let mut networks: Vec<&str> = members
            .iter()
            .flat_map(|c| c.networks.iter().map(String::as_str))
            .collect();
        networks.sort_unstable();
        networks.dedup();
        let network = match networks.as_slice() {
            [] => "—".to_owned(),
            [one] => (*one).to_owned(),
            [first, rest @ ..] => format!("{first} +{}", rest.len()),
        };
        let created = members.iter().map(|c| c.created).min().unwrap_or_default();
        let services: HashSet<&str> = members.iter().map(|c| c.service.as_str()).collect();
        let checked = self
            .data
            .as_ref()
            .and_then(|d| d.projects.get(&project.name));
        let problem = checked.cloned().flatten();
        let runnable = matches!(checked, Some(None)) && !self.busy();
        let services = services.len();
        let members: Vec<Container> = members.into_iter().cloned().collect();

        let button = |id: &'static str,
                      glyph: &'static str,
                      label: &'static str,
                      enabled: bool,
                      verb: ComposeVerb,
                      cx: &mut Context<Self>| {
            let project = project.clone();
            controls::outlined(
                ui::text_button(
                    id,
                    Some(glyph),
                    t(label),
                    enabled,
                    theme,
                    cx.listener(move |view, _, window, cx| {
                        view.compose_action(verb, label, &project, window, cx)
                    }),
                ),
                theme,
            )
        };
        let meta = [
            tf("{0} services", &[&services.to_string()]),
            network,
            tf(
                "Created {0} ago",
                &[&duration((docker::now() - created).max(0))],
            ),
            short_path(project.files.first().map_or("—", String::as_str)),
        ]
        .join("  ·  ");
        let header = ui::results_toolbar()
            .pt(px(12.))
            .gap_x(px(10.))
            .flex_nowrap()
            .child(tile("docker-compose", theme.accent, theme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(primary(project.name.clone(), theme).text_size(ui_text(16.)))
                            .child(dot(color))
                            .child(div().text_color(rgb(theme.secondary)).child(status)),
                    )
                    .child(detail(meta, theme)),
            )
            .child(if running == 0 {
                button(
                    "p-start",
                    "docker-start",
                    "Start",
                    runnable,
                    ComposeVerb::Start,
                    cx,
                )
            } else {
                button(
                    "p-stop",
                    "docker-stop",
                    "Stop",
                    runnable,
                    ComposeVerb::Stop,
                    cx,
                )
            })
            .child(button(
                "p-restart",
                "docker-restart",
                "Restart",
                runnable && running > 0,
                ComposeVerb::Restart,
                cx,
            ));
        let active = if logs { 3 } else { self.page.section };
        let pills = (active == 1).then(|| {
            div().flex().gap(px(6.)).children(
                [
                    ("All", members.len(), None),
                    ("Running", running, Some(theme.success)),
                    ("Stopped", members.len() - running, Some(theme.muted)),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (label, count, color))| {
                    filter_pill(
                        ("project-show", index),
                        (label, count),
                        color,
                        self.page.show == index,
                        theme,
                    )
                    .debug_selector(move || format!("project-show-{index}"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.page.show = index;
                        cx.notify();
                    }))
                }),
            )
        });
        let body = match active {
            3 => self.logs_page(true, theme, window, cx),
            1 => self.services_tab(&members, theme, cx),
            2 => self.file_tab(&project, theme, window, cx),
            _ => self.structure(&members, theme, window, cx),
        };
        ui::page(theme)
            .gap(px(10.))
            .child(header)
            .children(problem.map(|problem| {
                div()
                    .mx(px(ui::PAGE))
                    .text_color(rgb(theme.warning))
                    .child(rakit_core::i18n::translate(&problem))
            }))
            .child(tab_bar(
                ("project-tab", &PROJECT_TABS),
                active,
                pills,
                &mut self.project_tabs,
                theme,
                cx,
                Self::pick_project_tab,
            ))
            // A column, so a table inside gets the height that is left.
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(body)
                    .fade_up(("docker-section", active)),
            )
            .children(self.row_menu(theme, cx))
    }

    fn services_tab(&self, members: &[Container], theme: Theme, cx: &mut Context<Self>) -> Div {
        let rows: Vec<(Container, Option<Stats>)> = members
            .iter()
            .filter(|c| match self.page.show {
                1 => c.state != State::Stopped,
                2 => c.state == State::Stopped,
                _ => true,
            })
            .map(|c| (c.clone(), self.stats.get(&c.id).cloned()))
            .collect();
        if rows.is_empty() {
            return ui::page(theme).child(ui::empty(
                "docker-container",
                t("No matching containers"),
                None,
                theme,
            ));
        }
        let weak = cx.entity().downgrade();
        let (idle, remote, now) = (!self.busy(), self.remote(), docker::now());
        let arriving = self.arriving();
        let body = uniform_list("docker-services", rows.len(), move |range, _, _| {
            range
                .map(|index| {
                    let (c, stats) = &rows[index];
                    let row = service_row(
                        index,
                        c,
                        stats.as_ref(),
                        (None, idle, remote, now),
                        weak.clone(),
                        theme,
                    );
                    arrive(row, arriving, index)
                })
                .collect()
        })
        .size_full();
        ui::resource_table(&COLUMNS, body, theme)
    }

    fn pick_container_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index == 1 {
            let Some(source) = self.opened().map(|c| (c.id.clone(), c.name.clone())) else {
                return;
            };
            self.open_logs(source.1.clone(), vec![source], window, cx);
        } else {
            self.overlay = Overlay::None;
            self.sample(cx);
            cx.notify();
        }
    }

    pub(super) fn read_detail(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(docker) = self.docker.clone() else {
            return;
        };
        self.page.detail = None;
        self.page.revealed.clear();
        self.page.reveal_all = false;
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.page.job = Some(job);
        let task = cx.background_spawn({
            let (id, cancel) = (id.clone(), cancel.clone());
            async move {
                let _finished = finished;
                docker.detail(&id, &cancel)
            }
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                view.page.job = None;
                view.page.detail = Some((id, result.map_err(|error| describe(&error))));
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn container_page(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(c) = self.opened().cloned() else {
            return ui::page(theme);
        };
        let (id, name) = (c.id.clone(), c.name.clone());
        let idle = !self.busy();
        let (label, _, color) = state_label(&c, theme);
        let logs = matches!(self.overlay, Overlay::Logs(_));

        let change = |element: &'static str,
                      glyph: &'static str,
                      label: &'static str,
                      verb: Verb,
                      cx: &mut Context<Self>| {
            let (id, name) = (id.clone(), name.clone());
            controls::outlined(
                ui::icon_button(
                    element,
                    glyph,
                    t(label),
                    idle,
                    theme,
                    cx.listener(move |view, _, window, cx| {
                        view.change(verb, label, &id, &name, window, cx);
                    }),
                )
                .debug_selector(move || element.into()),
                theme,
            )
        };
        let (verb, verb_label, glyph) = Self::power(c.state);
        let mut actions = div()
            .flex()
            .gap(px(6.))
            .child(change("c-power", glyph, verb_label, verb, cx));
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
        let inspect = (id.clone(), name.clone());
        actions = actions
            .child(controls::outlined(
                ui::icon_button(
                    "c-shell",
                    "docker-shell",
                    t("Terminal"),
                    c.state == State::Running,
                    theme,
                    cx.listener(move |view, _, _, cx| view.open_shell(&shell.0, &shell.1, cx)),
                )
                .debug_selector(|| "c-shell".into()),
                theme,
            ))
            .child(controls::outlined(
                ui::icon_button(
                    "c-inspect",
                    "info",
                    t("Inspect"),
                    self.inspecting.is_none(),
                    theme,
                    cx.listener(move |view, _, _, cx| {
                        view.inspect(inspect.0.clone(), inspect.1.clone(), cx);
                    }),
                )
                .debug_selector(|| "c-inspect".into()),
                theme,
            ));
        if c.state == State::Stopped {
            actions = actions.child(change("c-remove", "trash", "Remove", Verb::Remove, cx));
        }

        let copy = c.id.clone();
        let separator = || div().text_color(rgb(theme.muted)).child("·");
        let mut meta = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .min_w_0()
            .text_size(ui_text(11.))
            .text_color(rgb(theme.secondary))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(image_name(&c.image).to_owned()),
            )
            .child(separator())
            .child(div().flex_none().child(c.short_id().to_owned()))
            .child(
                ui::icon_button(
                    "c-copy",
                    "copy",
                    t("Copy ID"),
                    true,
                    theme,
                    move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone())),
                )
                .size(px(18.)),
            );
        if let Some(project) = &c.project {
            let name = project.name.clone();
            meta = meta.child(separator()).child(
                div()
                    .id("c-project")
                    .tab_index(0)
                    .flex_none()
                    .cursor_pointer()
                    .text_color(rgb(theme.accent))
                    .hover(|link| link.underline())
                    .child(tf("Compose {0}", &[&project.name]))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_project(name.clone(), window, cx)
                    })),
            );
        }
        let header = ui::results_toolbar()
            .pt(px(12.))
            .gap_x(px(10.))
            .flex_nowrap()
            .child(tile("docker-container", color, theme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(primary(c.name.clone(), theme).text_size(ui_text(16.)))
                            .child(dot(color))
                            .child(div().text_color(rgb(theme.secondary)).child(t(label))),
                    )
                    .child(meta),
            );
        let body = if logs {
            self.logs_page(true, theme, window, cx)
        } else {
            self.overview(&c, theme, cx)
        };
        ui::page(theme)
            .gap(px(10.))
            .child(header)
            .child(tab_bar(
                ("container-tab", &CONTAINER_TABS),
                usize::from(logs),
                Some(actions),
                &mut self.container_tabs,
                theme,
                cx,
                Self::pick_container_tab,
            ))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(body)
                    .fade_up(("docker-section", usize::from(logs))),
            )
    }

    fn overview(&self, c: &Container, theme: Theme, cx: &mut Context<Self>) -> Div {
        let font: SharedString = Prefs::get(cx).terminal_font(cx).into();
        let mono = |value: String| div().font_family(font.clone()).child(value);
        let property = |label: &'static str, value: AnyElement| {
            div()
                .flex_none()
                .flex()
                .gap(px(12.))
                .py(px(5.))
                .child(
                    div()
                        .flex_none()
                        .w(px(110.))
                        .text_color(rgb(theme.secondary))
                        .when(!label.is_empty(), |name| name.child(t(label))),
                )
                .child(div().flex_1().min_w_0().child(value))
        };
        let list = |values: Vec<String>| {
            div()
                .children(values.into_iter().map(mono))
                .into_any_element()
        };
        let text = |value: String| mono(value).into_any_element();
        let read = self
            .page
            .detail
            .as_ref()
            .filter(|(id, _)| id == &c.id)
            .map(|(_, result)| result);
        // The command is index 0 and variables follow, so one set tracks both.
        let secret = |index: usize, key: Option<&str>, value: &str, cx: &mut Context<Self>| {
            let copy = value.to_owned();
            let visible = self.page.reveal_all != self.page.revealed.contains(&index);
            let shown = if visible { value } else { HIDDEN };
            let line = match key {
                Some(key) => format!("{key}={shown}"),
                None => shown.to_owned(),
            };
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(
                    mono(line)
                        .id(("secret", index))
                        .debug_selector(move || format!("docker-secret-{index}"))
                        .min_w_0()
                        .cursor_pointer()
                        .hover(move |line| line.text_color(rgb(theme.heading)))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if !view.page.revealed.remove(&index) {
                                view.page.revealed.insert(index);
                            }
                            cx.notify();
                        })),
                )
                .when(visible, |row| {
                    row.child(
                        ui::icon_button(
                            ("secret-copy", index),
                            "copy",
                            t("Copy value"),
                            true,
                            theme,
                            move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                            },
                        )
                        .size(px(18.)),
                    )
                })
                .into_any_element()
        };

        let mut rows = div()
            .id("docker-overview")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .px(px(ui::PAGE))
            .pb(px(16.));
        if c.state != State::Stopped {
            let stats = self.stats.get(&c.id);
            let usage = stats.map_or_else(
                || "—".into(),
                |s| format!("CPU {}  ·  {}", percent(s.cpu), memory(s.memory)),
            );
            let uptime = c.age(docker::now()).map_or_else(|| "—".into(), duration);
            rows = rows
                .child(property("Usage", text(usage)))
                .child(property("Uptime", text(uptime)));
        }
        rows = rows.child(property("Image", text(c.image.clone())));
        if let Some(Ok(read)) = read {
            rows = rows.child(property("Command", secret(0, None, &read.command, cx)));
        }
        rows = rows.child(property("Created", text(date::long(c.created))));
        if c.state == State::Stopped {
            if let Some(finished) = c.finished {
                rows = rows.child(property("Finished", text(date::long(finished))));
            }
            rows = rows.child(property("Exit code", text(c.exit_code.to_string())));
        } else if let Some(started) = c.started {
            rows = rows.child(property("Started", text(date::long(started))));
        }
        if !c.health.is_empty() {
            rows = rows.child(property("Health", text(c.health.clone())));
        }
        if let Some(project) = &c.project {
            rows = rows
                .child(property("Service", text(c.service.clone())))
                .child(property("Directory", text(short_path(&project.directory))));
        }
        let ports = published(c);
        if !ports.is_empty() {
            let remote = self.remote();
            rows = rows.child(property(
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
            rows = rows.child(property("Networks", list(c.networks.clone())));
        }
        match read {
            None => rows = rows.child(ui::loading(t("Loading…"), theme)),
            Some(Err(error)) => {
                rows = rows.child(div().text_color(rgb(theme.warning)).child(error.clone()))
            }
            Some(Ok(read)) => {
                if !read.mounts.is_empty() {
                    let mounts = read.mounts.iter().map(|mount| {
                        let only = if mount.writable {
                            String::new()
                        } else {
                            format!(" ({})", t("read only"))
                        };
                        let source = short_path(&mount.source);
                        format!("{source} → {}{only}", mount.target)
                    });
                    rows = rows.child(property("Mounts", list(mounts.collect())));
                }
                if !read.working_dir.is_empty() {
                    rows = rows.child(property("Working dir", text(read.working_dir.clone())));
                }
                if !read.user.is_empty() {
                    rows = rows.child(property("User", text(read.user.clone())));
                }
                let all = read
                    .env
                    .iter()
                    .map(|(key, value)| format!("{key}={value}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let head = div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(detail(
                        tf("{0} variables", &[&read.env.len().to_string()]),
                        theme,
                    ))
                    .child(
                        ui::text_button(
                            "reveal-all",
                            None,
                            t(if self.page.reveal_all {
                                "Hide values"
                            } else {
                                "Show values"
                            }),
                            true,
                            theme,
                            cx.listener(|view, _, _, cx| {
                                view.page.reveal_all = !view.page.reveal_all;
                                view.page.revealed.clear();
                                cx.notify();
                            }),
                        )
                        .debug_selector(|| "docker-reveal-all".into()),
                    )
                    .child(ui::text_button(
                        "env-copy",
                        Some("copy"),
                        t("Copy all"),
                        !read.env.is_empty(),
                        theme,
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(all.clone()))
                        },
                    ));
                let mut env = div().flex().flex_col().gap(px(3.)).child(head);
                for (index, (key, value)) in read.env.iter().enumerate() {
                    env = env.child(secret(index + 1, Some(key), value, cx));
                }
                let note = t("Click a value to show it. Values are never saved.");
                rows = rows
                    .child(property("Environment", env.into_any_element()))
                    .child(property("", detail(note.into(), theme).into_any_element()));
            }
        }
        div().size_full().child(rows)
    }
}
