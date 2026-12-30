use super::*;

/// The lanes passing a month heading, so the graph has no gaps.
fn passing(row: &graph::Row, width: f32) -> impl IntoElement {
    let mut through: Vec<(usize, usize)> = row
        .edges
        .iter()
        .filter(|edge| !edge.parent)
        .map(|edge| (edge.from, edge.color))
        .collect();
    if row.incoming {
        through.push((row.lane, row.color));
    }
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            for &(lane, color) in &through {
                let x = px(lane as f32 * LANE + LANE);
                let mut path = PathBuilder::stroke(px(1.5));
                path.move_to(bounds.origin + point(x, px(0.)));
                path.line_to(bounds.origin + point(x, bounds.size.height));
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(LANES[color % 6]));
                }
            }
        },
    )
    .flex_none()
    .w(px(width))
    .h_full()
}

/// One row of the graph: passing lanes, the commit's dot and its parents.
fn lanes(row: graph::Row, width: f32, selected: bool, theme: Theme) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let at =
                |lane: usize, y: f32| bounds.origin + point(px(lane as f32 * LANE + LANE), px(y));
            let middle = ROW / 2.;
            let mut line = |from: Point<Pixels>, to: Point<Pixels>, color: usize| {
                let mut path = PathBuilder::stroke(px(1.5));
                path.move_to(from);
                path.line_to(to);
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgb(LANES[color % 6]));
                }
            };
            for edge in &row.edges {
                let from = if edge.parent { middle } else { 0. };
                line(at(edge.from, from), at(edge.to, ROW), edge.color);
            }
            if row.incoming {
                line(at(row.lane, 0.), at(row.lane, middle), row.color);
            }
            let dot = Bounds::new(
                at(row.lane, middle) - point(px(4.), px(4.)),
                size(px(8.), px(8.)),
            );
            window.paint_quad(quad(
                dot,
                px(4.),
                rgb(if selected {
                    LANES[row.color % 6]
                } else {
                    theme.surface
                }),
                px(1.8),
                rgb(LANES[row.color % 6]),
                BorderStyle::Solid,
            ));
        },
    )
    .flex_none()
    .w(px(width))
    .h(px(ROW))
}

impl GitPanel {
    /// Commits or stashes, grouped by month, with the graph when nothing filters them.
    pub(in crate::git) fn commit_rows(
        &self,
        page: &history::Page,
        stash: bool,
        graphed: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut graph = if graphed {
            graph::rows(
                &page
                    .commits
                    .iter()
                    .map(|commit| (commit.hash.as_str(), commit.parents.as_slice()))
                    .collect::<Vec<_>>(),
            )
        } else {
            Vec::new()
        }
        .into_iter();
        let widest = if graphed { page.commits.len() } else { 0 };
        let mut lanes_width: f32 = 0.;
        let graph_rows: Vec<_> = graph.by_ref().take(widest).collect();
        for row in &graph_rows {
            lanes_width = lanes_width.max((row.width as f32 * LANE + LANE).min(120.));
        }
        let mut graph_rows = graph_rows.into_iter().peekable();
        let mut rows = Vec::new();
        let mut month = String::new();
        for (index, commit) in page.commits.iter().enumerate() {
            let heading = date::heading(commit.timestamp);
            let starts_month = heading != month;
            if starts_month {
                month = heading.clone();
                rows.push(
                    div()
                        .flex_none()
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .mx(px(6.))
                        .pr(px(6.))
                        .map(|line| match graph_rows.peek() {
                            Some(next) => line.child(passing(next, lanes_width)),
                            None => line.pl(px(6.)),
                        })
                        .child(
                            div()
                                .text_size(ui_text(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.muted))
                                .child(heading.to_uppercase()),
                        )
                        .child(div().flex_1().h(px(1.)).bg(rgb(theme.line)))
                        .into_any_element(),
                );
            }
            let picked = Picked::from_commit(commit, stash);
            let selected = self.commit_selection.marked.contains(&commit.hash);
            // "On main: message" names the branch a stash came from.
            let base = stash
                .then(|| {
                    let rest = commit
                        .subject
                        .strip_prefix("WIP on ")
                        .or_else(|| commit.subject.strip_prefix("On "))?;
                    rest.split_once(':')
                })
                .flatten();
            let author = if base.is_some() {
                t("Based on").to_owned()
            } else {
                commit.author.clone()
            };
            let subject = base.map_or(commit.subject.as_str(), |(_, rest)| rest.trim_start());
            let subject = if subject.is_empty() {
                t("No commit message").to_owned()
            } else {
                subject.to_owned()
            };
            let visible_ref = commit
                .refs
                .iter()
                .find(|reference| reference.name != "HEAD")
                .or_else(|| commit.refs.first());
            let menu = picked.clone();
            let (kind, subject) = match conventional(&subject) {
                Some((kind, rest)) if base.is_none() => (Some(kind.to_owned()), rest.to_owned()),
                _ => (None, subject),
            };
            let hint: SharedString = format!(
                "{}\n{} · {}",
                commit.subject,
                commit.author,
                date::long(commit.timestamp)
            )
            .into();
            let meta =
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .h(px(16.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.secondary))
                    .child(avatar(&commit.author).size(px(15.)).text_size(ui_text(9.)))
                    .child(div().min_w_0().truncate().child(author))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .overflow_hidden()
                            .children(kind.map(|kind| kind_chip(kind, theme)))
                            .children(base.map(|(branch, _)| ref_badge(branch, "branch", theme)))
                            .children(visible_ref.map(|reference| {
                                ref_badge(&reference.name, &reference.kind, theme)
                            }))
                            .when(commit.refs.len() > 1, |refs| {
                                refs.child(
                                    div()
                                        .flex_none()
                                        .child(format!("+{}", commit.refs.len() - 1)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme.muted))
                            .child(date::day(commit.timestamp)),
                    );
            // Only the card is tinted, so the graph beside it stays whole.
            let card = ui::list_row(("commit-card", index), selected, theme)
                .flex_1()
                .min_w_0()
                .h(px(ROW - 4.))
                .px(px(8.))
                .flex_col()
                .items_stretch()
                .justify_center()
                .gap(px(3.))
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.heading))
                        .child(subject),
                )
                .child(meta);
            rows.push(
                div()
                    .id(("commit", index))
                    .flex_none()
                    .h(px(ROW))
                    .flex()
                    .items_center()
                    .mx(px(6.))
                    .tooltip(move |window, cx| ui::tooltip(hint.clone()).build(window, cx))
                    .map(|row| match graph_rows.next() {
                        Some(graph) => row.child(lanes(graph, lanes_width, selected, theme)),
                        None => row,
                    })
                    .child(card)
                    .on_click(cx.listener(move |panel, event: &ClickEvent, window, cx| {
                        panel.select_row(
                            Row::Commit(picked.clone()),
                            event.modifiers(),
                            None,
                            window,
                            cx,
                        );
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |panel, event: &MouseDownEvent, window, cx| {
                            panel.select_row(
                                Row::Commit(menu.clone()),
                                Modifiers::default(),
                                Some(event.position),
                                window,
                                cx,
                            );
                        }),
                    )
                    .row_in(
                        ElementId::Name(format!("commit-in-{}", commit.hash).into()),
                        index,
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(empty(
                if stash {
                    "No stashes yet."
                } else {
                    t("No commits yet.")
                },
                theme,
            ));
        }
        rows
    }
}
