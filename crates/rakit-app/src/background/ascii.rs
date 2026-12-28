//! The animated ASCII rosette, a prototype background (D45).
//!
//! It ticks only while drawn in the active window, and rests after [`IDLE`] without
//! keyboard or mouse input. A hidden pane drops the state and its timer; an
//! inactive or idle window lets the last timer run out.

use gpui::{prelude::*, *};
use std::{
    f32::consts::TAU,
    time::{Duration, Instant},
};

pub(super) const KEY: &str = "ascii-rosette";
const COLUMNS: usize = 56;
const ROWS: usize = 28;
const TICK: Duration = Duration::from_millis(90);
const IDLE: Duration = Duration::from_secs(30);
/// A terminal cell is about this much wider than it is tall.
const CELL_WIDTH: f32 = 0.6;
const LINE_HEIGHT: f32 = 1.15;

struct Clock {
    step: usize,
    tick: Option<Task<()>>,
    last_input: Instant,
    _keys: Subscription,
}

impl Clock {
    fn new(cx: &mut Context<Self>) -> Self {
        let this = cx.weak_entity();
        // Intercept, so that keys a terminal consumes still count.
        let keys = cx.intercept_keystrokes(move |_, _, cx| {
            let _ = this.update(cx, Self::touch);
        });
        Self {
            step: 0,
            tick: None,
            last_input: Instant::now(),
            _keys: keys,
        }
    }

    /// Note user input. Redraw only to wake a resting animation.
    fn touch(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if rests(self.last_input, now) {
            cx.notify();
        }
        self.last_input = now;
    }
}

fn rests(last_input: Instant, now: Instant) -> bool {
    now.duration_since(last_input) >= IDLE
}

#[derive(IntoElement)]
pub(super) struct Rosette {
    pub color: u32,
}

impl RenderOnce for Rosette {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let clock = window.use_keyed_state(KEY, cx, |_, cx| Clock::new(cx));
        let moving = window.is_window_active() && !cx.reduce_motion();
        clock.update(cx, |clock, cx| {
            if moving && !rests(clock.last_input, Instant::now()) && clock.tick.is_none() {
                clock.tick = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(TICK).await;
                    let _ = this.update(cx, |clock, cx| {
                        clock.step += 1;
                        clock.tick = None;
                        cx.notify();
                    });
                }));
            }
        });
        let lines = frame(clock.read(cx).step);
        let color = rgba((self.color << 8) | 0x6b);
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                watch_mouse::<MouseMoveEvent>(&clock, window);
                watch_mouse::<MouseDownEvent>(&clock, window);
                watch_mouse::<ScrollEvent>(&clock, window);
                paint(&lines, color.into(), bounds, window, cx)
            },
        )
        .size_full()
    }
}

/// Count this kind of mouse event anywhere in the window as input.
fn watch_mouse<E: MouseEvent>(clock: &Entity<Clock>, window: &mut Window) {
    let clock = clock.downgrade();
    window.on_mouse_event(move |_: &E, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            let _ = clock.update(cx, Clock::touch);
        }
    });
}

/// Draw the grid centered, with the font sized to fit the pane.
fn paint(lines: &[String], color: Hsla, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let fit_width = f32::from(bounds.size.width) / (COLUMNS as f32 * CELL_WIDTH);
    let fit_height = f32::from(bounds.size.height) / (ROWS as f32 * LINE_HEIGHT);
    let size = fit_width.min(fit_height).min(9.).floor();
    if size < 3. {
        return;
    }
    let line_height = px(size * LINE_HEIGHT);
    let top = bounds.center().y - line_height * (ROWS as f32 / 2.);
    for (row, line) in lines.iter().enumerate() {
        let run = TextRun {
            len: line.len(),
            font: font("Menlo"),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line(line.clone().into(), px(size), &[run], None);
        let origin = point(
            bounds.center().x - shaped.width / 2.,
            top + line_height * row as f32,
        );
        let _ = shaped.paint(origin, line_height, TextAlign::Left, None, window, cx);
    }
}

/// Four petal rings that turn slowly and breathe.
fn frame(step: usize) -> Vec<String> {
    let time = step as f32 * TICK.as_secs_f32();
    let turn = time * 0.6;
    let breath = 1. + 0.05 * (time * 1.3).sin();
    (0..ROWS)
        .map(|row| {
            (0..COLUMNS)
                .map(|column| {
                    // Distances are in rows, so that the flower stays round.
                    let x = (column as f32 + 0.5 - COLUMNS as f32 / 2.) * CELL_WIDTH / LINE_HEIGHT;
                    let y = row as f32 + 0.5 - ROWS as f32 / 2.;
                    let radius = x.hypot(y);
                    let angle = y.atan2(x);
                    ['.', ':', '+', '#']
                        .into_iter()
                        .enumerate()
                        .find(|(ring, _)| {
                            let phase = turn + *ring as f32 * TAU / 16.;
                            let petal = (5. * (angle - phase * 0.4)).cos();
                            let target = (5. + *ring as f32 * 1.9 + petal * 2.) * breath;
                            (radius - target).abs() < 0.5
                        })
                        .map_or(' ', |(_, glyph)| glyph)
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{COLUMNS, IDLE, ROWS, frame, rests};
    use std::time::Instant;

    #[test]
    fn rests_only_after_the_idle_time() {
        let input = Instant::now();
        assert!(!rests(input, input));
        assert!(rests(input, input + IDLE));
    }

    #[test]
    fn frames_keep_their_size_and_move() {
        let first = frame(0);
        assert_eq!(first.len(), ROWS);
        assert!(first.iter().all(|line| line.len() == COLUMNS));
        assert!(first.iter().any(|line| line.contains('#')));
        assert_ne!(first, frame(5));
    }
}
