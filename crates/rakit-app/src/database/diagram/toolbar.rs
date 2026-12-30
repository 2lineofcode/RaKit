use super::*;

impl Diagram {
    pub(super) fn toolbar(
        &self,
        populated: bool,
        matches: Option<usize>,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let zoom = self.zoom;
        div()
            .flex()
            .flex_none()
            .min_h(px(36.))
            .px(px(8.))
            .py(px(4.))
            .gap(px(3.))
            .items_center()
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .mr_auto()
                    .flex_1()
                    .min_w(px(56.))
                    .max_w(px(235.))
                    .child(crate::ui::text_field(
                        &self.search,
                        t("Find table…"),
                        Some("search"),
                        Vec::new(),
                        window,
                        cx,
                        theme,
                    )),
            )
            .when_some(matches, |bar, count| {
                bar.child(
                    div()
                        .truncate()
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(if count == 0 {
                            t("No matching tables").to_owned()
                        } else {
                            count.to_string()
                        }),
                )
            })
            .when(populated, |bar| {
                bar.child(
                    div()
                        .px(px(5.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(format!("{:.0}%", zoom * 100.)),
                )
            })
            .when(self.relation.is_some(), |bar| {
                bar.child(
                    icon_button("diagram-overview", "map", t("Connection diagram"), theme)
                        .tab_index(0)
                        .on_click(cx.listener(|this, _, window, cx| this.open(None, window, cx))),
                )
            })
            .children(
                [
                    (
                        "diagram-out",
                        "minus",
                        "Zoom out",
                        populated && zoom > MIN_ZOOM,
                    ),
                    (
                        "diagram-in",
                        "plus",
                        "Zoom in",
                        populated && zoom < MAX_ZOOM,
                    ),
                    ("diagram-fit", "screen-full", "Fit diagram", populated),
                    (
                        "diagram-reset",
                        "discard",
                        "Reset table layout",
                        !self.positions.is_empty(),
                    ),
                    (
                        "diagram-export",
                        "save-as",
                        "Export ER diagram",
                        populated && self.exporting.is_none(),
                    ),
                    (
                        "diagram-reload",
                        "refresh",
                        "Reload",
                        self.loading.is_none(),
                    ),
                ]
                .into_iter()
                .filter(|(id, _, _, enabled)| *id != "diagram-reset" || *enabled)
                .map(|(id, glyph, label, enabled)| {
                    icon_button(id, glyph, t(label), theme)
                        .role(Role::Button)
                        .aria_label(t(label))
                        .tab_index(0)
                        .when(!enabled, |item| item.opacity(0.45).cursor_default())
                        .when(enabled, |item| {
                            item.on_click(cx.listener(move |this, _, window, cx| {
                                match id {
                                    "diagram-out" => this.zoom_center(1. / 1.2),
                                    "diagram-in" => this.zoom_center(1.2),
                                    "diagram-fit" => this.fit(),
                                    "diagram-reset" => {
                                        this.positions.clear();
                                        this.focus.focus(window, cx);
                                    }
                                    "diagram-export" => this.save(theme, cx),
                                    _ => {
                                        let profile = this.profile;
                                        let source = this.owner.upgrade().and_then(|owner| {
                                            owner.read(cx).diagram_source(profile)
                                        });
                                        if let Some(source) = source {
                                            this.load(source, cx);
                                        }
                                    }
                                }
                                cx.notify();
                            }))
                        })
                }),
            )
    }
}
