use super::*;

impl Monitor {
    fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.toggled.remove(id) {
            self.toggled.insert(id.to_string());
        }
        cx.notify();
    }

    pub(super) fn process_rows(
        &self,
        rows: Vec<Row>,
        searching: bool,
        layout: TableLayout,
        theme: Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let TableLayout {
            columns,
            widths,
            content_width,
        } = layout;
        if rows.is_empty() {
            if !self.has_process_sample {
                ui::loading(t("Collecting process samples…"), theme).into_any_element()
            } else {
                div()
                    .p(px(16.))
                    .text_color(rgb(theme.muted))
                    .child(t(if !searching {
                        "No readable processes."
                    } else {
                        "No matching processes."
                    }))
                    .into_any_element()
            }
        } else {
            let weak = cx.entity().downgrade();
            let processes = self.processes.clone();
            let images = self.images.clone();
            let selected = self.selected.clone();
            let pinned = self.pinned.clone();

            let ram = self.snapshot.as_ref().and_then(|s| s.system.ram_total);
            uniform_list("monitor-processes", rows.len(), move |range, window, cx| {
                range
                    .map(|i| {
                        let weak = weak.clone();
                        let row = div()
                            .id(("monitor-process", i))
                            .flex()
                            .items_center()
                            .h(px(34.))
                            .w(px(content_width))
                            .border_b_1()
                            .border_color(rgba((theme.line << 8) | 0x80));
                        match rows[i] {
                            Row::Group { group, count, open } => row
                                .gap(px(3.))
                                .px(px(12.))
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.muted))
                                .when(!searching, |el| {
                                    el.child(
                                        disclosure(
                                            ("monitor-group", group),
                                            t(GROUPS[group]),
                                            open,
                                            theme,
                                        )
                                        .on_click(
                                            move |_, _, cx| {
                                                let _ = weak.update(cx, |this, cx| {
                                                    this.toggle(GROUPS[group], cx)
                                                });
                                            },
                                        ),
                                    )
                                })
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                                    "{} ({})",
                                    t(GROUPS[group]),
                                    ui::grouped(count)
                                ))),
                            Row::Process {
                                index,
                                depth,
                                branch,
                                open,
                            } => {
                                let process = &processes[index];
                                let id = process.identity.clone();
                                let key = SharedString::from(format!("monitor-row-focus:{id}"));
                                let focus = window
                                    .use_keyed_state(key, cx, |_, cx| {
                                        cx.focus_handle().tab_stop(true)
                                    })
                                    .read(cx)
                                    .clone();
                                let menu_focus = focus.clone();
                                let anchor = Rc::new(Cell::new(Point::default()));
                                let layout_anchor = anchor.clone();
                                let left_menu = weak.clone();
                                let left_process = process.clone();
                                let left_focus = focus.clone();
                                let select = weak.clone();
                                let click_process = process.clone();
                                let context = weak.clone();
                                let context_process = process.clone();
                                let keyboard = weak.clone();
                                let keyboard_process = process.clone();
                                let toggle_id = id.clone();
                                let is_selected = selected.as_ref() == Some(&id);
                                let is_pinned = pinned.contains(&id);
                                let exited = process.status == Some(Status::Exited);
                                row.track_focus(&focus)
                                    .role(Role::Row)
                                    .aria_label(rakit_core::i18n::tf(
                                        "Details for {0}",
                                        &[&process.name],
                                    ))
                                    .aria_selected(is_selected)
                                    .aria_keyshortcuts("Shift+F10")
                                    .when(is_pinned, |el| el.bg(rgba((theme.accent << 8) | 0x10)))
                                    .when(exited, |el| el.bg(rgba((theme.error << 8) | 41)))
                                    .when(is_selected, |el| el.bg(rgb(theme.accent_soft)))
                                    .focus_visible(move |el| el.bg(rgb(theme.raised)))
                                    .hover(move |el| el.bg(rgba((theme.heading << 8) | 0x0c)))
                                    .on_click(move |event, window, cx| {
                                        if event.modifiers().control {
                                            return;
                                        }
                                        focus.focus(window, cx);
                                        let _ = select.update(cx, |this, cx| {
                                            this.selected = Some(click_process.identity.clone());
                                            if event.is_keyboard() || event.click_count() == 2 {
                                                this.open_details(
                                                    click_process.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                            cx.notify();
                                        });
                                    })
                                    .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                                        if event.modifiers.control {
                                            left_focus.focus(window, cx);
                                            let _ = left_menu.update(cx, |this, cx| {
                                                this.open_menu(
                                                    Menu::Process(left_process.clone()),
                                                    event.position,
                                                    window,
                                                    cx,
                                                );
                                            });
                                        }
                                    })
                                    .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                                        menu_focus.focus(window, cx);
                                        let _ = context.update(cx, |this, cx| {
                                            this.open_menu(
                                                Menu::Process(context_process.clone()),
                                                event.position,
                                                window,
                                                cx,
                                            );
                                        });
                                    })
                                    .on_key_down(move |event, window, cx| {
                                        let _ = keyboard.update(cx, |this, cx| {
                                            if context_key(event) {
                                                this.open_menu(
                                                    Menu::Process(keyboard_process.clone()),
                                                    anchor.get(),
                                                    window,
                                                    cx,
                                                );
                                            } else if branch
                                                && !searching
                                                && matches!(
                                                    event.keystroke.key.as_str(),
                                                    "left" | "right"
                                                )
                                            {
                                                this.toggle(&keyboard_process.identity, cx);
                                            } else {
                                                return;
                                            }
                                            cx.stop_propagation();
                                        });
                                    })
                                    .children(columns.iter().map(|&column| {
                                        let cell = div()
                                            .flex()
                                            .items_center()
                                            .h_full()
                                            .min_w_0()
                                            .flex_none()
                                            .w(px(f32::from(widths[column])))
                                            .px(px(12.));
                                        if column == 0 {
                                            let icon_element = images.get(&id).map_or_else(
                                                || {
                                                    icon("window", 16., theme.muted)
                                                        .into_any_element()
                                                },
                                                |image| {
                                                    img(image.clone())
                                                        .size(px(16.))
                                                        .flex_none()
                                                        .into_any_element()
                                                },
                                            );
                                            let toggle = weak.clone();
                                            let toggle_id = toggle_id.clone();
                                            let anchor = layout_anchor.clone();
                                            return cell
                                                .on_children_prepainted(move |children, _, _| {
                                                    if let Some(name) = children.first() {
                                                        anchor.set(
                                                            name.bottom_left()
                                                                + point(px(0.), px(4.)),
                                                        );
                                                    }
                                                })
                                                .child(
                                                    div()
                                                        .flex()
                                                        .min_w_0()
                                                        .w_full()
                                                        .items_center()
                                                        .gap(px(4.))
                                                        .pl(px((depth as f32 * 16.)
                                                            .min(f32::from(widths[0]) * 0.4)))
                                                        .child(if branch && !searching {
                                                            disclosure(
                                                                ("monitor-branch", i),
                                                                &process.name,
                                                                open,
                                                                theme,
                                                            )
                                                            .on_click(move |_, _, cx| {
                                                                cx.stop_propagation();
                                                                let _ = toggle.update(
                                                                    cx,
                                                                    |this, cx| {
                                                                        this.toggle(&toggle_id, cx)
                                                                    },
                                                                );
                                                            })
                                                            .into_any_element()
                                                        } else {
                                                            div()
                                                                .w(px(20.))
                                                                .flex_none()
                                                                .into_any_element()
                                                        })
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .min_w_0()
                                                                .gap(px(8.))
                                                                .child(icon_element)
                                                                .child(
                                                                    div()
                                                                        .truncate()
                                                                        .text_color(rgb(
                                                                            if exited {
                                                                                theme.error
                                                                            } else {
                                                                                theme.text
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            process.name.clone(),
                                                                        ),
                                                                )
                                                                .when(is_pinned, |el| {
                                                                    el.child(icon(
                                                                        "pin",
                                                                        13.,
                                                                        theme.accent,
                                                                    ))
                                                                }),
                                                        ),
                                                );
                                        }
                                        metric_cell(cell, process, column, ram, exited, theme)
                                    }))
                            }
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .track_scroll(&self.scroll)
            .w(px(content_width))
            .flex_1()
            .min_h_0()
            .into_any_element()
        }
    }
}
fn disclosure(id: impl Into<ElementId>, name: &str, open: bool, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(20.))
        .h(px(24.))
        .tab_index(0)
        .role(Role::Button)
        .aria_expanded(open)
        .aria_label(rakit_core::i18n::tf(
            if open { "Collapse {0}" } else { "Expand {0}" },
            &[name],
        ))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |el| el.bg(rgb(theme.raised)))
        .child(icon(
            if open {
                "chevron-down"
            } else {
                "chevron-right"
            },
            15.,
            theme.muted,
        ))
}

fn tone(value: f64, warning: f64, error: f64, theme: Theme) -> Option<u32> {
    if value >= error {
        Some(theme.error)
    } else if value >= warning {
        Some(theme.warning)
    } else {
        None
    }
}

fn metric_cell(
    cell: Div,
    process: &Process,
    column: usize,
    ram: Option<u64>,
    exited: bool,
    theme: Theme,
) -> Div {
    let usage = match column {
        1 => process
            .memory_bytes
            .zip(ram)
            .map(|(a, b)| a as f64 * 100. / b as f64)
            .and_then(|v| tone(v, 5., 15., theme)),
        2 => process.cpu.and_then(|v| tone(v, 10., 50., theme)),
        3 => process.energy_impact.and_then(|v| tone(v, 10., 30., theme)),
        _ => None,
    };
    cell.when(column != 5, |el| el.justify_end())
        .text_color(rgb(if exited { theme.error } else { theme.secondary }))
        .when(
            column == 5 && process.status == Some(Status::Running),
            |el| el.font_weight(FontWeight::BOLD),
        )
        .when_some(process.cpu.filter(|_| column == 2), |el, value| {
            el.gap(px(8.)).child(
                div()
                    .w(px(36.))
                    .max_w(relative(0.42))
                    .h(px(4.))
                    .rounded(px(2.))
                    .bg(rgb(theme.control))
                    .when(exited, |meter| meter.opacity(0.4))
                    .child(
                        div()
                            .h_full()
                            .w(relative((value as f32 / 100.).clamp(0., 1.)))
                            .rounded(px(2.))
                            .bg(rgb(usage.unwrap_or(theme.accent))),
                    ),
            )
        })
        .child(
            div()
                .truncate()
                // Heavy use stands out on the value itself.
                .when_some(usage.filter(|_| !exited), |el, color| {
                    el.px(px(7.))
                        .rounded_full()
                        .bg(rgba((color << 8) | 0x2e))
                        .text_color(rgb(theme.heading))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .child(cell_value(process, column)),
        )
}
