use super::*;

const CONTAINER_TABS: [&str; 2] = ["Overview", "Logs"];

impl DockerView {
    /// The container whose page shows, while it still exists.
    pub(in crate::docker) fn opened(&self) -> Option<&Container> {
        let id = self.selected.as_ref()?;
        self.data.as_ref()?.containers.iter().find(|c| &c.id == id)
    }

    pub(in crate::docker) fn open_container(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_container();
        self.selected = Some(id.clone());
        self.read_detail(id, cx);
        self.focus.focus(window, cx);
        self.sample(cx);
        cx.notify();
    }

    pub(in crate::docker) fn close_container(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_container();
        self.sample(cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(in crate::docker) fn clear_container(&mut self) {
        self.clear_overlay();
        self.selected = None;
        self.page.job = None;
        self.page.detail = None;
        self.page.revealed.clear();
        self.page.reveal_all = false;
    }

    fn pick_container_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index == 1 {
            let Some(source) = self.opened().map(|c| (c.id.clone(), c.name.clone())) else {
                return;
            };
            self.open_logs(source.1.clone(), vec![source], window, cx);
        } else {
            self.clear_overlay();
            self.sample(cx);
            cx.notify();
        }
    }

    fn read_detail(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(docker) = self.docker.clone() else {
            return;
        };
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

    pub(in crate::docker) fn container_page(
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
}
