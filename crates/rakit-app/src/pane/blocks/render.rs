//! Virtual list, scroll gestures and pinned command header.

use super::*;

impl Pane {
    /// The header pinned over the list once its own has scrolled away.
    fn pinned_header(
        &self,
        first: usize,
        line_height: Pixels,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let theme = Prefs::get(cx).theme;
        let panel = div()
            .id("pinned-panel")
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.history.pin_hover[0] = *hovered;
                cx.notify();
            }))
            .absolute()
            .top_0()
            .left_0()
            .w_full()
            .pb(px(6.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.terminal.background));
        let Some(block) = self.history.rows.get(first)?.block() else {
            let (command, meta) = self.history.live.clone()?;
            return Some(
                panel.child(
                    div()
                        .id("pinned-live")
                        .px(px(14.))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.history.scroll_to_live();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .h(line_height)
                                .text_size(ui_text(11.))
                                .text_color(rgb(theme.muted))
                                .child(meta),
                        )
                        .child(
                            div()
                                .h(line_height)
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(command.lines().next().unwrap_or_default().to_owned()),
                        ),
                ),
            );
        };
        let id = self.history.blocks[block].id;
        let open = !self.history.collapsed.contains(&id);
        let jumpable = open && !self.history.blocks[block].lines.is_empty();
        let command = self.history.blocks[block]
            .command
            .lines()
            .next()
            .unwrap_or(t("Background output"))
            .to_owned();
        let filtering = self.history.filter(id).is_some();
        let (edge, fill) = self.block_paint(block, theme);
        Some(
            panel
                .child(
                    div()
                        .id("pinned-block")
                        .pl(px(12.))
                        .pr(px(14.))
                        .border_l_2()
                        .border_color(edge)
                        .when_some(fill, |header, fill| header.bg(fill))
                        .on_mouse_move(cx.listener(move |this, _, _, cx| {
                            if this.history.hovered != Some(id) {
                                this.history.hovered = Some(id);
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .h(line_height)
                                .child(self.block_header(block, true, cx)),
                        )
                        .child(
                            div()
                                .id("pinned-command")
                                .h(line_height)
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .child(command)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.press_block(id, Modifiers::default(), window, cx);
                                    this.press_heading(id, true, cx);
                                })),
                        )
                        .children(filtering.then(|| self.render_filter(id, cx)).flatten()),
                )
                .children((jumpable && self.history.pin_peek.present()).then(|| {
                    let pill = floating_pill(
                        "block-jump",
                        "chevron-up",
                        t("Jump to command start"),
                        theme,
                    )
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        this.history.pin_hover[1] = *hovered;
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.glide(Some(id), cx.reduce_motion());
                        cx.notify();
                    }));
                    // The pill comes out from under the header's edge.
                    div()
                        .absolute()
                        .bottom(px(-34.))
                        .left_0()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .h(px(34.))
                                .px(px(8.))
                                .pt(px(4.))
                                .overflow_hidden()
                                .child(self.history.pin_peek.wrap(pill, px(-34.))),
                        )
                })),
        )
    }

    /// `below` is the height of the live grid under the list while a command runs.
    pub(in crate::pane) fn render_blocks(
        &mut self,
        line_height: Pixels,
        below: Option<Pixels>,
        // The live grid's font, so finished output keeps its weight and ligatures.
        font: Font,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let sticky_headers = prefs.settings.sticky_headers;
        let size = prefs.font_size();
        let count = self.history.rows.len();
        self.history.line.set(line_height);
        let pin = sticky_headers && !self.history.sticky_off;
        let viewport = self.history.scroll.list.viewport_bounds().size.height;
        self.history.seen_rows = (viewport / line_height).ceil() as usize;
        if self.history.advance_fold() {
            window.request_animation_frame();
        }
        let scroll = &self.history.scroll;
        scroll.sync(
            &self.history.rows,
            &self.history.asks,
            &self.history.short,
            self.history.row_revision,
            line_height,
            pin,
        );
        if !self.history.away.get() {
            scroll.scroll_to_bottom();
        }
        if self.history.advance_glide() {
            window.request_animation_frame();
        }
        let scroll = &self.history.scroll;
        let top = scroll.top();
        let offset = scroll.row_at(top);
        let first = offset.item_ix.min(count.saturating_sub(1));
        let jump = self.history.away.get()
            && !scroll.at_bottom()
            && self.history.glide.is_none_or(|glide| glide.to.is_some());
        self.history.bottom_peek.set(jump);
        let hover = self.history.pin_hover;
        self.history.pin_peek.set(hover[0] || hover[1]);
        let header_above = match self.history.rows.get(first) {
            None | Some(Row::Gap(_) | Row::Ask(_) | Row::LiveGap) => false,
            Some(Row::Meta(_) | Row::LiveMeta) => offset.offset_in_item > px(0.),
            _ => true,
        };
        let sticky = (pin && top > px(0.) && header_above)
            .then(|| self.pinned_header(first, line_height, cx))
            .flatten();
        if sticky.is_none() {
            self.history.pin_hover = [false; 2];
        }
        let scroll = &self.history.scroll;
        // Unless pinned, the filter bar lies over the rows kept for it.
        let pinned_block = sticky
            .is_some()
            .then(|| self.history.rows.get(first).and_then(|row| row.block()))
            .flatten();
        let bars: Vec<(usize, u64)> = if self.history.filter_fields.is_empty() {
            Vec::new()
        } else {
            let rows = &self.history.rows;
            (0..rows.len())
                .filter(|&at| {
                    matches!(rows[at], Row::Filter(_))
                        && (at == 0 || !matches!(rows[at - 1], Row::Filter(_)))
                })
                .filter_map(|at| Some((at, self.history.blocks.get(rows[at].block()?)?.id)))
                .filter(|(at, _)| self.history.rows[*at].block() != pinned_block)
                .collect()
        };
        let filters: Vec<Div> = bars
            .into_iter()
            .filter_map(|(at, id)| {
                Some(
                    div()
                        .absolute()
                        .top(scroll.span(at, at).0 - top)
                        .left_0()
                        .w_full()
                        .pl(px(14.))
                        .pr(px(14.))
                        .child(self.render_filter(id, cx)?),
                )
            })
            .collect();
        let pane = cx.entity().downgrade();
        scroll.list.set_scroll_handler(move |_, _, cx| {
            let pane = pane.clone();
            // The list's scroll state becomes readable after this callback returns.
            cx.defer(move |cx| {
                let _ = pane.update(cx, |pane, cx| {
                    // Scrolling by hand takes over from a glide.
                    pane.history.glide = None;
                    pane.history.away.set(!pane.history.at_bottom());
                    cx.notify();
                });
            });
        });
        let pane = cx.entity();
        let list = list(scroll.list.clone(), move |index, _, cx| {
            pane.update(cx, |pane, cx| {
                let height = pane.history.rows[index].height(line_height, pin)
                    * pane.history.short.get(&index).copied().unwrap_or(1.);
                pane.block_row(index, height, cx).into_any_element()
            })
        })
        .w_full()
        .h(scroll.content_height())
        .max_h_full()
        .min_h_0();
        let list = div()
            .relative()
            .w_full()
            .min_h_0()
            .max_h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(list)
            .children(filters);
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom(below.unwrap_or_default())
            .occlude()
            .flex()
            .flex_col()
            .justify_end()
            .map(|area| match below {
                // The pane's own background shows through above the live grid.
                Some(_) => area.overflow_hidden(),
                None => area.pb(px(4.)),
            })
            .id("block-list")
            .on_scroll(cx.listener(|this, event, _, cx| this.blocks_wheel(event, cx)))
            // A click on the empty space around the blocks drops the selection.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let rows = this.history.scroll.list.viewport_bounds();
                    if event.position.y < rows.top() || event.position.y >= rows.bottom() {
                        this.history.deselect();
                        this.history.selection = None;
                        cx.notify();
                    }
                }),
            )
            // Also hidden from the pane: a click anywhere here moves focus to it.
            // Runs after the rows, so focus they already took stays.
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                if !this.focus.contains_focused(window, cx) {
                    this.input_focus(cx).focus(window, cx);
                }
            }))
            // The list hides the pane behind it from the mouse, so it takes drops itself.
            .on_drop(cx.listener(Self::drop_external))
            .on_drop(cx.listener(Self::drop_explorer))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                let dragging = this.history.selection.is_some_and(|s| s.dragging)
                    && event.pressed_button == Some(MouseButton::Left);
                if !dragging {
                    return;
                }
                let scroll = &this.history.scroll;
                let bounds = scroll.list.viewport_bounds();
                let step = if event.position.y < bounds.top() + line_height {
                    -line_height
                } else if event.position.y > bounds.bottom() - line_height {
                    line_height
                } else {
                    return;
                };
                scroll.scroll_to(scroll.top() + step);
                this.history.away.set(!scroll.at_bottom());
                cx.notify();
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    this.hover_path(None, cx);
                }
                if !hovered && this.history.hovered.take().is_some() {
                    this.history.heading = None;
                    cx.notify();
                }
            }))
            .text_color(rgb(theme.terminal.foreground))
            .font(font)
            .text_size(size)
            .line_height(line_height)
            .child(list)
            .children(sticky)
            .children(self.history.bottom_peek.present().then(|| {
                let pill = floating_pill("jump-bottom", "chevron-down", t("Jump to bottom"), theme)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.history.glide(None, cx.reduce_motion());
                        cx.notify();
                    }));
                // Clipped at the bottom edge, which it slides out of.
                div()
                    .absolute()
                    .right(px(8.))
                    .bottom_0()
                    .px(px(8.))
                    .pt(px(6.))
                    .pb(px(10.))
                    .overflow_hidden()
                    .child(self.history.bottom_peek.wrap(pill, px(40.)))
            }))
            .into_any_element()
    }
}
