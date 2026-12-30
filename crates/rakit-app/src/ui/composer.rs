use super::*;

/// Room around the [`composer_card`], at least as wide as its glow.
pub const COMPOSER_MARGIN: f32 = 10.;

/// The command composer: a card floating over the terminal that glows in the
/// accent color while it has the keyboard.
pub fn composer_card(focused: bool, theme: Theme) -> Div {
    let (border, shadow, blur) = if focused {
        (
            rgba((theme.accent << 8) | 0x90),
            rgba((theme.accent << 8) | 0x24),
            8.,
        )
    } else {
        (rgb(theme.line), rgba(0x0000_0014), 6.)
    };
    div()
        .relative()
        // Inserted with the focus, so it runs once each time the focus arrives.
        .when(focused, |card| card.child(composer_sweep(theme)))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(10.))
        .px(px(12.))
        .pt(px(10.))
        .pb(px(8.))
        .rounded(px(CARD_RADIUS + 2.))
        // A hairline: one device pixel on a Retina screen.
        .border(px(0.5))
        .border_color(border)
        // Opaque, so the shadow does not show through the card.
        .bg(rgb(theme.terminal.background))
        .shadow(vec![BoxShadow {
            color: shadow.into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        }])
}

/// A light that runs once around the [`composer_card`]. Reduce Motion jumps to
/// its end, where nothing is drawn.
fn composer_sweep(theme: Theme) -> impl IntoElement {
    /// Length of the tail, and the pieces it fades over.
    const TAIL: f32 = 140.;
    const STEPS: u32 = 20;
    let color = theme.accent;
    div().absolute().inset_0().with_animation(
        "composer-sweep",
        Animation::new(std::time::Duration::from_millis(700)).with_easing(ease_in_out),
        move |layer, delta| {
            layer.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        if delta >= 1. {
                            return;
                        }
                        let radius = CARD_RADIUS + 2.;
                        let width = f32::from(bounds.size.width);
                        let height = f32::from(bounds.size.height);
                        let length =
                            2. * (width + height - 4. * radius) + std::f32::consts::TAU * radius;
                        // The head leaves the end of the loop until the tail is in.
                        let head = delta * (length + TAIL);
                        for step in 0..STEPS {
                            let from = head - TAIL * (step + 1) as f32 / STEPS as f32;
                            let to = head - TAIL * step as f32 / STEPS as f32;
                            let (from, to) = (from.max(0.), to.min(length));
                            if to <= from {
                                continue;
                            }
                            let at = |along| {
                                let (x, y) = on_rounded_rect(width, height, radius, along);
                                bounds.origin + point(px(x), px(y))
                            };
                            let mut line = PathBuilder::stroke(px(1.5));
                            line.move_to(at(from));
                            // Short chords keep the corners round.
                            let chords = ((to - from) / 3.).ceil() as u32;
                            for chord in 1..=chords {
                                line.line_to(at(from + (to - from) * chord as f32 / chords as f32));
                            }
                            let fade = 1. - step as f32 / STEPS as f32;
                            if let Ok(line) = line.build() {
                                window.paint_path(line, rgba((color << 8) | (fade * 255.) as u32));
                            }
                        }
                    },
                )
                .size_full(),
            )
        },
    )
}

/// The point `along` a rounded rectangle's edge, clockwise from the end of its
/// top left corner.
fn on_rounded_rect(width: f32, height: f32, radius: f32, along: f32) -> (f32, f32) {
    use std::f32::consts::{FRAC_PI_2, PI};
    let (across, down) = (width - 2. * radius, height - 2. * radius);
    let arc = FRAC_PI_2 * radius;
    let corner = |x: f32, y: f32, start: f32, along: f32| {
        let angle = start + along / radius;
        (x + radius * angle.cos(), y + radius * angle.sin())
    };
    let mut left = along;
    for side in 0..4 {
        let straight = if side % 2 == 0 { across } else { down };
        if left <= straight {
            return match side {
                0 => (radius + left, 0.),
                1 => (width, radius + left),
                2 => (width - radius - left, height),
                _ => (0., height - radius - left),
            };
        }
        left -= straight;
        if left <= arc {
            return match side {
                0 => corner(width - radius, radius, -FRAC_PI_2, left),
                1 => corner(width - radius, height - radius, 0., left),
                2 => corner(radius, height - radius, FRAC_PI_2, left),
                _ => corner(radius, radius, PI, left),
            };
        }
        left -= arc;
    }
    (radius, 0.)
}

#[cfg(test)]
mod sweep_tests {
    use super::on_rounded_rect;

    #[test]
    fn the_sweep_path_is_continuous_and_closed() {
        let (width, height, radius) = (400., 80., 12.);
        let length = 2. * (width + height - 4. * radius) + std::f32::consts::TAU * radius;
        let at = |along| on_rounded_rect(width, height, radius, along);
        let mut last = at(0.);
        for step in 1..=length as u32 {
            let next = at(step as f32);
            assert!((next.0 - last.0).hypot(next.1 - last.1) < 1.01);
            last = next;
        }
        let end = at(length);
        assert!((end.0 - radius).abs() < 0.01 && end.1.abs() < 0.01);
    }
}
