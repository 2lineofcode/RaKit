use std::cell::Cell;

use super::{
    metrics::{memory, number},
    tree::{self, COLUMNS, GROUPS, Row},
    *,
};
use crate::network::ui;

#[derive(Clone)]
pub(super) enum Menu {
    Columns,
    Process(Process),
}

#[derive(Clone, Copy)]
pub(super) enum Resize {
    Kpi {
        origin: f32,
        initial: f32,
        max: f32,
    },
    Columns {
        origin: f32,
        widths: [u16; 6],
        left: usize,
        right: usize,
    },
}

impl Monitor {
    fn open_menu(
        &mut self,
        menu: Menu,
        point: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.menu_return_focus = window.focused(cx);
        let first = if matches!(menu, Menu::Columns) { 1 } else { 0 };
        self.menu_items[first].focus(window, cx);
        self.kpi_detail = None;
        self.menu = Some((menu, point));
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(previous) = self.menu_return_focus.take() {
            if previous.is_rendered(window) {
                previous.focus(window, cx);
            } else {
                self.focus(window, cx);
            }
        }
        cx.notify();
    }

    fn column_widths(&self, width: f32) -> [u16; 6] {
        let mut widths = self.widths.columns.unwrap_or(DEFAULT_COLUMNS);
        let total: u16 = widths
            .iter()
            .enumerate()
            .filter(|(i, _)| self.column_visible(*i))
            .map(|(_, width)| *width)
            .fold(0, u16::saturating_add);
        if width > f32::from(total) {
            widths[0] = widths[0].saturating_add((width - f32::from(total)) as u16);
        }
        widths
    }

    fn column_visible(&self, index: usize) -> bool {
        index == 0 || !self.visibility.hidden_columns[index - 1]
    }

    fn resize_columns(&mut self, mut widths: [u16; 6], left: usize, right: usize, delta: f32) {
        let lower = (f32::from(MIN_COLUMNS[left]) - f32::from(widths[left])).min(0.);
        let upper = (f32::from(widths[right]) - f32::from(MIN_COLUMNS[right])).max(0.);
        let delta = delta.round().clamp(lower, upper);
        widths[left] = (f32::from(widths[left]) + delta) as u16;
        widths[right] = (f32::from(widths[right]) - delta) as u16;
        self.widths.columns = Some(widths);
    }

    pub(super) fn resize_move(&mut self, position: Pixels, cx: &mut Context<Self>) {
        let x = f32::from(position);
        match self.resize {
            Some(Resize::Kpi {
                origin,
                initial,
                max,
            }) => {
                self.widths.kpi_width = Some(
                    (initial + x - origin)
                        .round()
                        .clamp(160_f32.min(max).max(1.), max.max(1.)) as u16,
                );
            }
            Some(Resize::Columns {
                origin,
                widths,
                left,
                right,
            }) => self.resize_columns(widths, left, right, x - origin),
            None => return,
        }
        cx.notify();
    }

    pub(super) fn resize_end(&mut self, cx: &mut Context<Self>) {
        match self.resize.take() {
            Some(Resize::Kpi { .. }) => {
                self.persist(Some(WidthChange::Kpi(self.widths.kpi_width)), cx)
            }
            Some(Resize::Columns { .. }) => self.save_columns(cx),
            None => return,
        }
        cx.notify();
    }

    fn save_columns(&mut self, cx: &mut Context<Self>) {
        if let Some(widths) = self.widths.columns {
            self.persist(Some(WidthChange::Columns(widths)), cx);
        }
    }

    pub(super) fn kpi_divider(
        &self,
        width: f32,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let focus = self.kpi_focus.clone();
        let initial = self.kpi_width(width);
        let max = (width - 437.).clamp(0., 360.);
        div()
            .id("monitor-kpi-divider")
            .w(px(5.))
            .h_full()
            .flex_none()
            .cursor_col_resize()
            .role(Role::Splitter)
            .aria_label(t("Resize system metrics"))
            .track_focus(&focus)
            .hover(move |el| el.bg(rgb(theme.accent_soft)))
            .focus_visible(move |el| el.bg(rgb(theme.accent)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    focus.focus(window, cx);
                    this.kpi_detail = None;
                    if event.click_count == 2 {
                        this.widths.kpi_width = None;
                        this.persist(Some(WidthChange::Kpi(None)), cx);
                    } else {
                        this.resize = Some(Resize::Kpi {
                            origin: f32::from(event.position.x),
                            initial,
                            max,
                        });
                    }
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let min = 160_f32.min(max).max(1.);
                let next = match event.keystroke.key.as_str() {
                    "left" => initial - 10.,
                    "right" => initial + 10.,
                    "home" => min,
                    "end" => max,
                    _ => return,
                };
                let next = Some(next.clamp(min, max.max(1.)) as u16);
                this.widths.kpi_width = next;
                this.persist(Some(WidthChange::Kpi(next)), cx);
                cx.stop_propagation();
                cx.notify();
            }))
    }

    fn fit_column(
        &mut self,
        mut widths: [u16; 6],
        left: usize,
        right: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = self.search.read(cx).value().to_lowercase();
        let tree = tree::build(
            &self.processes,
            search.trim(),
            &self.toggled,
            &self.pinned,
            self.sort,
        );
        let measure = |value: String| {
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
                        value.into(),
                        px(ui_text(12.).0 * f32::from(window.rem_size())),
                        &[run],
                        None,
                    )
                    .width,
            )
        };
        let mut fitted = measure(t(COLUMNS[left]).to_string()) + 40.;
        for row in tree.rows {
            if let Row::Process { index, depth, .. } = row {
                let process = &self.processes[index];
                let extra = match left {
                    0 => {
                        47. + depth as f32 * 16.
                            + if self.pinned.contains(&process.identity) {
                                21.
                            } else {
                                0.
                            }
                    }
                    2 if process.cpu.is_some() => 44.,
                    _ => 0.,
                };
                fitted = fitted.max(measure(cell_value(process, left)) + 24. + extra);
            }
        }
        let target = (fitted.ceil() as u16).clamp(MIN_COLUMNS[left], 16384);
        widths[right] = (i32::from(widths[right]) + i32::from(widths[left]) - i32::from(target))
            .clamp(i32::from(MIN_COLUMNS[right]), 16384) as u16;
        widths[left] = target;
        self.widths.columns = Some(widths);
        self.save_columns(cx);
        cx.notify();
    }

    fn column_divider(
        &self,
        widths: [u16; 6],
        left: usize,
        right: usize,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let focus = self.column_focus[left].clone();
        div()
            .id(("monitor-column-divider", left))
            .track_focus(&focus)
            .role(Role::Splitter)
            .aria_label(t(COLUMNS[left]))
            .absolute()
            .right_0()
            .top_0()
            .bottom_0()
            .w(px(8.))
            .cursor_col_resize()
            .hover(move |el| el.bg(rgb(theme.accent_soft)))
            .focus_visible(move |el| el.bg(rgb(theme.accent_soft)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    focus.focus(window, cx);
                    if event.click_count == 2 {
                        this.fit_column(widths, left, right, window, cx);
                    } else {
                        this.resize = Some(Resize::Columns {
                            origin: f32::from(event.position.x),
                            widths,
                            left,
                            right,
                        });
                    }
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "left" | "right" => {
                        this.resize_columns(
                            widths,
                            left,
                            right,
                            if event.keystroke.key == "left" {
                                -10.
                            } else {
                                10.
                            },
                        );
                        this.save_columns(cx);
                        cx.notify();
                    }
                    "enter" => this.fit_column(widths, left, right, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
    }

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

    fn toggle(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.toggled.remove(id) {
            self.toggled.insert(id.to_string());
        }
        cx.notify();
    }

    pub(super) fn table(
        &self,
        width: f32,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let query = self.search.read(cx).value().to_lowercase();
        let query = query.trim();
        let tree = tree::build(
            &self.processes,
            query,
            &self.toggled,
            &self.pinned,
            self.sort,
        );
        let widths = self.column_widths(width - 2.);
        let columns: Vec<_> = (0..COLUMNS.len())
            .filter(|&i| self.column_visible(i))
            .collect();
        let content_width = columns.iter().map(|&i| f32::from(widths[i])).sum::<f32>();
        let header = div()
            .flex()
            .flex_none()
            .w(px(content_width))
            .h(px(25.))
            .bg(rgb(theme.control))
            .border_t_1()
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
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())
                            .build(window, cx)
                    })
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
                    .when(next.is_some(), |el| {
                        el.border_r_1().border_color(rgb(theme.line))
                    })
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
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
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
                        el.child(self.column_divider(widths, index, next, theme, cx))
                    })
            }));
        let body = if tree.rows.is_empty() {
            if !self.has_process_sample {
                ui::loading(t("Collecting process samples…"), theme).into_any_element()
            } else {
                div()
                    .p(px(16.))
                    .text_color(rgb(theme.muted))
                    .child(t(if query.is_empty() {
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
            let searching = !query.is_empty();
            let ram = self.snapshot.as_ref().and_then(|s| s.system.ram_total);
            uniform_list(
                "monitor-processes",
                tree.rows.len(),
                move |range, window, cx| {
                    range
                        .map(|i| {
                            let weak = weak.clone();
                            let row = div()
                                .id(("monitor-process", i))
                                .flex()
                                .items_center()
                                .h(px(32.))
                                .w(px(content_width))
                                .border_t_1()
                                .border_color(rgb(theme.line));
                            match tree.rows[i] {
                                Row::Group { group, count, open } => row
                                    .gap(px(3.))
                                    .px(px(12.))
                                    .bg(rgb(theme.control))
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
                                        .when(is_pinned, |el| el.bg(rgb(theme.accent_soft)))
                                        .when(exited, |el| el.bg(rgba((theme.error << 8) | 41)))
                                        .when(is_selected, |el| el.bg(rgb(theme.accent_soft)))
                                        .focus_visible(move |el| el.bg(rgb(theme.raised)))
                                        .hover(move |el| el.bg(rgb(theme.raised)))
                                        .on_click(move |event, window, cx| {
                                            if event.modifiers().control {
                                                return;
                                            }
                                            focus.focus(window, cx);
                                            let _ = select.update(cx, |this, cx| {
                                                this.selected =
                                                    Some(click_process.identity.clone());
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
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            move |event, window, cx| {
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
                                            },
                                        )
                                        .on_mouse_down(
                                            MouseButton::Right,
                                            move |event, window, cx| {
                                                menu_focus.focus(window, cx);
                                                let _ = context.update(cx, |this, cx| {
                                                    this.open_menu(
                                                        Menu::Process(context_process.clone()),
                                                        event.position,
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            },
                                        )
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
                                        .children(columns.iter().enumerate().map(
                                            |(position, &column)| {
                                                let cell = div()
                                                    .flex()
                                                    .items_center()
                                                    .h_full()
                                                    .min_w_0()
                                                    .flex_none()
                                                    .w(px(f32::from(widths[column])))
                                                    .px(px(12.))
                                                    .when(position + 1 < columns.len(), |el| {
                                                        el.border_r_1()
                                                            .border_color(rgb(theme.line))
                                                    });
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
                                                        .on_children_prepainted(
                                                            move |children, _, _| {
                                                                if let Some(name) = children.first()
                                                                {
                                                                    anchor.set(
                                                                        name.bottom_left()
                                                                            + point(px(0.), px(4.)),
                                                                    );
                                                                }
                                                            },
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .min_w_0()
                                                                .w_full()
                                                                .items_center()
                                                                .gap(px(4.))
                                                                .pl(px((depth as f32 * 16.).min(
                                                                    f32::from(widths[0]) * 0.4,
                                                                )))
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
                                                                                this.toggle(
                                                                                    &toggle_id, cx,
                                                                                )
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
                                                                                    process
                                                                                        .name
                                                                                        .clone(),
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
                                                let usage = match column {
                                                    1 => process
                                                        .memory_bytes
                                                        .zip(ram)
                                                        .map(|(a, b)| a as f64 * 100. / b as f64)
                                                        .and_then(|v| tone(v, 5., 15., theme)),
                                                    2 => process
                                                        .cpu
                                                        .and_then(|v| tone(v, 10., 50., theme)),
                                                    3 => process
                                                        .energy_impact
                                                        .and_then(|v| tone(v, 10., 30., theme)),
                                                    _ => None,
                                                };
                                                cell.when(column != 5, |el| el.justify_end())
                                                    .text_color(rgb(if exited {
                                                        theme.error
                                                    } else {
                                                        theme.secondary
                                                    }))
                                                    .when_some(
                                                        usage.filter(|_| !exited),
                                                        |el, color| {
                                                            el.bg(rgba((color << 8) | 46))
                                                                .text_color(rgb(theme.text))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                        },
                                                    )
                                                    .when(
                                                        column == 5
                                                            && process.status
                                                                == Some(Status::Running),
                                                        |el| el.font_weight(FontWeight::BOLD),
                                                    )
                                                    .when_some(
                                                        process.cpu.filter(|_| column == 2),
                                                        |el, value| {
                                                            el.gap(px(8.)).child(
                                                                div()
                                                                    .w(px(36.))
                                                                    .max_w(relative(0.42))
                                                                    .h(px(4.))
                                                                    .rounded(px(2.))
                                                                    .bg(rgb(theme.control))
                                                                    .when(exited, |meter| {
                                                                        meter.opacity(0.4)
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .h_full()
                                                                            .w(relative(
                                                                                (value as f32
                                                                                    / 100.)
                                                                                    .clamp(0., 1.),
                                                                            ))
                                                                            .rounded(px(2.))
                                                                            .bg(rgb(usage
                                                                                .unwrap_or(
                                                                                    theme.accent,
                                                                                ))),
                                                                    ),
                                                            )
                                                        },
                                                    )
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .child(cell_value(process, column)),
                                                    )
                                            },
                                        ))
                                }
                            }
                        })
                        .collect::<Vec<_>>()
                },
            )
            .track_scroll(&self.scroll)
            .w(px(content_width))
            .flex_1()
            .min_h_0()
            .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .rounded(px(8.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(icon("list", 16., theme.accent))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t("Processes")),
                            )
                            .when(self.has_process_sample, |el| {
                                el.child(
                                    div()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgb(theme.line))
                                        .bg(rgb(theme.control))
                                        .min_w(px(20.))
                                        .px(px(4.))
                                        .text_center()
                                        .text_size(ui_text(10.))
                                        .text_color(rgb(theme.muted))
                                        .child(ui::grouped(tree.count)),
                                )
                            }),
                    )
                    .child(
                        ui::search_box(&self.search, "Search processes", theme, window, cx)
                            .w(px(210.))
                            .bg(rgb(theme.surface)),
                    ),
            )
            .child(
                div()
                    .id("monitor-table-scroll")
                    .overflow_x_scroll()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(header)
                    .child(body),
            )
            .when_some(
                self.write_error.clone().or_else(|| self.notice.clone()),
                |el, message| {
                    el.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(12.))
                            .py(px(4.))
                            .text_color(rgb(theme.warning))
                            .child(rakit_core::i18n::translate(&message))
                            .when(!self.layout_ready || self.write_error.is_some(), |el| {
                                el.child(
                                    div()
                                        .id("monitor-layout-retry")
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.layout_ready {
                                                this.write_layout(cx);
                                            } else {
                                                this.load_layout(cx);
                                            }
                                        }))
                                        .child(t("Retry")),
                                )
                            }),
                    )
                },
            )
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

fn cell_value(p: &Process, column: usize) -> String {
    match column {
        0 => p.name.clone(),
        1 => memory(p.memory_bytes),
        2 => number(p.cpu, 1),
        3 => number(p.energy_impact, 1),
        4 => p.pid.to_string(),
        _ => p.status.map_or("—", |s| t(s.label())).into(),
    }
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

fn context_key(event: &KeyDownEvent) -> bool {
    matches!(event.keystroke.key.as_str(), "context-menu" | "menu")
        || (event.keystroke.key == "f10" && event.keystroke.modifiers.shift)
}
