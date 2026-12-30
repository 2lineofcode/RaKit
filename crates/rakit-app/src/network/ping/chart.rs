use super::*;

/// The last 60 probes, placed by time, with gaps and red marks for no reply.
pub(super) fn chart(state: &Snapshot, theme: Theme) -> Div {
    let card = super::drawer::card(theme);
    let samples: Vec<_> = state
        .samples
        .iter()
        .skip(state.samples.len().saturating_sub(60))
        .map(|sample| (sample.at, sample.latency_ms))
        .collect();
    let (Some(&(first, _)), Some(&(last, _))) = (samples.first(), samples.last()) else {
        return card
            .px(px(12.))
            .py(px(20.))
            .text_center()
            .text_color(rgb(theme.secondary))
            .child(t("No probes yet. Start ping to collect samples."));
    };
    let max = samples
        .iter()
        .filter_map(|(_, latency)| *latency)
        .fold(1.0, f64::max);
    let missed = samples.iter().any(|(_, latency)| latency.is_none());
    let count = samples.len();
    let plot = canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            // The legacy chart's 600×240 view box.
            let at = |x: f32, y: f32| {
                point(
                    bounds.origin.x + bounds.size.width * (x / 600.),
                    bounds.origin.y + bounds.size.height * (y / 240.),
                )
            };
            let mut grid = PathBuilder::stroke(px(1.)).dash_array(&[px(3.), px(4.)]);
            for y in [40., 120.] {
                grid.move_to(at(12., y));
                grid.line_to(at(588., y));
            }
            if let Ok(grid) = grid.build() {
                window.paint_path(grid, rgb(theme.raised));
            }
            window.paint_quad(fill(
                Bounds::new(at(12., 200.), size(bounds.size.width * 0.96, px(1.))),
                rgb(theme.control_border),
            ));
            let span = last.saturating_sub(first);
            let points: Vec<_> = samples
                .iter()
                .enumerate()
                .map(|(index, &(time, latency))| {
                    let ratio = if span > 0 {
                        time.saturating_sub(first) as f32 / span as f32
                    } else {
                        index as f32 / (count.max(2) - 1) as f32
                    };
                    let x = 12. + ratio * 576.;
                    (x, latency.map(|ms| 200. - (ms / max * 160.) as f32))
                })
                .collect();
            // A faint area under each unbroken run of replies.
            for run in points.split(|(_, y)| y.is_none()) {
                if run.len() < 2 {
                    continue;
                }
                let mut area = PathBuilder::fill();
                area.move_to(at(run[0].0, 200.));
                for &(x, y) in run {
                    area.line_to(at(x, y.unwrap_or(200.)));
                }
                area.line_to(at(run[run.len() - 1].0, 200.));
                area.close();
                if let Ok(area) = area.build() {
                    window.paint_path(area, ui::alpha(theme.accent, 0x22));
                }
            }
            let mut line = PathBuilder::stroke(px(1.6));
            let mut connected = false;
            let mut drawn = false;
            for &(x, y) in &points {
                match y {
                    Some(y) if connected => {
                        line.line_to(at(x, y));
                        drawn = true;
                    }
                    Some(y) => line.move_to(at(x, y)),
                    None => {}
                }
                connected = y.is_some();
            }
            if drawn && let Ok(line) = line.build() {
                window.paint_path(line, rgb(theme.accent));
            }
            for (index, &(x, y)) in points.iter().enumerate() {
                match y {
                    Some(y) => {
                        let radius = if index + 1 == points.len() { 2.5 } else { 1.6 };
                        let center = at(x, y);
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(center.x - px(radius), center.y - px(radius)),
                                    size(px(radius * 2.), px(radius * 2.)),
                                ),
                                rgb(theme.accent),
                            )
                            .corner_radii(px(radius)),
                        );
                    }
                    None => {
                        let mut cross = PathBuilder::stroke(px(1.4));
                        cross.move_to(at(x - 3., 216.));
                        cross.line_to(at(x + 3., 224.));
                        cross.move_to(at(x - 3., 224.));
                        cross.line_to(at(x + 3., 216.));
                        if let Ok(cross) = cross.build() {
                            window.paint_path(cross, rgb(theme.error));
                        }
                    }
                }
            }
        },
    )
    .flex_1()
    .h(px(140.));
    let scale = div()
        .flex()
        .flex_col()
        .items_end()
        .justify_between()
        .h(px(140.))
        .py(px(10.))
        .whitespace_nowrap()
        .child(latency(Some(max)))
        .child(latency(Some(max / 2.)))
        .child(latency(Some(0.)));
    card.px(px(12.))
        .py(px(10.))
        .text_size(ui_text(10.))
        .text_color(rgb(theme.secondary))
        .child(div().flex().gap(px(5.)).child(scale).child(plot))
        .child(
            div()
                .flex()
                .justify_between()
                .pl(px(44.))
                .child(clock(first))
                .when(first != last, |times| times.child(clock(last))),
        )
        .when(missed, |chart| {
            chart.child(
                div()
                    .pl(px(44.))
                    .mt(px(5.))
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.error))
                    .child(format!("× {}", t("No reply"))),
            )
        })
}
/// The time of day of a probe.
fn clock(at: u64) -> String {
    timestamp(i64::try_from(at).ok())
        .rsplit(' ')
        .next()
        .unwrap_or_default()
        .to_owned()
}
