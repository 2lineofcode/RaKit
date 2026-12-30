use super::*;

impl NoteEditor {
    /// Scroll a heading to the top of the page, leaving the cursor alone.
    fn scroll_to_heading(&mut self, at: usize, cx: &mut Context<Self>) {
        let top = self
            .rows
            .borrow()
            .iter()
            .find(|row| row.range.start == at)
            .map(|row| row.bounds.top());
        if let Some(top) = top {
            let mut offset = self.scroll.offset();
            offset.y = (offset.y + self.scroll.bounds().top() + px(24.) - top).min(px(0.));
            self.scroll.set_offset(offset);
            cx.notify();
        }
    }

    /// Short marks at the left edge, one per heading, that open into the list of
    /// headings. Reads the rows of the last frame to find the current one.
    pub(super) fn outline(
        &mut self,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        self.outline_reveal
            .set(self.outline_hovered || self.outline_pinned);
        let headings = self.document.headings();
        if headings.len() < 2 {
            return None;
        }
        let edge = self.scroll.bounds().top() + px(48.);
        let seen = self
            .rows
            .borrow()
            .iter()
            .find(|row| row.bounds.bottom() > edge)
            .map_or(0, |row| row.range.start);
        let current = headings
            .iter()
            .rposition(|(range, _)| range.start <= seen)
            .unwrap_or(0);
        let mark = move |index: usize, depth: u8| {
            let active = index == current;
            let width = match depth {
                _ if active => 14.,
                1 => 11.,
                _ => 8.,
            };
            div()
                .flex_none()
                .w(px(width))
                .h(px(1.5))
                .rounded_full()
                .bg(rgb(if active {
                    theme.accent
                } else {
                    theme.control_border
                }))
        };
        let content = if self.outline_reveal.present() {
            let rows = headings.iter().enumerate().map(|(index, (range, depth))| {
                let title = self.text[range.clone()]
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .trim_start_matches('#')
                    .trim()
                    .replace(['*', '`'], "");
                let at = range.start;
                crate::ui::list_row(("note-outline-row", index), false, theme)
                    .h(px(26.))
                    .px(px(8.))
                    .gap(px(8.))
                    .child(div().w(px(16.)).flex_none().child(mark(index, *depth)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .pl(px(12. * f32::from(depth.saturating_sub(1))))
                            .when(index == current, |title| {
                                title
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme.heading))
                            })
                            .child(title),
                    )
                    .on_click(cx.listener(move |editor, _, _, cx| {
                        editor.scroll_to_heading(at, cx);
                    }))
            });
            let pinned = self.outline_pinned;
            let panel = div()
                .flex()
                .flex_col()
                .rounded(px(crate::ui::CARD_RADIUS))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.surface))
                .child(
                    div().flex().justify_end().px(px(4.)).pt(px(4.)).child(
                        crate::icons::icon_button(
                            "note-outline-pin",
                            "pin",
                            t("Pin outline"),
                            theme,
                        )
                        .size(px(crate::ui::COMPACT_HEIGHT))
                        .when(pinned, |pin| pin.bg(rgb(theme.control)))
                        .on_click(cx.listener(|editor, _, _, cx| {
                            editor.outline_pinned = !editor.outline_pinned;
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    div()
                        .id("note-outline-list")
                        .max_h(px(420.))
                        .overflow_y_scroll()
                        .px(px(4.))
                        .pb(px(4.))
                        .children(rows),
                );
            self.outline_reveal.wrap(panel, px(280.), 0.)
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .p(px(6.))
                .children(
                    headings
                        .iter()
                        .take(28)
                        .enumerate()
                        .map(|(index, (_, depth))| mark(index, *depth)),
                )
                .into_any_element()
        };
        Some(
            div()
                .id("note-outline")
                .absolute()
                .top(px(24.))
                .left(px(6.))
                // Keeps the pointer inside while the list is still narrow.
                .min_w(px(28.))
                .occlude()
                .cursor_default()
                .text_size(crate::prefs::ui_text(12.))
                .text_color(rgb(theme.secondary))
                .on_hover(cx.listener(|editor, hovered, _, cx| {
                    editor.outline_hovered = *hovered;
                    cx.notify();
                }))
                .child(content),
        )
    }
}
