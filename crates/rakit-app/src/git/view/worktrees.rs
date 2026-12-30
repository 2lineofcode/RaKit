use super::*;

impl GitPanel {
    pub(crate) fn manage_worktrees(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.target.is_remote() || self.target.cwd().is_none() {
            return;
        }
        self.action_focus.focus(window, cx);
        self.ask = Some((Ask::Worktrees(Vec::new()), t("Worktree Manager")));
        self.read(
            cx,
            |repo, stop| {
                let git::Repository::Local(cwd) = repo else {
                    return Err("Select a local repository.".into());
                };
                git::branches::worktrees(cwd, stop)
            },
            |panel, rows, _| {
                if let Some((Ask::Worktrees(list), _)) = &mut panel.ask {
                    *list = rows;
                }
            },
        );
    }

    pub(super) fn worktree_row(
        &self,
        index: usize,
        row: &git::branches::Worktree,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let label = row
            .branch
            .as_deref()
            .unwrap_or_else(|| if row.bare { "Bare" } else { t("Detached HEAD") });
        let path = row.path.clone();
        let mut item = ui::list_row(("worktree", index), row.current, theme)
            .tooltip(move |window, cx| ui::tooltip(path.clone()).build(window, cx))
            .cursor_default()
            .p(px(8.))
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().truncate().child(label.to_owned()))
                    .child(
                        div()
                            .text_color(rgb(theme.secondary))
                            .truncate()
                            .child(row.path.clone()),
                    ),
            );
        for (show, label) in [
            (row.main, t("Main")),
            (row.current, t("Current")),
            (row.locked, t("Locked")),
            (row.missing, t("Missing")),
        ] {
            if show {
                item = item.child(ui::badge(label.into(), None, theme));
            }
        }
        if !row.current && !row.missing && !row.bare {
            let open = row.clone();
            item = item.child(
                ui::dialog_button(
                    ("open-worktree", index),
                    t("Open"),
                    ui::Kind::Plain,
                    !self.loading && !self.busy,
                    theme,
                )
                .debug_selector(move || format!("open-worktree-{index}"))
                .when(!self.loading && !self.busy, |button| {
                    button.on_click(cx.listener(move |panel, _, _, cx| {
                        let open = open.clone();
                        panel.read(
                            cx,
                            move |repo, stop| {
                                let git::Repository::Local(cwd) = repo else {
                                    return Err("Select a local repository.".into());
                                };
                                open.checked_path(cwd, stop)
                            },
                            |panel, path, cx| {
                                if matches!(panel.ask, Some((Ask::Worktrees(_), _))) {
                                    cx.emit(super::super::Event::Worktree(path, None));
                                }
                            },
                        );
                    }))
                }),
            );
        }
        if row.removable() {
            let remove = row.clone();
            item = item.child(
                ui::dialog_button(
                    ("remove-worktree", index),
                    t("Remove"),
                    ui::Kind::Danger,
                    !self.loading && !self.busy,
                    theme,
                )
                .debug_selector(move || format!("remove-worktree-{index}"))
                .when(!self.loading && !self.busy, |button| {
                    button.on_click(cx.listener(move |panel, _, window, cx| {
                        let remove = remove.clone();
                        let detail = format!(
                            "{}\n\n{}",
                            remove.path,
                            t("The checkout directory will be deleted. The branch will be kept.")
                        );
                        panel.confirm(t("Remove worktree?"), &detail, window, cx, move |_, cx| {
                            cx.emit(super::super::Event::RemoveWorktree(remove))
                        });
                    }))
                }),
            );
        }
        item
    }

    pub(super) fn ask_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.busy && self.target.cwd().is_some() && !self.target.is_remote() {
            self.error = None;
            self.prompt_for(
                Ask::Worktree,
                t("New worktree branch from HEAD"),
                "",
                window,
                cx,
            );
        }
    }
}
