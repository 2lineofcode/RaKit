use super::*;

fn version_note(version: &Version) -> &'static str {
    t(match version {
        Version::Missing => "This side has no file.",
        Version::Text(_) => "",
        Version::Binary => "Binary or non-UTF-8 content.",
        Version::TooLarge => "Too large to show.",
        Version::Link => "Symbolic link.",
        Version::Submodule => "Submodule.",
    })
}

impl GitPanel {
    pub(super) fn version_pane(
        &self,
        resolver: &Resolver,
        side: usize,
        sides: &(&'static str, String, String),
        theme: Theme,
    ) -> Div {
        let title = [t("Base"), t("Current (Ours)"), t("Incoming (Theirs)")][side];
        let detail = match side {
            0 => String::new(),
            1 => sides.1.clone(),
            _ => sides.2.clone(),
        };
        let selector = ["conflict-base", "conflict-current", "conflict-incoming"][side];
        let body = match &resolver.editors[side] {
            Some(editor) => Editor::new(editor)
                .appearance(false)
                .bordered(false)
                .readonly(true)
                .h(relative(1.))
                .aria_label(title)
                .into_any_element(),
            None => note(version_note(&resolver.conflict.versions[side]), theme.muted)
                .into_any_element(),
        };
        div()
            .debug_selector(move || selector.to_owned())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .text_size(ui_text(11.))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme.heading))
                            .child(title),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(theme.muted))
                            .child(detail),
                    ),
            )
            .child(div().flex_1().min_h_0().child(body))
    }

    fn result_pane(&self, resolver: &Resolver, theme: Theme, titled: bool) -> Div {
        let body = match &resolver.editors[RESULT] {
            Some(editor) => Editor::new(editor)
                .appearance(false)
                .bordered(false)
                .readonly(self.busy)
                .h(relative(1.))
                .aria_label(t("Result"))
                .into_any_element(),
            None => note(t("Loading…"), theme.muted).into_any_element(),
        };
        div()
            .debug_selector(|| "conflict-result".into())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(titled, |pane| {
                pane.child(
                    div()
                        .flex_none()
                        .px(px(10.))
                        .py(px(4.))
                        .border_b_1()
                        .border_color(rgb(theme.line))
                        .text_size(ui_text(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.heading))
                        .child(t("Result")),
                )
            })
            .child(div().flex_1().min_h_0().child(body))
    }

    pub(super) fn editor_panes(
        &self,
        resolver: &Resolver,
        sides: &(&'static str, String, String),
        family: String,
        theme: Theme,
        available: Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Div {
        if compact_layout(available) {
            let tab = resolver.tab;
            let mut tabs = vec![
                (RESULT, "Result"),
                (1, "Current (Ours)"),
                (2, "Incoming (Theirs)"),
            ];
            if resolver.conflict.versions[0] != Version::Missing {
                tabs.push((0, "Base"));
            }
            let switch =
                ui::segmented(theme)
                    .flex_none()
                    .mx(px(8.))
                    .children(tabs.into_iter().map(|(index, label)| {
                        ui::segment(("conflict-tab", index), t(label), tab == index, theme)
                            .debug_selector(move || format!("conflict-tab-{index}"))
                            .on_click(cx.listener(move |panel, _, _, cx| {
                                if let Some(resolver) = panel.resolver_mut() {
                                    resolver.tab = index;
                                    cx.notify();
                                }
                            }))
                    }));
            let pane = if tab == RESULT {
                self.result_pane(resolver, theme, false)
            } else {
                self.version_pane(resolver, tab, sides, theme)
            };
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(switch)
                .child(pane.font_family(family))
        } else {
            let height = available.height * 0.8;
            let split = resolver
                .split
                .unwrap_or(height * 0.22)
                .clamp(px(80.), (height - px(330.)).max(px(80.)));
            let base = resolver.show_base && resolver.conflict.versions[0] != Version::Missing;
            let line = || div().flex_none().w(px(1.)).h_full().bg(rgb(theme.line));
            let versions = div()
                .flex_none()
                .h(split)
                .flex()
                .child(self.version_pane(resolver, 1, sides, theme))
                .child(line())
                .when(base, |row| {
                    row.child(self.version_pane(resolver, 0, sides, theme))
                        .child(line())
                })
                .child(self.version_pane(resolver, 2, sides, theme));
            let result = self.result_pane(resolver, theme, true);
            let handle = resize_handle(
                "git-conflict-resize",
                Axis::Vertical,
                HandleLine::Middle,
                self.conflict_resizing.is_some(),
                theme,
            )
            .w_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |panel, event: &MouseDownEvent, _, cx| {
                    panel.conflict_resizing = Some(event.position.y - split);
                    cx.notify();
                }),
            );
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .font_family(family)
                .child(versions)
                .child(handle)
                .child(result)
        }
    }
}
