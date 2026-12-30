use super::*;

impl Diagram {
    pub(super) fn card(
        &self,
        card: &Card<'_>,
        matched: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let zoom = self.zoom;
        let name = SharedString::from(card.name.to_owned());
        let k = |size| px(size * zoom);
        let font = |size| ui_text(size) * zoom;
        let (x, y) = card.position;
        let focused = self.relation.as_deref() == Some(card.name);
        let selected = self.selected.as_deref() == Some(card.name);
        let open = card.available && !focused;
        let drag_name = card.name.to_owned();
        let click_name = drag_name.clone();
        let alt_name = drag_name.clone();
        let hover_name = drag_name.clone();
        let moving = self.moving_name() == Some(card.name);
        let mut content = div()
            .id(name.clone())
            .block_mouse_except_scroll()
            .absolute()
            .left(px(x * zoom - self.pan.0))
            .top(px(y * zoom - self.pan.1))
            .w(k(WIDTH))
            .rounded(k(6.))
            .border_1()
            .border_color(rgb(if focused || matched || selected || moving {
                theme.accent
            } else {
                theme.control_border
            }))
            .bg(rgb(theme.panel))
            .shadow_sm()
            .cursor_default()
            .overflow_hidden()
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hovered = Some(hover_name.clone());
                } else if this.hovered.as_deref() == Some(&hover_name) {
                    this.hovered = None;
                }
                cx.notify();
            }))
            .child(
                div()
                    .id("title")
                    .aria_keyshortcuts("Alt+ArrowLeft Alt+ArrowRight Alt+ArrowUp Alt+ArrowDown")
                    .when(open, |title| {
                        title
                            .role(Role::Button)
                            .aria_label(tf("Open ER diagram for {0}", &[&name]))
                    })
                    .h(k(HEADER) - px(1.))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(k(6.))
                    .px(k(8.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(if focused {
                        theme.accent_soft
                    } else {
                        theme.raised
                    }))
                    .text_color(rgb(theme.heading))
                    .text_size(font(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .map(|item| {
                        if moving {
                            item.cursor(CursorStyle::ClosedHand)
                        } else {
                            item.cursor_grab()
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &MouseDownEvent, _, _| {
                            this.drag_start = event.position
                        }),
                    )
                    .tab_index(0)
                    .focus_visible(|item| item.bg(rgb(theme.accent_soft)))
                    .when(open, |item| {
                        item.hover(|item| item.bg(rgb(theme.accent_soft)))
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                if cx.has_active_drag() && matches!(event, ClickEvent::Mouse(_)) {
                                    return;
                                }
                                this.open(Some(click_name.clone()), window, cx);
                            }))
                    })
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        let key = &event.keystroke;
                        if !key.modifiers.alt
                            || key.modifiers.shift
                            || key.modifiers.control
                            || key.modifiers.platform
                        {
                            return;
                        }
                        let (dx, dy) = match key.key.as_str() {
                            "left" => (-24., 0.),
                            "right" => (24., 0.),
                            "up" => (0., -24.),
                            "down" => (0., 24.),
                            _ => return,
                        };
                        this.positions
                            .insert(alt_name.clone(), layout::clamp((x + dx, y + dy)));
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .on_drag(
                        Drag {
                            owner: cx.entity_id(),
                            name: Some(drag_name),
                            start: (x, y),
                        },
                        |_, _, _, cx| cx.new(|_| Empty),
                    )
                    .tooltip({
                        let name = name.clone();
                        move |window, cx| crate::ui::tooltip(name.clone()).build(window, cx)
                    })
                    .child(icon("table", 13. * zoom, theme.accent))
                    .child(div().min_w_0().flex_1().truncate().child(name))
                    .when(open, |item| {
                        item.child(icon("chevron-right", 12. * zoom, theme.accent))
                    }),
            );
        for (index, label) in card.columns.iter().enumerate() {
            let name = SharedString::from(label.name.to_owned());
            let primary = label.column.is_some_and(|column| column.primary_key);
            let data_type = SharedString::from(
                label
                    .column
                    .map_or("", |column| &column.data_type)
                    .to_owned(),
            );
            let mut tip = if data_type.is_empty() {
                name.to_string()
            } else {
                format!("{name} · {data_type}")
            };
            if primary {
                tip.push_str(&format!(
                    "
{}",
                    t("Primary key")
                ));
            }
            for key in self
                .data
                .keys
                .iter()
                .filter(|key| key.from.name == card.name)
            {
                for (source, target) in key
                    .columns
                    .iter()
                    .filter(|(source, _)| source == label.name)
                {
                    let target = target.as_deref().unwrap_or_else(|| t("Unknown column"));
                    tip.push_str(&format!(
                        "
{}",
                        tf(
                            "{0} references {1}",
                            &[source, &format!("{} · {target}", key.to.name)]
                        )
                    ));
                }
            }
            let tip = SharedString::from(tip);
            content = content.child(
                div()
                    .id(("column", index))
                    .role(Role::Label)
                    .aria_label(tip.clone())
                    .h(k(ROW))
                    .flex()
                    .items_center()
                    .gap(k(6.))
                    .px(k(8.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .text_size(font(11.))
                    .text_color(rgb(theme.text))
                    .tooltip(move |window, cx| crate::ui::tooltip(tip.clone()).build(window, cx))
                    .child(
                        div()
                            .w(k(25.))
                            .flex_none()
                            .flex()
                            .gap(k(2.))
                            .when(primary, |item| {
                                item.child(icon("key", 11. * zoom, theme.accent))
                            })
                            .when(label.foreign_key, |item| {
                                item.child(icon("references", 11. * zoom, theme.accent))
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_family("Menlo")
                            .child(name),
                    )
                    .child(
                        div()
                            .max_w(relative(0.4))
                            .truncate()
                            .text_size(font(10.))
                            .text_color(rgb(theme.muted))
                            .child(data_type),
                    ),
            );
        }
        content.when(card.hidden > 0 || card.expanded, |item| {
            let name = card.name.to_owned();
            let expanded = card.expanded;
            item.child(
                div()
                    .id("more")
                    .role(Role::Button)
                    .aria_expanded(expanded)
                    .aria_label(t(if expanded {
                        "Show fewer columns"
                    } else {
                        "Show more columns"
                    }))
                    .h(k(ROW))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(font(11.))
                    .tab_index(0)
                    .cursor_pointer()
                    .text_color(rgb(theme.muted))
                    .hover(|item| item.bg(rgb(theme.accent_soft)))
                    .child(if expanded {
                        "−".to_owned()
                    } else {
                        format!("+{}", card.hidden)
                    })
                    .tooltip(move |window, cx| {
                        crate::ui::tooltip(t(if expanded {
                            "Show fewer columns"
                        } else {
                            "Show more columns"
                        }))
                        .build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.expanded = (!expanded).then(|| name.clone());
                        cx.notify();
                    })),
            )
        })
    }
}
