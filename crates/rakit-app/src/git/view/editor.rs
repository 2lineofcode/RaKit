use super::*;

impl GitPanel {
    /// The right side: the chosen file's header, the files of a commit, and the diff.
    pub(super) fn editor(
        &mut self,
        width: Pixels,
        theme: Theme,
        family: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = self
            .rows
            .as_ref()
            .as_ref()
            .map_or(self.lines.len(), Vec::len);
        let header = div()
            .flex_none()
            .min_h(px(36.))
            .flex()
            .items_center()
            .gap(px(7.))
            .px(px(12.))
            .border_b_1()
            .border_color(rgb(theme.line));
        let header = match &self.opened {
            Some(super::super::Opened {
                source: Source::Change { path, group },
                ..
            }) => {
                let (glyph, color) = file_icon(path.rsplit('/').next().unwrap_or(path), theme);
                let (before, after) = if group == "staged" {
                    ("HEAD", t("Index"))
                } else {
                    (t("Index"), t("Working tree"))
                };
                let side = |label: &str| {
                    div()
                        .flex_none()
                        .text_color(rgb(theme.heading))
                        .font_weight(FontWeight::MEDIUM)
                        .child(label.to_owned())
                };
                // A file shown whole has one side only.
                let compared = self.rows.is_some();
                header
                    .child(
                        div()
                            .flex_1()
                            .w_0()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .when(compared, |half| half.child(side(before)))
                            .child(icon(glyph, 14., color))
                            .child(
                                grow(path.clone())
                                    .text_size(ui_text(11.))
                                    .text_color(rgb(theme.muted)),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .when(compared, |half| half.flex_1().w_0())
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(side(after))
                            .child(div().flex_1())
                            .children(compared.then(|| self.change_nav(theme, cx)))
                            .children(self.send_actions(theme, cx)),
                    )
            }
            _ => header
                .child(if self.marked.len() > 1 {
                    t("Multiple files selected")
                } else {
                    t("Diff preview")
                })
                .children(self.send_actions(theme, cx)),
        };
        let body = if count == 0 {
            let note = if self.loading {
                t("Loading Git changes…")
            } else if self.opened.is_some() {
                t("No text changes to display.")
            } else if self.marked.len() == 1 {
                "Preview unavailable for this change."
            } else {
                "Select a file to preview."
            };
            div()
                .flex_1()
                .flex()
                .items_center()
                .flex_col()
                .justify_center()
                .gap(px(8.))
                .text_color(rgb(theme.muted))
                .child(icon("git-branch", 28., theme.muted))
                .child(note)
                .into_any_element()
        } else if self.rows.is_some() {
            let path = match &self.opened {
                Some(super::super::Opened {
                    source: Source::Change { path, group },
                    ..
                }) => format!("diff-{group}-{path}"),
                _ => "diff".into(),
            };
            let body = self.diff_body(width, theme, family, window, cx);
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(body)
                .with_animation(
                    ElementId::Name(path.into()),
                    crate::motion::timing(200),
                    |diff, delta| diff.opacity(delta),
                )
                .into_any_element()
        } else {
            let lines = self.lines.clone();
            let widest = lines
                .iter()
                .enumerate()
                .max_by_key(|(_, line)| line.len())
                .map(|(index, _)| index);
            let syntax = self.syntax.clone();
            let list = uniform_list("git-diff", count, move |range: Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let names = syntax.get(index).map(|sides| sides[1].as_slice());
                        let text = StyledText::new(lines[index].clone())
                            .with_highlights(diff_view::styles(names, cx));
                        div()
                            .h(diff_view::LINE)
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .child(number(Some(index as u32 + 1), theme))
                            .child(div().px(px(10.)).child(text))
                    })
                    .collect::<Vec<_>>()
            })
            .size_full()
            .with_width_from_item(widest)
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained);
            // The list draws its rows outside its own text style.
            div()
                .flex_1()
                .min_h_0()
                .font_family(family)
                .text_size(ui_text(12.))
                .line_height(diff_view::LINE)
                .child(list)
                .into_any_element()
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
            .child(body)
    }
}

/// The position among the changes, the line counts and the arrows between them.
impl GitPanel {
    fn change_nav(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let (changes, added, removed) = self.diff_counts();
        let (_, addition, removal) = theme.diff_colors();
        let at = if changes == 0 {
            0
        } else {
            self.diff_position() + 1
        };
        let count = |text: String, color: u32| div().flex_none().text_color(rgb(color)).child(text);
        let arrow = |id, glyph, label, forward| {
            icon_button(id, glyph, label, theme)
                .size(px(22.))
                .on_click(cx.listener(move |panel, _, _, cx| panel.step_change(forward, cx)))
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(ui_text(11.))
            .child(count(format!("{at} / {changes}"), theme.muted))
            .child(count(format!("+{added}"), addition))
            .child(count(format!("−{removed}"), removal))
            .child(arrow(
                "diff-previous",
                "chevron-up",
                t("Previous change"),
                false,
            ))
            .child(arrow("diff-next", "chevron-down", t("Next change"), true))
    }
}
