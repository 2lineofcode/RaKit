use super::*;

impl Explorer {
    pub(super) fn results(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let root = self.root.clone().unwrap_or_default();
        let mut previous = "";
        let mut rows = Vec::new();
        for (index, hit) in self.matches.iter().flat_map(|m| &m.matches).enumerate() {
            if hit.path != previous {
                previous = &hit.path;
                let name = Path::new(&hit.path)
                    .strip_prefix(&root)
                    .map_or(hit.path.as_str(), |path| path.to_str().unwrap_or_default());
                rows.push(
                    div()
                        .px(px(7.))
                        .pt(px(4.))
                        .truncate()
                        .font_weight(FontWeight::BOLD)
                        .child(name.to_owned())
                        .into_any_element(),
                );
            }
            let path = hit.path.clone();
            let scope = self.scope.clone();
            rows.push(
                row(("match", index), false, theme)
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme.muted))
                            .child(hit.line.to_string()),
                    )
                    .child(div().min_w_0().truncate().child(hit.text.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !scope.load(Ordering::Acquire) {
                            this.open_file(path.clone(), window, cx);
                        }
                    }))
                    .into_any_element(),
            );
        }
        rows
    }

    /// Files whose name matched ⌘F.
    pub(super) fn find_results(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let note = |text: &str| {
            div()
                .px(px(8.))
                .py(px(4.))
                .text_color(rgb(theme.muted))
                .child(text.to_owned())
                .into_any_element()
        };
        let Some(found) = &self.found else {
            return vec![note(t("Searching…"))];
        };
        let root = self.root.clone().unwrap_or_default();
        let mut rows: Vec<AnyElement> = found
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let (glyph, color) = file_icon(&entry.name, theme);
                let relative = entry
                    .path
                    .strip_prefix(&root)
                    .unwrap_or(&entry.path)
                    .trim_start_matches('/')
                    .to_owned();
                let (click, path) = (entry.clone(), entry.path.clone());
                let scope = self.scope.clone();
                let chosen = self.selected.as_ref().is_some_and(|s| s.path == entry.path);
                row(("found", index), chosen, theme)
                    .h(px(36.))
                    .px(px(8.))
                    .child(icon(glyph, 14., color))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(entry.name.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(ui_text(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(relative),
                            ),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if scope.load(Ordering::Acquire) {
                            return;
                        }
                        this.focus.focus(window, cx);
                        this.select(click.clone(), cx);
                        if event.click_count() > 1 {
                            this.open_file(path.clone(), window, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        if rows.is_empty() {
            rows.push(note(t("No matching files.")));
        } else if found.limited {
            rows.push(note(t("Search results are limited.")));
        }
        rows
    }
}
