use super::*;

impl GitPanel {
    /// The right side of every tab but Changes.
    pub(in crate::git) fn detail(
        &self,
        theme: Theme,
        family: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let placeholder = |text: &str| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(theme.secondary))
                .child(text.to_owned())
                .into_any_element()
        };
        let body = |children: Vec<AnyElement>| {
            div()
                .id("git-detail")
                .flex_1()
                .min_w_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .children(children)
                .into_any_element()
        };
        let heading = || {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(3.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .text_size(ui_text(11.))
        };
        let message = |text: String| {
            div()
                .flex_none()
                .mx(px(12.))
                .my(px(8.))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(6.))
                .bg(rgb(theme.panel))
                .child(text)
        };
        if let Some((older, newer)) = &self.comparison {
            let title = heading()
                .child(format!("Compare {} → {}", &older[..8], &newer[..8]))
                .into_any_element();
            return body(vec![
                title,
                if self.lines.is_empty() {
                    empty("No changes between the selected revisions.", theme)
                } else {
                    self.inline_diff(theme, family, true)
                },
            ]);
        }
        if self.tab == Tab::Pulls {
            let Some(pull) = &self.pull else {
                return placeholder(if self.loading && self.data.is_some() {
                    t("Loading pull request…")
                } else {
                    t("Select a pull request to view its changes.")
                });
            };
            let state = if pull.is_draft {
                t("Draft")
            } else {
                match pull.state.as_str() {
                    "OPEN" => t("Open"),
                    "MERGED" => t("Merged"),
                    _ => t("Closed"),
                }
            };
            let mut children = vec![
                heading()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("#{} {}", pull.number, pull.title)),
                    )
                    .child(pill(state.to_owned(), theme))
                    .into_any_element(),
                label(
                    format!("{} → {}", pull.head_ref_name, pull.base_ref_name),
                    theme,
                )
                .into_any_element(),
            ];
            if !pull.body.trim().is_empty() {
                children.push(message(pull.body.trim_end().to_owned()).into_any_element());
            }
            children.extend(self.detail_files(theme, &family, cx));
            return body(children);
        }
        let Some(commit) = &self.picked else {
            return placeholder(match self.tab {
                Tab::Stashes => "Select a stash to view its changes.",
                Tab::Branches if self.tip.is_none() => "Select a branch to view its history.",
                _ => t("Select a commit to view its changes."),
            });
        };
        let short: String = commit.hash.chars().take(8).collect();
        let hash = commit.hash.clone();
        let text = if self.message_text.trim().is_empty() {
            commit.subject.as_str()
        } else {
            self.message_text.trim()
        };
        let (title, rest) = text.split_once('\n').unwrap_or((text, ""));
        let chip = ui::action_button("copy-hash", "copy", short, theme.secondary, theme)
            .aria_label(t("Copy commit hash"))
            .debug_selector(|| "copy-hash".into())
            .font_family(family.clone())
            .tooltip(|window, cx| crate::ui::tooltip(t("Copy commit hash")).build(window, cx))
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(hash.clone()))
            });
        let card = div()
            .flex_none()
            .m(px(8.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .child(
                div()
                    .text_size(ui_text(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.heading))
                    .child(title.to_owned()),
            )
            .when(!rest.trim().is_empty(), |card| {
                card.child(
                    div()
                        .text_color(rgb(theme.secondary))
                        .child(rest.trim().to_owned()),
                )
            })
            .when(!commit.refs.is_empty(), |card| {
                card.child(
                    div().flex().flex_wrap().gap(px(4.)).children(
                        commit
                            .refs
                            .iter()
                            .map(|name| ref_badge(name, "branch", theme)),
                    ),
                )
            })
            .child(div().h(px(1.)).bg(rgb(theme.line)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(avatar(&commit.author))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(commit.author.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(ui_text(11.))
                                    .text_color(rgb(theme.secondary))
                                    .child(date::long(commit.timestamp)),
                            ),
                    )
                    .child(chip),
            );
        let mut children = vec![
            card.fade_up(ElementId::Name(format!("git-card-{}", commit.hash).into()))
                .into_any_element(),
        ];
        if let Some(opened) = &self.opened {
            children.push(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(14.))
                    .py(px(6.))
                    .child(
                        div()
                            .text_size(ui_text(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.secondary))
                            .child("Changed files"),
                    )
                    .child(pill(opened.files.len().to_string(), theme))
                    .into_any_element(),
            );
        } else if self.loading {
            children.push(empty("Loading commit details…", theme));
        }
        children.extend(
            self.detail_files(theme, &family, cx)
                .into_iter()
                .enumerate()
                .map(|(index, row)| {
                    div()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .child(row)
                        .row_in(
                            ElementId::Name(format!("git-file-in-{}-{index}", commit.hash).into()),
                            index,
                        )
                        .into_any_element()
                }),
        );
        body(children)
    }
}
