use super::*;

impl Diagram {
    pub(super) fn mini_map(
        &self,
        shapes: Vec<(XY, f32)>,
        scale: f32,
        (width, height): XY,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (w, h) = self.frame_size();
        let (x, y) = self.pan;
        let zoom = self.zoom;
        let frame = Rc::new(Cell::new(Bounds::default()));
        let read_frame = frame.clone();
        div()
            .id("diagram-minimap")
            .role(Role::Region)
            .aria_label(t("Diagram minimap"))
            .absolute()
            .right(px(12.))
            .bottom(px(13.))
            .w(px(width * scale))
            .h(px(height * scale))
            .rounded(px(5.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .block_mouse_except_scroll()
            .tab_index(0)
            .cursor_crosshair()
            .tooltip(|window, cx| crate::ui::tooltip(t("Diagram minimap")).build(window, cx))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let at = (event.position - read_frame.get().origin) / scale;
                    this.center((at.x.into(), at.y.into()));
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                let (dx, dy) = match event.keystroke.key.as_str() {
                    "left" => (-w / 2., 0.),
                    "right" => (w / 2., 0.),
                    "up" => (0., -h / 2.),
                    "down" => (0., h / 2.),
                    _ => return,
                };
                this.pan = (this.pan.0 + dx, this.pan.1 + dy);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                canvas(
                    move |bounds, _, _| frame.set(bounds),
                    move |bounds, _, window, _| {
                        let rect = |x, y, w, h| {
                            Bounds::new(
                                bounds.origin + point(px(x * scale), px(y * scale)),
                                size(px(w * scale), px(h * scale)),
                            )
                        };
                        for ((x, y), height) in shapes {
                            window.paint_quad(fill(rect(x, y, WIDTH, height), rgb(theme.muted)));
                        }
                        window.paint_quad(quad(
                            rect(
                                x / zoom,
                                y / zoom,
                                (w / zoom).min(width),
                                (h / zoom).min(height),
                            ),
                            px(0.),
                            rgb(theme.accent_soft),
                            px(1.),
                            rgb(theme.accent),
                            BorderStyle::Solid,
                        ));
                    },
                )
                .size_full(),
            )
    }
}
