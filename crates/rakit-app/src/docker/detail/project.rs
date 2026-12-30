use super::*;

const PROJECT_TABS: [&str; 4] = ["Structure", "Services", "Compose file", "Logs"];
impl DockerView {
    /// The project whose page shows, with its containers, while it has any.
    pub(in crate::docker) fn opened_project(&self) -> Option<(Project, Vec<&Container>)> {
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

    pub(in crate::docker) fn open_project(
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
            self.clear_overlay();
            self.page.section = index;
            if index == 2 {
                let at = self.page.file.as_ref().map_or(0, |(at, _)| *at);
                self.read_file(at, cx);
            }
            cx.notify();
        }
    }

    pub(in crate::docker) fn project_page(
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
}
