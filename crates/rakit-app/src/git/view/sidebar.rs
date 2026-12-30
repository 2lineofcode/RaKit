use super::*;

impl GitPanel {
    pub(super) fn sidebar_rows(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match self.tab {
            Tab::Changes => self.changes(theme, cx),
            Tab::History | Tab::Stashes => match &self.data {
                Some(Loaded::History(page)) => {
                    let graphed = self.typed(cx).is_empty();
                    self.commit_rows(page, false, graphed, theme, cx)
                }
                Some(Loaded::Stashes(page)) => self.commit_rows(page, true, false, theme, cx),
                _ => Vec::new(),
            },
            Tab::Branches => self.branch_rows(theme, cx),
            Tab::Pulls => self.pull_rows(theme, cx),
        }
    }
    pub(super) fn sidebar(
        &self,
        sidebar_width: Pixels,
        rows: Vec<AnyElement>,
        branch_toolbar: Option<Div>,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let branches = self.tab == Tab::Branches;
        div()
            .flex_none()
            .w(sidebar_width)
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(theme.terminal.background))
            .children(branch_toolbar)
            .child(
                div()
                    .id(("git-rows", self.tab.index()))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.list_scroll)
                    .when(matches!(self.tab, Tab::History | Tab::Stashes), |list| {
                        list.track_focus(&self.commits_focus)
                    })
                    .when(branches, |list| list.track_focus(&self.catalog_focus))
                    .when(matches!(self.tab, Tab::History | Tab::Stashes), |list| {
                        list.on_scroll(cx.listener(|panel, event, window, cx| {
                            panel.scroll_history(false, event, window, cx);
                        }))
                    })
                    .flex()
                    .flex_col()
                    .when(self.tab == Tab::Changes, |list| {
                        list.child(self.commit_box(theme, window, cx))
                    })
                    .when(matches!(self.tab, Tab::History | Tab::Stashes), |list| {
                        list.child(
                            div()
                                .flex_none()
                                .px(px(12.))
                                .py(px(6.))
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.secondary))
                                .border_b_1()
                                .border_color(rgb(theme.line))
                                .child(if self.tab == Tab::Stashes {
                                    "Stashes"
                                } else {
                                    "All branches, remotes and tags"
                                }),
                        )
                    })
                    .children(rows),
            )
    }
    pub(super) fn divider(
        &self,
        branch: bool,
        edge: Pixels,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let resizing = self.resizing;
        resize_handle(
            if branch {
                "git-branch-resize"
            } else {
                "git-resize"
            },
            Axis::Horizontal,
            HandleLine::Gap,
            resizing.is_some_and(|(active, _, _)| active == branch),
            theme,
        )
        .h_full()
        .debug_selector(move || format!("git-divider-{branch}"))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
                if event.click_count == 2 && panel.tab == Tab::Changes {
                    panel.widths[panel.tab.index()] = None;
                    panel.resizing = None;
                    cx.notify();
                    return;
                }
                let before = if branch {
                    panel.branch_commits_width
                } else {
                    panel.widths[panel.tab.index()]
                };
                panel.resizing = Some((branch, event.position.x - edge, before));
                cx.notify();
            }),
        )
    }
    pub(super) fn branch_column(
        &self,
        branch_width: Pixels,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let rows = self
            .tip_history
            .as_ref()
            .map(|page| self.commit_rows(page, false, true, theme, cx));
        div()
            .id("branch-commits")
            .flex_none()
            .w(branch_width)
            .h_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.branch_scroll)
            .track_focus(&self.commits_focus)
            .bg(rgb(theme.terminal.background))
            .on_scroll(cx.listener(|panel, event, window, cx| {
                panel.scroll_history(true, event, window, cx);
            }))
            .children(self.tip.as_ref().map(|tip| {
                div()
                    .flex_none()
                    .px(px(12.))
                    .py(px(6.))
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.secondary))
                    .child(tip.name.clone())
            }))
            .children(rows.into_iter().flatten())
    }
    pub(super) fn empty_pulls(&self, theme: Theme, cx: &App) -> Div {
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.))
            .p(px(32.))
            .text_center()
            .child(icon("git-pull-request", 34., theme.muted))
            .child(
                div()
                    .text_size(ui_text(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if self.loading {
                        t("Loading pull requests…")
                    } else if self.data.is_some() {
                        t("No matching pull requests.")
                    } else {
                        t("Pull requests unavailable.")
                    }),
            )
            .children((!self.loading).then(|| {
                div()
                    .max_w(px(400.))
                    .text_color(rgb(theme.secondary))
                    .child(self.error.clone().unwrap_or_else(|| {
                        if self.typed(cx).is_empty() {
                            "There are no pull requests for this status.".to_owned()
                        } else {
                            "Try a different search.".to_owned()
                        }
                    }))
            }))
    }
}
