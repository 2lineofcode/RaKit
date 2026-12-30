use super::*;

impl GitPanel {
    pub(super) fn header(&self, width: Pixels, theme: Theme, cx: &mut Context<Self>) -> Div {
        let remote = self.target.is_remote();
        let cwd = self.target.cwd().unwrap_or_default();
        let location = if remote && cwd.is_empty() {
            "SSH".into()
        } else if remote {
            format!("SSH · {cwd}")
        } else {
            format!("Local · {}", short_path(cwd))
        };
        div()
            .flex_none()
            .h(px(44.))
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(14.))
            .pr(px(8.))
            .child(
                div()
                    .text_size(ui_text(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.heading))
                    .child(t("Git")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .child(location),
            )
            .when(!remote || !self.branch.is_empty(), |header| {
                header.child(
                    div()
                        .max_w(width * 0.3)
                        .min_w_0()
                        .h(px(ui::COMPACT_HEIGHT))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .px(px(9.))
                        .rounded_full()
                        .bg(rgb(theme.accent_soft))
                        .text_size(ui_text(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.heading))
                        .child(icon("git-branch", 13., theme.accent))
                        .child(div().min_w_0().truncate().child(self.branch.clone())),
                )
            })
            .child(
                icon_button("git-close", "x", t("Close"), theme)
                    .on_click(cx.listener(|panel, _, _, cx| panel.close(cx))),
            )
    }
    pub(super) fn toolbars(
        &mut self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (Div, Option<Div>, Option<Div>) {
        let branches = self.tab == Tab::Branches;
        let segments = Tab::ALL
            .into_iter()
            .enumerate()
            .map(|(index, (tab, label))| {
                ui::segment(("git-tab", index), t(label), self.tab == tab, theme).on_click(
                    cx.listener(move |panel, _, window, cx| {
                        panel.focus.focus(window, cx);
                        panel.select_tab(tab, window, cx);
                    }),
                )
            })
            .collect();
        let selected = self.tab.index();
        let tabs = ui::sliding_segments(&mut self.tab_slide, selected, segments, theme);
        let tree = self.tree;
        let toggle = |id: &'static str, glyph, label, on: bool| {
            small_button(id, glyph, label, theme)
                .when(on, |button| button.bg(rgb(theme.accent_soft)))
        };
        let changes = self.tab == Tab::Changes;
        let search_label = match self.tab {
            Tab::Stashes => "Search stashes",
            Tab::Branches => t("Search branches"),
            Tab::Pulls => t("Search pull requests"),
            _ => t("Search Git history"),
        };
        let filter = match self.tab {
            Tab::Pulls => Some(&self.pull_filter),
            _ => None,
        };
        let refresh = small_button("git-refresh", "refresh", t("Refresh"), theme)
            .when(self.busy || self.loading, |button| button.opacity(0.5))
            .on_click(cx.listener(|panel, _, _, cx| {
                if !panel.busy && !panel.loading {
                    panel.refresh(cx);
                }
            }));
        let views = changes.then(|| {
            div()
                .flex()
                .gap(px(6.))
                .child(
                    toggle("view-tree", "list-tree", t("View as tree"), tree).on_click(
                        cx.listener(|panel, _, _, cx| {
                            panel.tree = true;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    toggle("view-list", "list", t("View as list"), !tree).on_click(cx.listener(
                        |panel, _, _, cx| {
                            panel.tree = false;
                            cx.notify();
                        },
                    )),
                )
        });
        let toolbar = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .p(px(8.))
            .children(filter.map(|filter| {
                filter.update(cx, |filter, _| filter.disabled = self.busy);
                filter.clone()
            }))
            .child(div().flex_1().min_w_0().child(ui::text_field(
                &self.search,
                search_label,
                Some("search"),
                Vec::new(),
                window,
                cx,
                theme,
            )))
            .when(
                matches!(self.tab, Tab::History | Tab::Stashes) && !self.typed(cx).is_empty(),
                |bar| {
                    bar.child(
                        small_button("git-clear-search", "x", t("Clear history search"), theme)
                            .on_click(cx.listener(|panel, _, window, cx| {
                                panel.search.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                    input.focus(window, cx);
                                });
                                panel.search_now(cx);
                            })),
                    )
                },
            );
        let (toolbar, branch_toolbar, refresh) = if changes {
            (None, None, Some(refresh))
        } else if branches {
            (None, Some(toolbar.child(refresh)), None)
        } else {
            (Some(toolbar.child(refresh)), None, None)
        };
        let tab_bar = div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .px(px(ui::GAP))
            .pb(px(ui::GAP))
            .child(tabs)
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .children(views)
                    .when(!self.target.is_remote(), |bar| {
                        bar.child(
                            small_button(
                                "agent-worktree",
                                "git-branch",
                                t("Worktree Manager"),
                                theme,
                            )
                            .debug_selector(|| "worktree-manager".into())
                            .on_click(cx.listener(
                                |panel, _, window, cx| panel.manage_worktrees(window, cx),
                            )),
                        )
                    })
                    .children(refresh),
            );
        (tab_bar, toolbar, branch_toolbar)
    }
}
