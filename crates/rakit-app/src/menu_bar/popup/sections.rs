use super::*;

impl Popup {
    pub(super) fn section(
        &self,
        index: usize,
        theme: Theme,
        id: bool,
        cx: &mut Context<Self>,
    ) -> Div {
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

pub(super) fn workspaces(index: usize, data: &DataDir) -> Result<Rows, ()> {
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
