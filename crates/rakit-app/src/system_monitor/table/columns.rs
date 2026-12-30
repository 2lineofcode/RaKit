use super::*;

/// The name column stays at least this wide while the others can still give way.
const NAME_COLUMN: u16 = 200;

/// Make the shown columns fill `width` exactly. Saved widths may come from a
/// much wider window, where they would push every number off the screen.
pub(super) fn fit_columns(mut widths: [u16; 6], visible: [bool; 6], width: f32) -> [u16; 6] {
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

impl Monitor {
    pub(super) fn column_widths(&self, width: f32) -> [u16; 6] {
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

    pub(super) fn column_visible(&self, index: usize) -> bool {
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

    pub(in crate::system_monitor) fn resize_move(
        &mut self,
        position: Pixels,
        cx: &mut Context<Self>,
    ) {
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

    pub(in crate::system_monitor) fn resize_end(&mut self, cx: &mut Context<Self>) {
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

    pub(in crate::system_monitor) fn kpi_divider(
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

    pub(super) fn column_divider(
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
}
