use super::*;

impl GitPanel {
    pub(in crate::git) fn branch_rows(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let shown = self.visible_branches(cx);
        let mut rows = Vec::new();
        let mut remote = None;
        for (index, branch) in shown.into_iter().enumerate() {
            if remote != Some(branch.remote) {
                remote = Some(branch.remote);
                let title = if branch.remote {
                    "Remotes"
                } else {
                    "Local branches"
                };
                rows.push(label(title.to_owned(), theme).into_any_element());
            }
            let selected = self.branch_selection.marked.contains(&branch.reference);
            let (open, menu) = (branch.clone(), branch.clone());
            rows.push(
                ui::list_row(("branch", index), selected, theme)
                    .gap(px(7.))
                    .px(px(12.))
                    .py(px(5.))
                    .min_h(px(32.))
                    .child(icon("git-branch", 14., theme.secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(branch.name.clone()),
                    )
                    .when(branch.current, |row| {
                        row.child(ref_badge("HEAD", "head", theme).flex_none())
                    })
                    .on_click(cx.listener(move |panel, event: &ClickEvent, window, cx| {
                        panel.select_row(
                            Row::Branch(open.clone()),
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
                                Row::Branch(menu.clone()),
                                Modifiers::default(),
                                Some(event.position),
                                window,
                                cx,
                            );
                        }),
                    )
                    .row_in(
                        ElementId::Name(format!("branch-in-{}", branch.reference).into()),
                        index,
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(empty(t("No matching branches"), theme));
        }
        rows
    }

    pub(in crate::git) fn pull_rows(
        &self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(Loaded::Pulls(_, pulls)) = &self.data else {
            return Vec::new();
        };
        let query = self.typed(cx).to_lowercase();
        pulls
            .iter()
            .filter(|pull| {
                format!("#{} {}", pull.number, pull.title)
                    .to_lowercase()
                    .contains(&query)
            })
            .enumerate()
            .map(|(index, pull)| {
                let number = pull.number;
                let author = pull
                    .author
                    .as_ref()
                    .map_or("—", |author| author.login.as_str());
                let state = if pull.is_draft {
                    t("Draft")
                } else {
                    match pull.state.as_str() {
                        "OPEN" => t("Open"),
                        "MERGED" => t("Merged"),
                        _ => t("Closed"),
                    }
                };
                let selected = self
                    .opened
                    .as_ref()
                    .is_some_and(|o| o.source == Source::Pull(number));

                ui::list_row(("pull", index), selected, theme)
                    .h(px(ROW))
                    .items_start()
                    .flex_col()
                    .justify_center()
                    .gap(px(2.))
                    .px(px(12.))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("#{number} {}", pull.title)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.secondary))
                            .child(format!("{author} · {state}")),
                    )
                    .on_click(cx.listener(move |panel, _, _, cx| panel.open_pull(number, cx)))
                    .row_in(("pull-in", number as usize), index)
                    .into_any_element()
            })
            .collect()
    }
}
