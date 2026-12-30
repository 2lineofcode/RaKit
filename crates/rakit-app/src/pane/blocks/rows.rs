//! Headers, text highlights and rows for live and finished commands.

use super::highlights::{mark_styles, output_highlights, within};
use super::*;

/// The soft background that groups a command with its output.
fn card_fill(theme: Theme, hovered: bool) -> Rgba {
    rgba((theme.heading << 8) | if hovered { 0x12 } else { 0x0a })
}

/// The top or bottom padding of a block, which rounds its highlight.
fn block_end(top: bool, edge: Rgba, fill: Option<Rgba>) -> Div {
    let radius = px(crate::ui::CARD_RADIUS);
    div()
        .relative()
        .w_full()
        .h(px(PAD_Y))
        .children(fill.map(|fill| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(INSET))
                .right(px(INSET))
                .map(|half| match top {
                    true => half.rounded_t(radius),
                    false => half.rounded_b(radius),
                })
                .bg(fill)
        }))
        .child(edge_bar(edge))
}

/// The mark of a failed or picked block, along the pane edge.
fn edge_bar(edge: Rgba) -> Div {
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left_0()
        .w(px(2.))
        .bg(edge)
}

/// `(0.055s)`, with the exit code spelled out when the command failed.
fn status(block: &Block) -> String {
    let time = block
        .seconds
        .map_or_else(String::new, |s| format!(" ({})", duration(s)));
    match block.exit_status {
        Some(code) if code != 0 => format!("{time} · Exit {code}"),
        _ => time,
    }
}

impl Pane {
    pub(super) fn block_header(&self, index: usize, pinned: bool, cx: &mut Context<Self>) -> Div {
        let theme = Prefs::get(cx).theme;
        let sticky_enabled = Prefs::get(cx).settings.sticky_headers;
        let block = self.history.blocks[index].clone();
        let id = block.id;
        let place = block_place(&block, &self.history.homes).unwrap_or_default();
        let meta = format!("{place}{}", status(&block));
        // Only the exit code is colored.
        let failure = meta.find("· Exit").map(|at| {
            (
                at..meta.len(),
                HighlightStyle {
                    color: Some(rgb(theme.error).into()),
                    ..Default::default()
                },
            )
        });
        let shown = self.history.hovered == Some(id) || self.history.selected == Some(id);
        let filtering = self.history.filter(id).is_some();
        let sticky_off = self.history.sticky_off;
        let copied = self.history.copied == Some(id);
        let menu_button = self.history.menu_button.clone();
        let action = |name: &'static str, glyph: &'static str, label: &'static str| {
            icon_button((name, id as usize), glyph, label, theme).size(px(20.))
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .pr(px(10.))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted))
            .child(
                div()
                    .id(("block-fold", id as usize))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .child(StyledText::new(meta).with_highlights(failure))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.press_block(id, event.modifiers(), window, cx);
                        this.press_heading(id, pinned, cx);
                    })),
            )
            .children(
                self.history
                    .bookmarked(id)
                    .then(|| div().text_color(rgb(theme.accent)).child("◆")),
            )
            .when(shown && sticky_enabled, |row| {
                let label = if sticky_off {
                    t("Show sticky header in pane")
                } else {
                    t("Hide sticky header in pane")
                };
                row.child(
                    action("block-sticky", "pin", label)
                        .when(!sticky_off, |button| button.bg(rgb(theme.control)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.history.sticky_off = !this.history.sticky_off;
                            cx.notify();
                        })),
                )
            })
            .when(
                shown && block.exit_status.is_some_and(|code| code != 0),
                |row| {
                    let block = block.clone();
                    row.child(
                        action("block-explain", "lightbulb", t("Explain error")).on_click(
                            cx.listener(move |pane, _, window, cx| {
                                cx.stop_propagation();
                                pane.explain_ai(&block, window, cx);
                            }),
                        ),
                    )
                },
            )
            .when(
                shown && self.can_rerun(&block, cx) && self.broadcast_target().is_some(),
                |row| {
                    row.child(
                        action("block-rerun", "debug-restart", t("Rerun command")).on_click(
                            cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.rerun(id, window, cx);
                            }),
                        ),
                    )
                },
            )
            .when(shown || filtering, |row| {
                row.child(
                    action("block-filter", "filter", t("Filter block output"))
                        .when(filtering, |button| button.bg(rgb(theme.accent_soft)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.toggle_filter(id, window, cx)
                        })),
                )
            })
            .when(shown, |row| {
                let corner = menu_button.clone();
                row.child(
                    action("block-menu", "ellipsis", t("Block actions"))
                        .relative()
                        .child(
                            canvas(
                                move |bounds, _, _| corner.set(bounds.bottom_right()),
                                |_, _, _, _| (),
                            )
                            .absolute()
                            .size_full(),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            let at = this.history.menu_button.get();
                            this.open_block_menu(id, at, None, window, cx);
                        })),
                )
                .child(
                    action(
                        "block-copy",
                        if copied { "check" } else { "copy" },
                        if copied {
                            t("Output copied")
                        } else {
                            t("Copy output")
                        },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.copy_block(id, block.output(), cx)
                    })),
                )
            })
    }

    /// Mouse selection over one line of text.
    fn text_row(
        &self,
        row: Stateful<Div>,
        at: Pos,
        layout: TextLayout,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let spot = move |layout: &TextLayout, position: Point<Pixels>| {
            let byte = match layout.index_for_position(position) {
                Ok(byte) | Err(byte) => byte,
            };
            Pos {
                byte: at.byte + byte,
                ..at
            }
        };
        let (moved, released, menu) = (layout.clone(), layout.clone(), layout.clone());
        // The pointer is on a glyph only when the layout finds it exactly.
        let over = move |layout: &TextLayout, position: Point<Pixels>| {
            let byte = layout.index_for_position(position).ok()?;
            Some(Pos {
                byte: at.byte + byte,
                ..at
            })
        };
        let pointed = self
            .history
            .hovered_path
            .as_ref()
            .is_some_and(|path| path.exists && path.block == at.block && path.line == at.line);
        let (id, row_byte) = (at.block, at.byte);
        row.cursor_text()
            .when(at.part == 1 && pointed, |row| row.cursor_pointer())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.press_text(spot(&layout, event.position), event, cx)
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    this.drag_text(spot(&moved, event.position), cx);
                } else if at.part == 1 {
                    this.hover_path(over(&moved, event.position), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                    let at = spot(&released, event.position);
                    // A path's menu hangs under its first character.
                    let anchor = over(&released, event.position)
                        .and_then(|over| this.path_word(over))
                        .and_then(|word| {
                            // A wrapped path starts on an earlier row; hang from this one.
                            released.position_for_index(word.start.saturating_sub(row_byte))
                        })
                        .map(|start| point(start.x, start.y + released.line_height()));
                    this.release_text(at, anchor, event, window, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let position = event.position;
                    this.open_block_menu(id, position, None, window, cx);
                    // A path under the pointer gets its own menu once it is found.
                    if this.selected_text().is_none()
                        && let Some(at) = over(&menu, position)
                    {
                        this.with_path(at, Default::default(), cx, move |this, path, cx| {
                            if let Some(open) = &mut this.history.menu {
                                open.path = Some(path);
                                open.cursor = 0;
                                cx.notify();
                            }
                        });
                    }
                }),
            )
    }

    /// The edge color and fill of a block's rows.
    pub(super) fn block_paint(&self, index: usize, theme: Theme) -> (Rgba, Option<Rgba>) {
        let block = &self.history.blocks[index];
        let picked = self.history.picked.contains(&block.id);
        let edge = if block.exit_status.is_some_and(|code| code != 0) {
            rgb(theme.error)
        } else if picked {
            rgb(theme.accent)
        } else {
            rgba(0)
        };
        // A light wash: the edge bar already marks the block.
        let fill = if picked {
            rgba((theme.accent << 8) | 0x1f)
        } else {
            card_fill(theme, false)
        };
        (edge, Some(fill))
    }

    /// `block_paint`, with the soft fill of the block under the pointer.
    fn block_fill(&self, index: usize, theme: Theme) -> (Rgba, Option<Rgba>) {
        let (edge, fill) = self.block_paint(index, theme);
        let hovered = self.history.hovered == Some(self.history.blocks[index].id);
        if hovered && !self.history.picked.contains(&self.history.blocks[index].id) {
            return (edge, Some(card_fill(theme, true)));
        }
        (edge, fill)
    }

    /// A card sizes itself; its height is reported back for the scroll math.
    fn ask_row(&self, row: usize, index: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let ask = &self.history.asks[index];
        let (id, known) = (ask.id, ask.height);
        let pane = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, _, cx| {
                let height = bounds.size.height;
                if (height - known).abs() < px(0.5) {
                    return;
                }
                cx.defer(move |cx| {
                    let _ = pane.update(cx, |pane, cx| {
                        if let Some(ask) = pane.history.asks.iter_mut().find(|ask| ask.id == id) {
                            ask.height = height;
                            pane.history.row_revision = pane.history.row_revision.wrapping_add(1);
                            cx.notify();
                        }
                    });
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .id(("block-row", row))
            .w_full()
            .relative()
            .py(px(10.))
            .child(
                div()
                    .absolute()
                    .top(px(4.))
                    .bottom(px(4.))
                    .left(px(INSET))
                    .right(px(INSET))
                    .rounded(px(crate::ui::CARD_RADIUS))
                    .border_1()
                    .border_color(rgba((Prefs::get(cx).theme.accent << 8) | 0x33))
                    .bg(card_fill(Prefs::get(cx).theme, false)),
            )
            .child(self.ai_card(index, cx))
            .child(measure)
    }

    pub(super) fn block_row(
        &self,
        index: usize,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = Prefs::get(cx).theme;
        let row = self.history.rows[index];
        if let Row::Ask(ask) = row {
            return self.ask_row(index, ask, cx);
        }
        let Some(position) = row.block() else {
            return self.live_row(index, row, height, cx);
        };
        let id = self.history.blocks[position].id;
        let base = div()
            .id(("block-row", index))
            .relative()
            .h(height)
            .w_full()
            .whitespace_nowrap()
            .overflow_hidden();
        // The gap is the end of one block, the divider, and the start of the next.
        if matches!(row, Row::Gap(_)) {
            let previous = index
                .checked_sub(1)
                .and_then(|at| self.history.rows[at].block());
            let (edge, fill) = self.block_fill(position, theme);
            return base
                .flex()
                .flex_col()
                .justify_end()
                .children(previous.map(|previous| {
                    let (edge, fill) = self.block_fill(previous, theme);
                    block_end(false, edge, fill).absolute().top_0().left_0()
                }))
                .child(block_end(true, edge, fill));
        }
        let (edge, fill) = self.block_fill(position, theme);
        if matches!(row, Row::Tail(_)) {
            return base.child(block_end(false, edge, fill));
        }
        let element = base
            .px(PAD)
            .children(fill.map(|fill| {
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(INSET))
                    .right(px(INSET))
                    .bg(fill)
            }))
            .child(edge_bar(edge));
        // The filter bar lies over these rows, so they take no clicks.
        if matches!(row, Row::Filter(_) | Row::OutputGap(_)) {
            return element;
        }
        let element = element
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.press_block(id, event.modifiers(), window, cx)
            }))
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                let heading = matches!(row, Row::Meta(_) | Row::Command(..)).then_some(id);
                if !matches!(row, Row::Output(..)) {
                    this.hover_path(None, cx);
                }
                if this.history.hovered != Some(id) || this.history.heading != heading {
                    this.history.hovered = Some(id);
                    this.history.heading = heading;
                    cx.notify();
                }
            }));
        match row {
            Row::Meta(block) => element.child(self.block_header(block, false, cx)),
            Row::Command(block, line, start) => {
                let block = &self.history.blocks[block];
                if block.command.is_empty() {
                    return element
                        .text_color(rgb(theme.muted))
                        .child(t("Background output"));
                }
                let text = block
                    .command
                    .lines()
                    .nth(line)
                    .unwrap_or_default()
                    .to_owned();
                let shown = start..row_end(&text, start, self.history.cols);
                let marks = self.history.marks.get(&(id, true, line));
                let chosen = self.history.selection_style(id, 0, line, text.len(), theme);
                let highlights =
                    combine_highlights(mark_styles(marks, theme).collect::<Vec<_>>(), chosen)
                        .collect::<Vec<_>>();
                let styled = StyledText::new(text[shown.clone()].to_owned())
                    .with_highlights(within(highlights, &shown));
                let at = Pos {
                    block: id,
                    part: 0,
                    line,
                    byte: start,
                };
                let element = self.text_row(element, at, styled.layout().clone(), cx);
                let foldable = line == 0 && start == 0 && !block.lines.is_empty();
                let folded = self.history.collapsed.contains(&id);
                let glyph = if folded {
                    "chevron-right"
                } else {
                    "chevron-down"
                };
                element.child(
                    div()
                        .id(("block-command", index))
                        .relative()
                        .font_weight(FontWeight::SEMIBOLD)
                        .size_full()
                        .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            // A drag or a modified click selects; only a plain one folds.
                            if event.click_count() == 1
                                && !event.modifiers().modified()
                                && this.selected_text().is_none()
                            {
                                this.press_heading(id, false, cx);
                            }
                        }))
                        .children(foldable.then(|| {
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .h_full()
                                .flex()
                                .items_center()
                                .child(match self.history.fold.filter(|fold| fold.id == id) {
                                    Some(fold) => icon(glyph, 14., theme.secondary)
                                        .with_animation(
                                            ("fold-turn", fold.turn),
                                            timing(FOLD.as_millis() as u64),
                                            move |svg, delta| {
                                                // From where it pointed before.
                                                let from = if fold.opening { -1. } else { 1. };
                                                svg.with_transformation(Transformation::rotate(
                                                    radians(
                                                        from * std::f32::consts::FRAC_PI_2
                                                            * (1. - delta),
                                                    ),
                                                ))
                                            },
                                        )
                                        .into_any_element(),
                                    None => icon(glyph, 14., theme.secondary).into_any_element(),
                                })
                        }))
                        .child(div().when(foldable, |text| text.pl(px(18.))).child(styled)),
                )
            }
            Row::FilterGap(_) => element.text_color(rgb(theme.muted)).child("⋯"),
            Row::Output(block, line, start) => {
                let value = &self.history.blocks[block].lines[line];
                let shown = start..row_end(&value.text, start, self.history.cols);
                let chosen = self
                    .history
                    .selection_style(id, 1, line, value.text.len(), theme);
                let mut cached = self.history.links.borrow_mut();
                let links = cached
                    .entry((id, line))
                    .or_insert_with(|| links(&value.text));
                // A path under the pointer is underlined like a link.
                let mut links = links.clone();
                if let Some(path) = &self.history.hovered_path
                    && path.exists
                    && path.block == id
                    && path.line == line
                {
                    let index = links.partition_point(|link| link.start < path.word.start);
                    links.insert(index, path.word.clone());
                }
                let highlights = output_highlights(
                    value,
                    self.history.marks.get(&(id, false, line)),
                    chosen,
                    &links,
                    &shown,
                    theme,
                );
                drop(cached);
                let styled = StyledText::new(value.text[shown.clone()].to_owned())
                    .with_highlights(within(highlights, &shown));
                let at = Pos {
                    block: id,
                    part: 1,
                    line,
                    byte: start,
                };
                let row = self.text_row(element, at, styled.layout().clone(), cx);
                row.child(styled)
            }
            _ => element,
        }
    }

    fn live_row(
        &self,
        index: usize,
        row: Row,
        height: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = Prefs::get(cx).theme;
        let element = div()
            .id(("block-row", index))
            .h(height)
            .w_full()
            .px(px(14.))
            .whitespace_nowrap()
            .overflow_hidden();
        let Some((command, meta)) = &self.history.live else {
            return element;
        };
        let jump = cx.listener(|this: &mut Self, _: &ClickEvent, _, cx| {
            this.history.scroll_to_live();
            cx.notify();
        });
        match row {
            Row::LiveGap => {
                let last = self.history.blocks.len().checked_sub(1);
                let after_block = index
                    .checked_sub(1)
                    .and_then(|at| self.history.rows[at].block())
                    == last;
                element
                    .px_0()
                    .relative()
                    .children(last.filter(|_| after_block).map(|block| {
                        let (edge, fill) = self.block_fill(block, theme);
                        block_end(false, edge, fill)
                    }))
                    .child(
                        div()
                            .absolute()
                            .left(PAD)
                            .right(PAD)
                            .top(px(PAD_Y + 4.))
                            .h(px(1.))
                            .bg(rgb(theme.line)),
                    )
            }
            Row::LiveMeta => element
                .cursor_pointer()
                .on_click(jump)
                .text_size(ui_text(11.))
                .text_color(rgb(theme.muted))
                .child(meta.clone()),
            Row::LiveCommand(line) => element
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .on_click(jump)
                .child(command.lines().nth(line).unwrap_or_default().to_owned()),
            _ => element,
        }
    }
}
