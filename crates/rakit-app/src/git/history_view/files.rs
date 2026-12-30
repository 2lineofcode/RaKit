use super::*;

impl GitPanel {
    /// The chosen file's diff in one column.
    pub(super) fn inline_diff(&self, theme: Theme, family: String, full: bool) -> AnyElement {
        let lines: Vec<(Option<u32>, Option<u32>, String, u8)> = match self.rows.as_ref() {
            Some(rows) => unified(rows),
            None => self
                .lines
                .iter()
                .map(|line| {
                    let kind = if line.starts_with("diff --git ") || line.starts_with("@@ ") {
                        3
                    } else if line.starts_with('+') && !line.starts_with("+++ ") {
                        2
                    } else if line.starts_with('-') && !line.starts_with("--- ") {
                        1
                    } else {
                        0
                    };
                    (None, None, line.to_string(), kind)
                })
                .collect(),
        };
        let count = lines.len();
        uniform_list("git-inline-diff", count, move |range, _, _| {
            range
                .map(|index| {
                    let (old, new, text, kind) = &lines[index];
                    let tint = match kind {
                        1 => rgba((theme.error << 8) | 0x24),
                        2 => rgba((theme.success << 8) | 0x24),
                        3 => rgb(theme.accent_soft),
                        _ => rgba(0),
                    };
                    div()
                        .h(view::LINE)
                        .w_full()
                        .flex()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .bg(tint)
                        .child(view::number(*old, theme))
                        .child(view::number(*new, theme))
                        .child(div().px(px(6.)).child(text.clone()))
                })
                .collect::<Vec<_>>()
        })
        .map(|list| {
            if full {
                list.flex_1().min_h_0()
            } else {
                list.h(view::LINE * count.min(18) as f32).flex_none()
            }
        })
        .font_family(family)
        .into_any_element()
    }

    /// Changed files; the chosen one shows its diff right under its name.
    pub(super) fn detail_files(
        &self,
        theme: Theme,
        family: &str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(opened) = &self.opened else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for (index, (status, path)) in opened.files.iter().enumerate() {
            let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
            let (glyph, color) = file_icon(name, theme);
            let shown = self.file == Some(index);
            let letter = view::badge(status);
            let tone = match letter {
                "D" | "!" => theme.error,
                "A" | "U" => theme.success,
                _ => theme.warning,
            };
            rows.push(
                ui::list_row(("git-file", index), shown, theme)
                    .h(px(28.))
                    .gap(px(7.))
                    .mx(px(8.))
                    .px(px(6.))
                    .child(icon(
                        if shown {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.,
                        theme.muted,
                    ))
                    .child(icon(glyph, 14., color))
                    .child(div().min_w_0().truncate().child(name.to_owned()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.muted))
                            .child(folder.to_owned()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .size(px(16.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgba((tone << 8) | 0x26))
                            .text_size(ui_text(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(tone))
                            .child(letter),
                    )
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        if panel.file == Some(index) {
                            panel.file = None;
                            cx.notify();
                        } else {
                            panel.open_file(index, cx);
                        }
                    }))
                    .into_any_element(),
            );
            if shown {
                let ready = !self.lines.is_empty();
                let content = if ready {
                    self.inline_diff(theme, family.to_owned(), false)
                } else if self.loading {
                    empty(t("Loading Git diff…"), theme)
                } else {
                    empty(t("No text changes to display."), theme)
                };
                let frame = div()
                    .flex_none()
                    .mx(px(8.))
                    .my(px(4.))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .child(content);
                rows.push(if ready {
                    // Unfolds to its height, then sizes itself again.
                    let count = match self.rows.as_ref() {
                        Some(_) => 18,
                        None => self.lines.len(),
                    };
                    let height = view::LINE * count.min(18) as f32;
                    frame
                        .with_animation(
                            ElementId::Name(format!("git-diff-{path}").into()),
                            motion::timing(200),
                            move |frame, delta| {
                                let frame = frame.opacity(delta);
                                if delta >= 1. {
                                    frame
                                } else {
                                    frame.max_h(height * delta)
                                }
                            },
                        )
                        .into_any_element()
                } else {
                    frame.into_any_element()
                });
            }
        }
        rows
    }
}

/// `(old number, new number, text, kind)`: 1 removed, 2 added, 3 hunk heading.
fn unified(rows: &[diff_rows::Row]) -> Vec<(Option<u32>, Option<u32>, String, u8)> {
    let mut lines = Vec::new();
    let mut added = Vec::new();
    for row in rows {
        match row {
            diff_rows::Row::Hunk(text) => {
                lines.append(&mut added);
                lines.push((None, None, text.clone(), 3));
            }
            diff_rows::Row::Lines(Some(old), Some(new)) if !old.changed => {
                lines.append(&mut added);
                lines.push((Some(old.line), Some(new.line), new.text.clone(), 0));
            }
            diff_rows::Row::Lines(old, new) => {
                if let Some(old) = old {
                    lines.push((Some(old.line), None, old.text.clone(), 1));
                }
                if let Some(new) = new {
                    added.push((None, Some(new.line), new.text.clone(), 2));
                }
            }
        }
    }
    lines.append(&mut added);
    lines
}
