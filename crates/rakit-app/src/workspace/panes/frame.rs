use super::*;

impl Workspace {
    /// One pane: the header it has in a split, the focus marks and drag feedback.
    pub(super) fn pane_frame(
        &self,
        pane: EntityId,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Prefs::get(cx).theme;
        let view = &self.views[&pane];
        let handle_focus = view.handle.clone();
        let content = view.pane.clone();
        let tab = self.tab_of(pane);
        let split = tab.is_some_and(|tab| tab.layout.panes().len() > 1);
        let maximized = tab.is_some_and(|tab| tab.maximized);
        content.update(cx, |pane, _| pane.alone = !split);
        let focused = tab.is_some_and(|tab| tab.active == pane);
        let group = SharedString::from(format!("pane-{pane}"));
        let linked = content.read(cx).scroll_linked();
        let compatible = content.read(cx).can_sync_scroll();
        let header = split.then(|| {
            let ssh = content.read(cx).in_ssh();
            let folder = crate::workspace::tabs::folder_label(content.read(cx))
                .unwrap_or_else(|| "~".to_owned());
            let ghost = SharedString::from(folder.clone());
            let label = div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(ssh.then(|| icon("server", 11., theme.muted)))
                .child(div().min_w_0().truncate().child(folder));
            let title = if maximized {
                label.into_any_element()
            } else {
                div()
                    .id(("pane-move", pane))
                    .track_focus(&handle_focus)
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(4.))
                    .px(px(3.))
                    .py(px(2.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgba(0))
                    .focus(move |handle| handle.border_color(rgb(theme.accent)))
                    .cursor_grab()
                    .tooltip(|window, cx| {
                        crate::ui::tooltip(t("Drag to move pane or use arrow keys"))
                            .build(window, cx)
                    })
                    .on_drag(DragPane(pane), move |_, _, _, cx| {
                        cx.new(|_| crate::workspace::tabs::Ghost(ghost.clone()))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.focus(pane, window, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        let key = &event.keystroke;
                        if key.modifiers.modified() || event.is_held {
                            return;
                        }
                        let (horizontal, forward) = match key.key.as_str() {
                            "left" => (true, false),
                            "right" => (true, true),
                            "up" => (false, false),
                            "down" => (false, true),
                            "escape" => {
                                cx.stop_propagation();
                                return this.focus(pane, window, cx);
                            }
                            _ => return,
                        };
                        cx.stop_propagation();
                        this.swap_pane(pane, horizontal, forward);
                        cx.notify();
                    }))
                    .child(icon("gripper", 12., theme.muted))
                    .child(label)
                    .into_any_element()
            };
            let button = |id: &'static str, name, tooltip| {
                icon_button((id, pane), name, tooltip, theme)
                    .size(px(22.))
                    .invisible()
                    .group_hover(group.clone(), |button| button.visible())
            };
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(27.))
                .pl(px(12.))
                .pr(px(7.))
                .text_size(ui_text(10.))
                .font_family("Menlo")
                .text_color(rgb(theme.muted))
                .child(title)
                .children(linked.then(|| {
                    crate::ui::badge(
                        t(if compatible {
                            "Sync scroll"
                        } else {
                            "Sync paused"
                        })
                        .to_owned(),
                        compatible.then_some(theme.accent),
                        theme,
                    )
                    .debug_selector(move || format!("sync-badge-{pane}"))
                }))
                .child(
                    icon_button(
                        ("pane-sync", pane),
                        "sync-scroll",
                        t(if linked {
                            "Leave synchronized scrolling"
                        } else {
                            "Scroll with other panes"
                        }),
                        theme,
                    )
                    .size(px(22.))
                    .debug_selector(move || format!("pane-sync-{pane}"))
                    .when(linked, |button| button.bg(rgb(theme.accent_soft)))
                    .when(!linked, |button| {
                        button
                            .invisible()
                            .group_hover(group.clone(), |button| button.visible())
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_scroll_linked(pane, !linked, cx);
                    })),
                )
                .child(
                    button(
                        "pane-maximize",
                        if maximized {
                            "screen-normal"
                        } else {
                            "screen-full"
                        },
                        ui::shortcut_hint(
                            t(if maximized {
                                "Restore pane layout"
                            } else {
                                "Maximize pane"
                            }),
                            &crate::workspace::Maximize,
                            crate::workspace::TERMINAL_CONTEXT,
                            window,
                            cx,
                        ),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_pane(pane, window, cx);
                        this.toggle_maximize(cx);
                        this.focus(pane, window, cx);
                    })),
                )
                .child(
                    button(
                        "pane-close",
                        "x",
                        t("Close pane and stop its processes").to_owned(),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(tab) = this.tab_of(pane).map(|tab| tab.id) {
                            this.request_close_in(tab, Some(pane), window, cx);
                        }
                    })),
                )
        });
        let drag = self.pane_drag.as_ref();
        let moving = drag.is_some_and(|drag| drag.source == pane && drag.preview.is_none());
        let drop = drag
            .and_then(|drag| drag.placement)
            .filter(|(target, _)| *target == pane)
            .map(|(_, side)| side);
        let zone = drop.map(|side| {
            let half = relative(0.5);
            let zone = div().absolute();
            match side {
                Side::Left => zone.left_0().top_0().bottom_0().w(half),
                Side::Right => zone.right_0().top_0().bottom_0().w(half),
                Side::Up => zone.top_0().left_0().right_0().h(half),
                Side::Down => zone.bottom_0().left_0().right_0().h(half),
            }
            .p(px(2.))
            .child(
                div()
                    .size_full()
                    .border_3()
                    .border_color(rgb(theme.accent))
                    .bg(rgba((theme.accent << 8) | 0x61)),
            )
        });
        let border = if focused {
            rgba((theme.accent << 8) | 0x90)
        } else {
            rgba(0)
        };
        let frame = div()
            .group(group)
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            // A lone pane is the card itself and needs no edge.
            .when(split, |frame| {
                frame
                    .border_1()
                    .rounded(px(ui::CARD_RADIUS))
                    .bg(Prefs::get(cx).surface_fill(theme.terminal.background))
            })
            .border_color(border)
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<DragPane>, _, _| {
                    if event.bounds.contains(&event.event.position) {
                        let offset = event.event.position - event.bounds.origin;
                        this.pane_over_pane(
                            pane,
                            offset.x / event.bounds.size.width,
                            offset.y / event.bounds.size.height,
                        );
                    }
                }),
            )
            .children(header)
            .child(div().flex().flex_col().flex_1().min_h_0().child(content))
            .children(moving.then(|| {
                // The pane being moved is covered, so its new place stands out.
                let mix = |shift: u32| {
                    let channel = |color: u32| (color >> shift) & 0xff;
                    (channel(theme.accent) * 24 + channel(theme.terminal.background) * 76) / 100
                };
                div()
                    .absolute()
                    .inset_0()
                    .border_3()
                    .border_color(rgb(theme.accent))
                    .bg(rgb((mix(16) << 16) | (mix(8) << 8) | mix(0)))
            }))
            .children(zone);
        let window = Prefs::get(cx).frame_fill(theme.frame);
        ui::card(frame, window).flex_1().into_any_element()
    }
}
