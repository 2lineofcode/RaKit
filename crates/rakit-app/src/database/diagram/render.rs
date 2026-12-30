use super::*;

impl Render for Diagram {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.moving = None;
        }
        let theme = Prefs::get(cx).theme;
        let layout = layout::build(
            &self.data,
            self.relation.as_deref(),
            self.expanded.as_deref(),
            &self.positions,
        );
        let (width, height) = layout.size;
        let (w, h) = self.frame_size();
        let zoom = self.zoom;
        let populated = !layout.cards.is_empty();
        if populated {
            self.pan.0 = self.pan.0.clamp(0., (width * zoom - w).max(0.));
            self.pan.1 = self.pan.1.clamp(0., (height * zoom - h).max(0.));
        }
        let pan = self.pan;
        let search = self.search.read(cx).value().trim().to_lowercase();
        let matches = |name: &str| !search.is_empty() && name.to_lowercase().contains(&search);
        let count = (!search.is_empty()).then(|| {
            layout
                .cards
                .iter()
                .filter(|card| matches(card.name))
                .count()
        });
        let toolbar = self.toolbar(populated, count, theme, window, cx);
        let emphasized = self
            .moving_name()
            .or(self.hovered.as_deref())
            .or(self.selected.as_deref());
        let links = layout
            .links
            .into_iter()
            .map(|link| {
                let highlight = emphasized == Some(link.from) || emphasized == Some(link.to);
                let opacity = if highlight {
                    255
                } else if emphasized.is_some() {
                    43
                } else {
                    173
                };
                (
                    link.route,
                    rgba((theme.accent << 8) | opacity),
                    if highlight { 2.5 } else { 1.8 },
                )
            })
            .collect::<Vec<_>>();
        let mini_scale = (154. / width).min(92. / height);
        let focus = self.relation.is_some();
        let shapes = layout
            .cards
            .iter()
            .map(|card| (card.position, card.height))
            .collect::<Vec<_>>();
        let frame = self.frame.clone();
        let weak = cx.weak_entity();
        let first_fit = populated && !self.fitted;
        let drawing = canvas(
            move |bounds, window, _| {
                if frame.replace(bounds) != bounds || (first_fit && bounds.size.width > px(0.)) {
                    window.on_next_frame(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            if first_fit && !this.fitted && bounds.size.width > px(0.) {
                                this.fitted = true;
                                this.zoom = (f32::from(bounds.size.width) / width).clamp(0.6, 1.);
                            }
                            cx.notify();
                        });
                    });
                }
            },
            move |bounds, _, window, _| {
                dots(bounds, theme, window);
                let at =
                    |(x, y): XY| bounds.origin + point(px(x * zoom - pan.0), px(y * zoom - pan.1));
                for (route, color, stroke) in links {
                    let mut path = PathBuilder::stroke(px(stroke * zoom));
                    let (base, end) = match route {
                        Route::Lines(points) => {
                            path.move_to(at(points[0]));
                            for &point in &points[1..] {
                                path.line_to(at(point));
                            }
                            (points[points.len() - 2], points[points.len() - 1])
                        }
                        Route::Curve(start, a, b, end) => {
                            path.move_to(at(start));
                            path.cubic_bezier_to(at(end), at(a), at(b));
                            (b, end)
                        }
                    };
                    if let Ok(path) = path.build() {
                        window.paint_path(path, color);
                    }
                    let direction = (end.0 - base.0).signum();
                    let arrow = (end.0 - 8. * direction, end.1);
                    let mut path = PathBuilder::fill();
                    path.move_to(at(end));
                    path.line_to(at((arrow.0, arrow.1 - 4.)));
                    path.line_to(at((arrow.0, arrow.1 + 4.)));
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(path, rgb(theme.accent));
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        let focused = self.focus.clone();
        let viewport = div()
            .id("diagram-canvas")
            .role(Role::Region)
            .aria_label(t("ER canvas"))
            .track_focus(&self.focus)
            .tab_index(0)
            .flex_1()
            .relative()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(theme.frame))
            .cursor_grab()
            .focus_visible(|item| item.border_1().border_color(rgb(theme.accent)))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Drag>, _, cx| {
                let drag = event.drag(cx);
                if drag.owner != cx.entity_id() {
                    return;
                }
                let delta = event.event.position - this.drag_start;
                let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
                let (sx, sy) = drag.start;
                if let Some(name) = &drag.name {
                    let previous = this.positions.insert(
                        name.clone(),
                        layout::clamp((sx + dx / this.zoom, sy + dy / this.zoom)),
                    );
                    this.moving.get_or_insert_with(|| (name.clone(), previous));
                } else {
                    this.pan = (sx - dx, sy - dy);
                }
                cx.notify();
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(20.));
                if event.modifiers.control || event.modifiers.platform {
                    let at = event.position - this.frame.get().origin;
                    this.zoom(
                        (f32::from(delta.y) * 0.012).exp(),
                        (at.x.into(), at.y.into()),
                    );
                } else {
                    this.pan.0 -= f32::from(delta.x);
                    this.pan.1 -= f32::from(delta.y);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape"
                    && (this.moving.is_some() || this.focus.is_focused(window))
                    && cx.stop_active_drag(window)
                {
                    if let Some((name, previous)) = this.moving.take() {
                        match previous {
                            Some(position) => {
                                this.positions.insert(name, position);
                            }
                            None => {
                                this.positions.remove(&name);
                            }
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if !this.focus.is_focused(window)
                    || key.modifiers.alt
                    || key.modifiers.platform
                    || key.modifiers.control
                {
                    return;
                }
                match key.key.as_str() {
                    "+" | "=" => this.zoom_center(1.2),
                    "-" => this.zoom_center(1. / 1.2),
                    "0" => this.fit(),
                    "left" => this.pan.0 -= 40.,
                    "right" => this.pan.0 += 40.,
                    "up" => this.pan.1 -= 40.,
                    "down" => this.pan.1 += 40.,
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(drawing)
            .child(
                div()
                    .id("diagram-pan")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.drag_start = event.position;
                            focused.focus(window, cx);
                        }),
                    )
                    .on_drag(
                        Drag {
                            owner: cx.entity_id(),
                            name: None,
                            start: pan,
                        },
                        |_, _, _, cx| cx.new(|_| Empty),
                    ),
            )
            .children(
                layout
                    .cards
                    .iter()
                    .filter(|card| Some(card.name) != self.moving_name())
                    .chain(
                        layout
                            .cards
                            .iter()
                            .filter(|card| Some(card.name) == self.moving_name()),
                    )
                    .map(|card| self.card(card, matches(card.name), theme, cx)),
            )
            .when(
                shapes.len() > 1 && w > 0. && (w < width * zoom - 1. || h < height * zoom - 1.),
                |view| view.child(self.mini_map(shapes, mini_scale, (width, height), theme, cx)),
            )
            .when(!populated || self.error.is_some(), |view| {
                view.child(
                    div()
                        .absolute()
                        .left(px(12.))
                        .top(px(12.))
                        .text_color(rgb(if self.error.is_some() {
                            theme.error
                        } else {
                            theme.muted
                        }))
                        .child(t(self.error.unwrap_or(if self.loading.is_some() {
                            "Loading relationships…"
                        } else {
                            "No tables"
                        }))),
                )
            });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(rgb(theme.frame))
            .child(toolbar)
            .child(viewport)
            .when(self.data.truncated, |pane| {
                pane.child(
                    div()
                        .bg(rgb(theme.panel))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(ui_text(11.))
                        .child(t(if focus {
                            "Table diagram limit reached."
                        } else {
                            "Diagram limit reached. Open a table to see its direct relationships."
                        })),
                )
            })
            .when_some(self.export_error, |pane, error| {
                pane.child(
                    div()
                        .bg(rgb(theme.panel))
                        .text_color(rgb(theme.error))
                        .px(px(8.))
                        .py(px(4.))
                        .text_size(ui_text(11.))
                        .child(t(error)),
                )
            })
    }
}

fn dots(bounds: Bounds<Pixels>, theme: Theme, window: &mut Window) {
    let step = 16;
    let color = rgb(theme.control_border);
    for x in (0..f32::from(bounds.size.width) as i32).step_by(step) {
        for y in (0..f32::from(bounds.size.height) as i32).step_by(step) {
            window.paint_quad(fill(
                Bounds::new(
                    bounds.origin + point(px(x as f32), px(y as f32)),
                    size(px(1.), px(1.)),
                ),
                color,
            ));
        }
    }
}
