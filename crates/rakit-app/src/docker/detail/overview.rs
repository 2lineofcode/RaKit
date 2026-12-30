use super::*;

const HIDDEN: &str = "••••••••";
impl DockerView {
    pub(super) fn overview(&self, c: &Container, theme: Theme, cx: &mut Context<Self>) -> Div {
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
