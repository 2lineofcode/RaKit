use super::*;

/// The curve from one side's block to the other's; a side with no lines is a point.
fn paint_bridge(window: &mut Window, x: Pixels, spans: [(Pixels, Pixels); 2], color: u32) {
    let right = x + BRIDGE;
    let middle = x + BRIDGE / 2.;
    let [(left_top, left_bottom), (right_top, right_bottom)] = spans;
    for fill in [true, false] {
        let mut path = if fill {
            PathBuilder::fill()
        } else {
            PathBuilder::stroke(px(1.))
        };
        path.move_to(point(x, left_top));
        path.cubic_bezier_to(
            point(right, right_top),
            point(middle, left_top),
            point(middle, right_top),
        );
        if fill {
            path.line_to(point(right, right_bottom));
        } else {
            path.move_to(point(right, right_bottom));
        }
        path.cubic_bezier_to(
            point(x, left_bottom),
            point(middle, right_bottom),
            point(middle, left_bottom),
        );
        if fill {
            path.close();
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, alpha(color, if fill { 0x26 } else { 0x90 }));
        }
    }
}

impl GitPanel {
    pub(in crate::git) fn diff_body(
        &mut self,
        width: Pixels,
        theme: Theme,
        family: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.diff_height.get() == px(0.) {
            self.diff_height.set(window.viewport_size().height);
        }
        let height = self.diff_height.get();
        let code = ((width - BRIDGE - RULER) / 2. - NUMBER).max(px(0.));
        self.diff_x = self.diff_x.min((self.diff_width.get() - code).max(px(0.)));
        if let Some((from, to, since)) = self.diff_glide {
            let now = cx.background_executor().now();
            let done = (now.saturating_duration_since(since).as_secs_f32() / 0.24).min(1.);
            self.diff_y = from + (to - from) * ease_out_quint()(done);
            if done < 1. {
                window.request_animation_frame();
            } else {
                self.diff_glide = None;
            }
        }
        self.diff_y = self.diff_y.min(self.diff_max());
        let size = ui_text(12.).to_pixels(window.rem_size());
        let text = window.text_system();
        let advance = text
            .advance(text.resolve_font(&font(family.clone())), size, '0')
            .map_or(size * 0.6, |advance| advance.width);
        let frame = Frame {
            rows: self.rows.clone(),
            doc: self.diff.clone(),
            syntax: self.syntax.clone(),
            places: self.hunk_places(),
            stage: self.hunk_stage(),
            offsets: self.diff.offsets(self.diff_y, height),
            height,
            x: self.diff_x,
            advance,
            widest: self.diff_width.clone(),
        };
        let panel = cx.entity().downgrade();
        let left = frame.side(0, &panel, theme, cx);
        let right = frame.side(1, &panel, theme, cx);

        let (doc, offsets, measured) = (frame.doc, frame.offsets, self.diff_height.clone());
        let measure = panel.clone();
        let links = canvas(
            move |bounds, _, cx| {
                if measured.get() != bounds.size.height {
                    measured.set(bounds.size.height);
                    let panel = measure.clone();
                    cx.defer(move |cx| {
                        let _ = panel.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            move |bounds, _, window, _| {
                let half = (bounds.size.width - BRIDGE) / 2.;
                let x = bounds.left() + half;
                for segment in &doc.segments {
                    if segment.kind == Kind::Context {
                        continue;
                    }
                    let spans = [0, 1].map(|side| {
                        let top = bounds.top() + LINE * segment.start[side] as f32 - offsets[side];
                        (top, top + LINE * segment.len[side] as f32)
                    });
                    if spans.iter().all(|span| span.1 < bounds.top())
                        || spans.iter().all(|span| span.0 > bounds.bottom())
                    {
                        continue;
                    }
                    let tint = color(segment.kind, theme);
                    paint_bridge(window, x, spans, tint);
                    if segment.kind == Kind::Gap {
                        continue;
                    }
                    for (side, (top, bottom)) in spans.into_iter().enumerate() {
                        let from = if side == 0 { bounds.left() } else { x + BRIDGE };
                        for y in [top, bottom] {
                            window.paint_quad(fill(
                                Bounds::new(point(from, y), gpui::size(half, px(1.))),
                                alpha(tint, 0x70),
                            ));
                        }
                    }
                }
            },
        )
        .absolute()
        .size_full();

        let columns = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .child(left)
            .child(div().flex_none().w(BRIDGE))
            .child(right)
            .child(links);
        div()
            .id("git-diff-scroll")
            .relative()
            .overflow_hidden()
            .flex_1()
            .min_h_0()
            .flex()
            .font_family(family)
            .text_size(size)
            .line_height(LINE)
            .on_scroll(cx.listener(move |panel, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(LINE);
                let x = (panel.diff_x - delta.x)
                    .clamp(px(0.), (panel.diff_width.get() - code).max(px(0.)));
                let y = (panel.diff_y - delta.y).clamp(px(0.), panel.diff_max());
                if (x, y) != (panel.diff_x, panel.diff_y) {
                    (panel.diff_x, panel.diff_y) = (x, y);
                    panel.diff_glide = None;
                    panel.diff_change = None;
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .child(columns)
            .child(self.ruler(theme, cx))
            .into_any_element()
    }

    /// Where the changes are in the whole diff; click or drag to go there.
    fn ruler(&self, theme: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let doc = self.diff.clone();
        let panel = cx.entity().downgrade();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                let total = doc.total.max((bounds.size.height / LINE) as usize).max(1) as f32;
                for segment in &doc.segments {
                    if !matches!(segment.kind, Kind::Change(_)) {
                        continue;
                    }
                    let top = bounds.size.height * (segment.at as f32 / total);
                    let size = bounds.size.height * (segment.height() as f32 / total);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(bounds.left() + px(3.), bounds.top() + top),
                            gpui::size(px(4.), size.max(px(2.))),
                        ),
                        rgb(color(segment.kind, theme)),
                    ));
                }
                window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                let jump = move |y: Pixels, cx: &mut App| {
                    let _ = panel.update(cx, |panel, cx| {
                        let at = (y - bounds.top()) / bounds.size.height;
                        let content = LINE * panel.diff.total as f32;
                        panel.diff_y = (content * at - panel.diff_height.get() / 2.)
                            .clamp(px(0.), panel.diff_max());
                        panel.diff_glide = None;
                        panel.diff_change = None;
                        cx.notify();
                    });
                };
                let drag = jump.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                        jump(event.position.y, cx);
                    }
                });
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble
                        && event.dragging()
                        && bounds.contains(&event.position)
                    {
                        drag(event.position.y, cx);
                    }
                });
            },
        )
        .flex_none()
        .w(RULER)
        .h_full()
    }
}
