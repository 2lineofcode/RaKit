use crate::ui::{HandleLine, resize_handle};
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
        /// How far the table stuck out of its card when the drag began.
        overflow: u32,
    },
}

/// The name column stays at least this wide while the others can still give way.
const NAME_COLUMN: u16 = 200;

/// Make the shown columns fill `width` exactly. Saved widths may come from a
/// much wider window, where they would push every number off the screen.
fn fit_columns(mut widths: [u16; 6], visible: [bool; 6], width: f32) -> [u16; 6] {
    let width = width.max(0.) as u32;
    for (column, floor) in widths.iter_mut().zip(MIN_COLUMNS) {
        *column = (*column).max(floor);
    }
    let total = |widths: &[u16; 6]| {
        (0..6)
            .filter(|&i| visible[i])
            .map(|i| u32::from(widths[i]))
            .sum::<u32>()
    };
    let give = |column: &mut u16, floor: u16, over: u32| {
        let spare = u32::from(column.saturating_sub(floor)).min(over);
        *column -= spare as u16;
    };
    // The name gives way first, then the numbers, then the name again.
    let over = total(&widths).saturating_sub(width);
    give(&mut widths[0], NAME_COLUMN, over);
    let over = total(&widths).saturating_sub(width);
    if over > 0 {
        let spare: u32 = (1..6)
            .filter(|&i| visible[i])
            .map(|i| u32::from(widths[i].saturating_sub(MIN_COLUMNS[i])))
            .sum();
        for i in (1..6).filter(|&i| visible[i]) {
            let own = u32::from(widths[i].saturating_sub(MIN_COLUMNS[i]));
            let part = (over * own).div_ceil(spare.max(1));
            give(&mut widths[i], MIN_COLUMNS[i], part);
        }
    }
    let over = total(&widths).saturating_sub(width);
    give(&mut widths[0], MIN_COLUMNS[0], over);
    let room = width.saturating_sub(total(&widths));
    widths[0] = widths[0].saturating_add(room.min(u32::from(u16::MAX)) as u16);
    widths
}

#[cfg(test)]
mod tests {
    use super::{MIN_COLUMNS, fit_columns};
    use crate::{prefs::Prefs, system_monitor::Monitor};
    use gpui::{Modifiers, MouseButton, TestAppContext, point, px, size};
    use rakit_core::{DataDir, settings::Settings};

    #[gpui::test]
    fn dragging_a_divider_moves_that_boundary(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Settings::default()));
        });
        cx.executor().allow_parking();
        let (view, cx) = cx.add_window_view(|window, cx| Monitor::new(data, window, cx));
        view.update(cx, |view, _| view.visibility.show_kpi = false);
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        // Let the sidebar finish sliding away; it is timed by the wall clock.
        std::thread::sleep(std::time::Duration::from_millis(250));
        // A small window, where every column starts at or near its narrowest.
        for (window_width, column, step) in [
            (734., 0, 120.),
            (734., 0, -120.),
            (734., 0, 60.),
            (734., 0, -60.),
            (734., 1, 60.),
            (734., 2, 50.),
            (1200., 4, 40.),
            (1200., 3, -30.),
        ] {
            cx.simulate_resize(size(px(window_width), px(530.)));
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            let selector: &'static str =
                Box::leak(format!("monitor-divider-{column}").into_boxed_str());
            let from = cx.debug_bounds(selector).expect("divider").center();
            cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
            for part in 1..=10 {
                let wanted = step * part as f32 / 10.;
                let to = point(from.x + px(wanted), from.y);
                cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
                cx.update(|window, _| window.refresh());
                cx.run_until_parked();
                let now = cx.debug_bounds(selector).expect("divider").center();
                let moved = f32::from(now.x - from.x);
                let widths = view.read_with(cx, |view, _| view.widths.columns);
                assert!(
                    (moved - wanted).abs() <= 1.,
                    "column {column} at {window_width}: wanted {wanted}, moved {moved}, {widths:?}"
                );
            }
            let end = point(from.x + px(step), from.y);
            cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
            // Undoing a drag leaves no column pushed out of view.
            if (window_width, column, step) == (734., 0, -120.) {
                let total: u32 = view.read_with(cx, |view, _| {
                    view.widths
                        .columns
                        .expect("resized")
                        .map(u32::from)
                        .iter()
                        .sum()
                });
                assert!(total <= 734, "still overflowing: {total}");
            }
        }
    }

    #[gpui::test]
    fn a_lost_release_does_not_leave_the_divider_stuck(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Settings::default()));
        });
        cx.executor().allow_parking();
        let (view, cx) = cx.add_window_view(|window, cx| Monitor::new(data, window, cx));
        cx.simulate_resize(size(px(1200.), px(530.)));
        cx.run_until_parked();
        let from = cx
            .debug_bounds("monitor-divider-0")
            .expect("divider")
            .center();
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        // No mouse up: the next move arrives with no button held.
        let away = point(from.x + px(90.), from.y);
        cx.simulate_mouse_move(away, None, Modifiers::default());
        view.read_with(cx, |view, _| {
            assert!(view.resize.is_none());
            assert!(view.widths.columns.is_none());
        });
    }

    #[gpui::test]
    fn cmd_b_toggles_the_sidebar(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            let keys = rakit_core::keybindings::parse(None);
            cx.bind_keys(crate::workspace::bindings(&keys, cx));
            cx.set_global(Prefs::new(Settings::default()));
        });
        cx.executor().allow_parking();
        let (view, cx) = cx.add_window_view(|window, cx| Monitor::new(data, window, cx));
        cx.run_until_parked();
        view.update_in(cx, |view, window, cx| {
            view.layout_ready = true;
            view.focus_page(window, cx);
        });
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        for shown in [false, true] {
            cx.simulate_keystrokes("cmd-b");
            view.read_with(cx, |view, _| assert_eq!(view.visibility.show_kpi, shown));
        }
    }

    #[test]
    fn saved_widths_never_push_columns_off_screen() {
        let shown = [true; 6];
        for width in [640., 700., 900., 1400.] {
            let fitted = fit_columns([1600, 77, 77, 108, 59, 84], shown, width);
            let total: u32 = fitted.iter().map(|&w| u32::from(w)).sum();
            assert!(total.abs_diff(width as u32) <= 5, "{width}: {total}");
            assert!(fitted.iter().zip(MIN_COLUMNS).all(|(&w, min)| w >= min));
        }
    }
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
        let widths = self.widths.columns.unwrap_or(DEFAULT_COLUMNS);
        let visible = std::array::from_fn(|i| self.column_visible(i));
        if !self.resized {
            return fit_columns(widths, visible, width);
        }
        // Widths set by hand stay, even when the table has to scroll for them.
        let mut widths: [u16; 6] = std::array::from_fn(|i| widths[i].max(MIN_COLUMNS[i]));
        let total: f32 = (0..6)
            .filter(|&i| visible[i])
            .map(|i| f32::from(widths[i]))
            .sum();
        widths[0] = widths[0].saturating_add((width - total).max(0.) as u16);
        widths
    }

    fn column_visible(&self, index: usize) -> bool {
        index == 0 || !self.visibility.hidden_columns[index - 1]
    }

    /// Move the boundary after column `left`. Columns on the way give up their
    /// spare room. Past that, dragging right widens the table instead of stopping.
    fn resize_columns(
        &mut self,
        mut widths: [u16; 6],
        left: usize,
        right: usize,
        overflow: u32,
        delta: f32,
    ) {
        let delta = delta.round() as i32;
        let givers: Vec<usize> = if delta > 0 {
            (right..6).filter(|&i| self.column_visible(i)).collect()
        } else {
            (0..=left)
                .rev()
                .filter(|&i| self.column_visible(i))
                .collect()
        };
        let mut wanted = delta.unsigned_abs();
        let mut taken = 0;
        for i in givers {
            let part = u32::from(widths[i].saturating_sub(MIN_COLUMNS[i])).min(wanted);
            widths[i] -= part as u16;
            wanted -= part;
            taken += part;
        }
        let grows = if delta > 0 { left } else { right };
        let gained = if delta > 0 {
            delta.unsigned_abs()
        } else {
            // Bring columns that were pushed out of view back before widening.
            taken.saturating_sub(overflow)
        };
        widths[grows] = widths[grows]
            .saturating_add(gained.min(16384) as u16)
            .min(16384);
        self.resized = true;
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
                overflow,
            }) => self.resize_columns(widths, left, right, overflow, x - origin),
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
        resize_handle(
            "monitor-kpi-divider",
            Axis::Horizontal,
            HandleLine::Gap,
            false,
            theme,
        )
        .h_full()
        .aria_label(t("Resize system metrics"))
        .track_focus(&focus)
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
        self.resized = true;
        self.widths.columns = Some(widths);
        self.save_columns(cx);
        cx.notify();
    }

    fn column_divider(
        &self,
        widths: [u16; 6],
        left: usize,
        right: usize,
        overflow: u32,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let focus = self.column_focus[left].clone();
        resize_handle(
            ("monitor-column-divider", left),
            Axis::Horizontal,
            HandleLine::End,
            matches!(self.resize, Some(Resize::Columns { left: moving, .. }) if moving == left),
            theme,
        )
        .track_focus(&focus)
        .debug_selector(move || format!("monitor-divider-{left}"))
        .aria_label(t(COLUMNS[left]))
        .absolute()
        .right_0()
        .top_0()
        .bottom_0()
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
                        overflow,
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
                        overflow,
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
        let overflow = (content_width - (width - 2.)).max(0.) as u32;
        let header = div()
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
                                .h(px(34.))
                                .w(px(content_width))
                                .border_b_1()
                                .border_color(rgba((theme.line << 8) | 0x80));
                            match tree.rows[i] {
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
                                        .when(is_pinned, |el| {
                                            el.bg(rgba((theme.accent << 8) | 0x10))
                                        })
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
                                                    .on_children_prepainted(
                                                        move |children, _, _| {
                                                            if let Some(name) = children.first() {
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
                                                .when(
                                                    column == 5
                                                        && process.status == Some(Status::Running),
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
                                                                            (value as f32 / 100.)
                                                                                .clamp(0., 1.),
                                                                        ))
                                                                        .rounded(px(2.))
                                                                        .bg(rgb(usage.unwrap_or(
                                                                            theme.accent,
                                                                        ))),
                                                                ),
                                                        )
                                                    },
                                                )
                                                .child(
                                                    div()
                                                        .truncate()
                                                        // Heavy use stands out on the value itself.
                                                        .when_some(
                                                            usage.filter(|_| !exited),
                                                            |el, color| {
                                                                el.px(px(7.))
                                                                    .rounded_full()
                                                                    .bg(rgba((color << 8) | 0x2e))
                                                                    .text_color(rgb(theme.heading))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                            },
                                                        )
                                                        .child(cell_value(process, column)),
                                                )
                                        }))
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
            .rounded(px(crate::ui::CARD_RADIUS))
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
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(ui_text(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.heading))
                                    .child(t("Processes")),
                            )
                            .when(self.has_process_sample, |el| {
                                el.child(
                                    div()
                                        .rounded_full()
                                        .bg(rgb(theme.control))
                                        .min_w(px(20.))
                                        .px(px(7.))
                                        .text_center()
                                        .text_size(ui_text(10.))
                                        .text_color(rgb(theme.muted))
                                        .child(ui::grouped(tree.count)),
                                )
                            }),
                    )
                    .child(
                        ui::search_box(&self.search, "Search processes", theme, window, cx)
                            .w(px(240.)),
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

pub(super) fn cell_value(p: &Process, column: usize) -> String {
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
