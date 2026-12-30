mod columns;
mod header;
mod rows;
use crate::ui::{HandleLine, resize_handle};
use std::cell::Cell;

use super::{
    metrics::{memory, number},
    tree::{self, COLUMNS, GROUPS, Row},
    *,
};
use crate::network::ui;

struct TableLayout {
    columns: Vec<usize>,
    widths: [u16; 6],
    content_width: f32,
}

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
        let layout = TableLayout {
            columns,
            widths,
            content_width,
        };
        let header = self.table_header(&layout, overflow, theme, cx);
        let body = self.process_rows(tree.rows, !query.is_empty(), layout, theme, cx);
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
                                    crate::ui::button("monitor-layout-retry", t("Retry"), theme)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if this.layout_ready {
                                                this.write_layout(cx);
                                            } else {
                                                this.load_layout(cx);
                                            }
                                        })),
                                )
                            }),
                    )
                },
            )
    }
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

fn context_key(event: &KeyDownEvent) -> bool {
    matches!(event.keystroke.key.as_str(), "context-menu" | "menu")
        || (event.keystroke.key == "f10" && event.keystroke.modifiers.shift)
}

#[cfg(test)]
mod tests {
    use super::{MIN_COLUMNS, columns::fit_columns};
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
