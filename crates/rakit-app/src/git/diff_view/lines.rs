use super::*;

impl Frame {
    /// One side's visible lines with their number column.
    pub(super) fn side(
        &self,
        side: usize,
        panel: &WeakEntity<GitPanel>,
        theme: Theme,
        cx: &App,
    ) -> Div {
        let rows = self.rows.as_ref().as_ref().map_or(&[][..], Vec::as_slice);
        let lines = &self.doc.sides[side];
        let offset = self.offsets[side];
        let first = ((offset / LINE) as usize).min(lines.len());
        let last = (first + (self.height / LINE) as usize + 3).min(lines.len());
        let mut kinds = self
            .doc
            .segments
            .partition_point(|segment| segment.start[side] + segment.len[side] <= first);
        let visible = (first..last).map(|line| {
            while let Some(segment) = self.doc.segments.get(kinds)
                && segment.start[side] + segment.len[side] <= line
            {
                kinds += 1;
            }
            let kind = self
                .doc
                .segments
                .get(kinds)
                .map_or(Kind::Context, |segment| segment.kind);
            let row = lines[line];
            let line_box = div()
                .absolute()
                .left_0()
                .w_full()
                .h(LINE)
                .top(LINE * line as f32 - offset)
                .flex()
                .items_center();
            match rows.get(row) {
                None | Some(Row::Hunk(_)) => self.gap(line_box, side, row, panel, theme),
                Some(Row::Lines(old, new)) => {
                    let cell = if side == 0 { old } else { new };
                    let Some(cell) = cell else {
                        return line_box;
                    };
                    let tint = color(kind, theme);
                    let changed = matches!(kind, Kind::Change(_));
                    let names = self.syntax.get(row).map(|sides| sides[side].as_slice());
                    let words = cell.words.iter().map(|range| {
                        (
                            range.clone(),
                            HighlightStyle {
                                background_color: Some(alpha(tint, 0x48).into()),
                                ..Default::default()
                            },
                        )
                    });
                    let text = StyledText::new(cell.text.clone())
                        .with_highlights(combine_highlights(styles(names, cx), words));
                    let indent = cell.text.len() - cell.text.trim_start_matches(' ').len();
                    let selector = if side == 0 { "diff-old" } else { "diff-new" };
                    let widest = self.widest.clone();
                    let code = div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .relative()
                        .overflow_hidden()
                        .flex()
                        .on_children_prepainted(move |bounds, _, _| {
                            if let Some(code) = bounds.last() {
                                widest.set(widest.get().max(code.size.width));
                            }
                        })
                        .children((1..indent.div_ceil(4).min(16)).map(|level| {
                            div()
                                .absolute()
                                .top_0()
                                .h_full()
                                .w(px(1.))
                                .left(px(10.) + self.advance * (level * 4) as f32 - self.x)
                                .bg(alpha(theme.line, 0xc0))
                        }))
                        .child(
                            div()
                                .flex_none()
                                .relative()
                                .left(-self.x)
                                .px(px(10.))
                                .whitespace_nowrap()
                                .debug_selector(move || selector.to_owned())
                                .child(text),
                        );
                    let number = div()
                        .flex_none()
                        .w(NUMBER)
                        .h_full()
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .when(side == 0, |number| number.justify_end())
                        .text_size(ui_text(11.))
                        .text_color(rgb(if changed { theme.text } else { theme.muted }))
                        .child(cell.line.to_string());
                    let line_box = line_box.when(changed, |line| line.bg(alpha(tint, 0x26)));
                    if side == 0 {
                        line_box.child(code).child(number)
                    } else {
                        line_box.child(number).child(code)
                    }
                }
            }
        });
        div()
            .flex_1()
            .w_0()
            .min_w_0()
            .h_full()
            .relative()
            .overflow_hidden()
            .children(visible.collect::<Vec<_>>())
    }

    /// The bar standing for lines left out, with the hunk's actions on the left.
    fn gap(
        &self,
        line: Div,
        side: usize,
        row: usize,
        panel: &WeakEntity<GitPanel>,
        theme: Theme,
    ) -> Div {
        let line = line
            .px(px(10.))
            .gap(px(8.))
            .overflow_hidden()
            .whitespace_nowrap()
            .bg(alpha(theme.line, 0x50))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted));
        // Which hunk this bar opens; none for the bar after the last one.
        let hunk = self.doc.hunks.binary_search(&row).ok();
        let line = match (self.stage, hunk) {
            (Some(label), Some(hunk)) if side == 0 => {
                let panel = panel.clone();
                line.child(
                    crate::ui::inline_action(("hunk-stage", row), t(label).to_owned(), theme)
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = panel.update(cx, |panel, cx| panel.stage_hunk(hunk, cx));
                        }),
                )
            }
            _ => line,
        };
        let line = match self.places.binary_search_by_key(&row, |(row, ..)| *row) {
            Ok(at) if side == 0 => {
                let (_, place, commented) = &self.places[at];
                line.children(send::hunk_actions(row, place, *commented, panel, theme))
            }
            _ => line,
        };
        let panel = panel.clone();
        line.child(
            div()
                .id(("diff-gap", row * 2 + side))
                .flex_1()
                .min_w_0()
                .h_full()
                .truncate()
                .cursor_pointer()
                .hover(move |label| label.text_color(rgb(theme.text)))
                .on_click(move |_, _, cx| {
                    let _ = panel.update(cx, |panel, cx| panel.reveal_lines(row, cx));
                })
                .children(self.doc.labels.get(&row).cloned()),
        )
    }
}
