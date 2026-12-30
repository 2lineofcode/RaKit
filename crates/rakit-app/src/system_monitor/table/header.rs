use super::*;

impl Monitor {
    fn sort_by(&mut self, index: usize, cx: &mut Context<Self>) {
        self.sort = (
            index,
            if self.sort.0 == index {
                !self.sort.1
            } else {
                !matches!(index, 0 | 4 | 5)
            },
        );
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    pub(super) fn table_header(
        &self,
        layout: &TableLayout,
        overflow: u32,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let columns = &layout.columns;
        let widths = layout.widths;
        let content_width = layout.content_width;
        div()
            .flex()
            .flex_none()
            .w(px(content_width))
            .h(px(28.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted))
            .children(columns.iter().enumerate().map(|(position, &index)| {
                let focus = self.sort_focus[index].clone();
                let next = columns.get(position + 1).copied();
                let selected = self.sort.0 == index;
                let anchor = Rc::new(Cell::new(Point::default()));
                let layout_anchor = anchor.clone();
                let pointer_focus = focus.clone();
                let tooltip = if index == 3 {
                    t("Relative score based on CPU activity, disk I/O, and context switches")
                        .to_string()
                } else {
                    rakit_core::i18n::tf("Sort {0}", &[t(COLUMNS[index])])
                };
                div()
                    .on_children_prepainted(move |children, _, _| {
                        if let Some(label) = children.first() {
                            layout_anchor.set(label.bottom_left() - point(px(12.), px(0.)));
                        }
                    })
                    .id(("monitor-sort", index))
                    .aria_label(rakit_core::i18n::tf("Sort {0}", &[t(COLUMNS[index])]))
                    .track_focus(&focus)
                    .role(Role::ColumnHeader)
                    .aria_keyshortcuts("Shift+F10")
                    .relative()
                    .flex()
                    .items_center()
                    .when(!matches!(index, 0 | 5), |el| el.justify_end())
                    .flex_none()
                    .w(px(f32::from(widths[index])))
                    .px(px(12.))
                    .gap(px(4.))
                    .hover(move |el| el.bg(rgb(theme.raised)))
                    .cursor_pointer()
                    .focus_visible(move |el| el.bg(rgb(theme.accent_soft)))
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        if !event.modifiers().control {
                            this.sort_by(index, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            focus.focus(window, cx);
                            if event.modifiers.control && this.layout_ready {
                                this.open_menu(Menu::Columns, event.position, window, cx);
                            }
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            if this.layout_ready {
                                pointer_focus.focus(window, cx);
                                this.open_menu(Menu::Columns, event.position, window, cx);
                            }
                        }),
                    )
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        if this.layout_ready && context_key(event) {
                            this.open_menu(Menu::Columns, anchor.get(), window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .id(("monitor-sort-label", index))
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .tooltip(move |window, cx| {
                                crate::ui::tooltip(tooltip.clone()).build(window, cx)
                            })
                            .child(t(COLUMNS[index])),
                    )
                    .when(selected, |el| {
                        el.child(icon(
                            if self.sort.1 {
                                "arrow-down"
                            } else {
                                "arrow-up"
                            },
                            12.,
                            theme.accent,
                        ))
                    })
                    .when_some(next, |el, next| {
                        el.child(self.column_divider(widths, index, next, overflow, theme, cx))
                    })
            }))
    }
}
