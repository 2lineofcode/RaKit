use super::*;

use crate::ui::menu_action;
impl Monitor {
    pub(in crate::system_monitor) fn overlay(
        &self,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(stop) = &self.stop {
            return Some(
                div()
                    .children(
                        self.dialog
                            .as_ref()
                            .map(|dialog| self.process_dialog(dialog, theme, window, cx)),
                    )
                    .child(self.stop_dialog(stop, theme, window, cx))
                    .into_any_element(),
            );
        }
        if let Some(dialog) = &self.dialog {
            return Some(
                self.process_dialog(dialog, theme, window, cx)
                    .into_any_element(),
            );
        }
        if let Some((metric, origin)) = self.kpi_detail {
            let reading = self.reading(metric, theme);
            let text_width = |value: &str| {
                let run = TextRun {
                    len: value.len(),
                    font: font(".SystemUIFont"),
                    color: black(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                f32::from(
                    window
                        .text_system()
                        .shape_line(
                            value.to_owned().into(),
                            px(ui_text(12.).0 * f32::from(window.rem_size())),
                            &[run],
                            None,
                        )
                        .width,
                )
            };
            let width = reading
                .details
                .iter()
                .map(|(key, value)| text_width(t(key)) + text_width(value) + 38.)
                .fold(180., f32::max)
                .min(320.);
            return Some(
                self.popup(
                    origin,
                    width,
                    reading.details.len() as f32 * 24. + 18.,
                    theme,
                    window,
                    cx,
                    div().flex().flex_col().px(px(12.)).py(px(8.)).children(
                        reading.details.into_iter().map(|(key, value)| {
                            div()
                                .flex()
                                .justify_between()
                                .gap(px(12.))
                                .py(px(4.))
                                .child(div().text_color(rgb(theme.muted)).child(t(key)))
                                .child(div().min_w_0().text_right().child(value))
                        }),
                    ),
                )
                .into_any_element(),
            );
        }
        let (menu, origin) = self.menu.as_ref()?;
        let rows = match menu {
            Menu::Columns => COLUMNS
                .iter()
                .enumerate()
                .map(|(i, label)| {
                    let checked = i == 0 || !self.visibility.hidden_columns[i - 1];
                    menu_action(
                        ("monitor-visibility", i),
                        t(label),
                        if checked { "check" } else { "" },
                        i != 0,
                        theme,
                    )
                    .role(Role::MenuItemCheckBox)
                    .aria_toggled(if checked {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                    .when(i != 0, |el| {
                        el.on_click(cx.listener(move |this, _, window, cx| {
                            let mut visibility = this.visibility;
                            visibility.hidden_columns[i - 1] = !visibility.hidden_columns[i - 1];
                            if visibility.hidden_columns[i - 1]
                                && this
                                    .menu_return_focus
                                    .as_ref()
                                    .is_some_and(|focus| *focus == this.sort_focus[i])
                            {
                                this.menu_return_focus = Some(this.sort_focus[0].clone());
                            }
                            this.apply_visibility(visibility);
                            this.persist(Some(WidthChange::Visibility(this.visibility)), cx);
                            this.close_menu(window, cx);
                        }))
                    })
                })
                .chain(std::iter::once({
                    let hidden = self
                        .visibility
                        .hidden_columns
                        .into_iter()
                        .any(|hidden| hidden);
                    menu_action("monitor-show-all", t("Show all columns"), "", hidden, theme).when(
                        hidden,
                        |el| {
                            el.on_click(cx.listener(|this, _, window, cx| {
                                this.apply_visibility(Visibility {
                                    hidden_columns: [false; 5],
                                    ..this.visibility
                                });
                                this.persist(Some(WidthChange::Visibility(this.visibility)), cx);
                                this.close_menu(window, cx);
                            }))
                        },
                    )
                }))
                .collect::<Vec<_>>(),
            Menu::Process(process) => {
                let can_signal = self
                    .processes
                    .iter()
                    .any(|p| p.identity == process.identity && p.can_signal);
                let id = process.identity.clone();
                let name = process.name.clone();
                let pid = process.pid;
                let pinned = self.pinned.contains(&id);
                let mut items = vec![
                    menu_action(
                        "monitor-pin",
                        t(if pinned {
                            "Unpin process"
                        } else {
                            "Pin process"
                        }),
                        "pin",
                        true,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !this.pinned.remove(&id) {
                            this.pinned.insert(id.clone());
                        }
                        this.close_menu(window, cx);
                    })),
                    menu_action(
                        "monitor-copy-name",
                        t("Copy process name"),
                        "copy",
                        true,
                        theme,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.close_menu(window, cx);
                        this.copy(name.clone(), cx);
                    })),
                    menu_action("monitor-copy-pid", t("Copy PID"), "copy", true, theme).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.close_menu(window, cx);
                            this.copy(pid.to_string(), cx);
                        }),
                    ),
                ];
                items.extend(
                    [Action::Terminate, Action::ForceQuit]
                        .into_iter()
                        .map(|action| {
                            let process = process.clone();
                            menu_action(
                                action_label(action),
                                t(action_label(action)),
                                "debug-stop",
                                can_signal,
                                theme,
                            )
                            .when(can_signal, |el| {
                                el.on_click(cx.listener(move |this, _, window, cx| {
                                    this.confirm(process.clone(), action, window, cx)
                                }))
                            })
                        }),
                );
                items
            }
        };
        let separator = if matches!(menu, Menu::Columns) { 6 } else { 3 };
        let enabled = self.enabled_menu_items();
        let height = rows.len() as f32 * 26. + 19.;
        let menu =
            div()
                .flex()
                .flex_col()
                .p(px(4.))
                .children(rows.into_iter().enumerate().flat_map(|(index, row)| {
                    let divider = (index == separator).then(|| {
                        div()
                            .h(px(1.))
                            .my(px(4.))
                            .bg(rgb(theme.line))
                            .into_any_element()
                    });
                    divider.into_iter().chain(std::iter::once(
                        row.when(enabled.contains(&index), |el| {
                            el.track_focus(&self.menu_items[index])
                        })
                        .focus_visible(move |el| el.bg(rgb(theme.raised)))
                        .into_any_element(),
                    ))
                }));
        Some(
            self.popup(*origin, 206., height, theme, window, cx, menu)
                .into_any_element(),
        )
    }

    fn enabled_menu_items(&self) -> Vec<usize> {
        match self.menu.as_ref().map(|(menu, _)| menu) {
            Some(Menu::Columns) => {
                let show_all = self
                    .visibility
                    .hidden_columns
                    .into_iter()
                    .any(|hidden| hidden);
                (1..=if show_all { 6 } else { 5 }).collect()
            }
            Some(Menu::Process(process)) => {
                let can_signal = self
                    .processes
                    .iter()
                    .any(|p| p.identity == process.identity && p.can_signal);
                (0..=if can_signal { 4 } else { 2 }).collect()
            }
            None => Vec::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn popup(
        &self,
        point: Point<Pixels>,
        width: f32,
        height: f32,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
        body: Div,
    ) -> impl IntoElement {
        let viewport = window.viewport_size();
        let width = px(width).min((viewport.width - px(16.)).max(px(0.)));
        let x = point
            .x
            .min((viewport.width - width - px(8.)).max(px(4.)))
            .max(px(4.));
        let y = if point.y + px(height + 8.) < viewport.height {
            point.y + px(4.)
        } else {
            (point.y - px(height + 4.)).max(px(4.))
        };
        deferred(
            anchored().position(gpui::point(px(0.), px(0.))).child(
                div()
                    .id("monitor-popover-layer")
                    .w(viewport.width)
                    .h(viewport.height)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.kpi_detail = None;
                            this.close_menu(window, cx);
                        }),
                    )
                    .child(
                        div()
                            .id("monitor-popover")
                            .when(self.menu.is_some(), |el| {
                                el.role(Role::Menu).on_key_down(cx.listener(
                                    |this, event: &KeyDownEvent, window, cx| {
                                        let forward = match event.keystroke.key.as_str() {
                                            "tab" => {
                                                this.close_menu(window, cx);
                                                return;
                                            }
                                            "down" => true,
                                            "up" => false,
                                            _ => return,
                                        };
                                        let items = this.enabled_menu_items();
                                        let focused = items
                                            .iter()
                                            .position(|&i| this.menu_items[i].is_focused(window));
                                        if let Some(next) = next_menu_item(&items, focused, forward)
                                        {
                                            this.menu_items[next].focus(window, cx);
                                        }
                                        cx.stop_propagation();
                                    },
                                ))
                            })
                            .absolute()
                            .left(x)
                            .top(y)
                            .w(width)
                            .occlude()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.panel))
                            .shadow_lg()
                            .text_size(ui_text(12.))
                            .text_color(rgb(theme.text))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(body)
                            .menu_in("monitor-popover-in"),
                    ),
            ),
        )
        .with_priority(3)
    }
}

fn next_menu_item(items: &[usize], focused: Option<usize>, forward: bool) -> Option<usize> {
    let last = items.len().checked_sub(1)?;
    let next = match (focused, forward) {
        (Some(index), true) if index < last => index + 1,
        (Some(index), false) if index > 0 => index - 1,
        (_, true) => 0,
        (_, false) => last,
    };
    items.get(next).copied()
}

#[cfg(test)]
mod tests {
    use super::next_menu_item;

    #[test]
    fn keyboard_menu_wraps_and_ignores_disabled_items() {
        let available = [1, 2, 3, 5];
        assert_eq!(next_menu_item(&available, Some(3), true), Some(1));
        assert_eq!(next_menu_item(&available, Some(0), false), Some(5));
        assert_eq!(next_menu_item(&available, Some(2), true), Some(5));
        assert_eq!(next_menu_item(&[], None, true), None);
    }
}
