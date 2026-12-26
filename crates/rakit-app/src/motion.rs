//! Slide-in animations with RaKit's timings. GPUI shows the end state at once
//! when Reduce Motion is on. Only position moves, never opacity,
//! except for the menu bar popup, which floats over other apps.

use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc, time::Duration};

/// How long the menu bar popup takes to leave.
pub const TRAY_CLOSE: Duration = Duration::from_millis(130);

pub fn timing(millis: u64) -> Animation {
    Animation::new(Duration::from_millis(millis)).with_easing(ease_out_quint())
}

/// Each animation plays when the element first appears under its id.
pub trait Motion: Styled + IntoElement + Sized + 'static {
    /// Dialogs rise into place.
    fn dialog_in(self, id: &'static str) -> AnimationElement<Self> {
        self.with_animation(id, timing(180), |element, delta| {
            element.mt(px(24. * (1. - delta)))
        })
    }

    /// List rows slide in from the left, the later ones taking a little longer.
    fn row_in(self, id: impl Into<ElementId>, index: usize) -> AnimationElement<Self> {
        let millis = 140 + index.min(16) as u64 * 18;
        self.with_animation(id, timing(millis), |element, delta| {
            element.relative().left(px(-18. * (1. - delta)))
        })
    }

    /// Content replaced in place drops in from just above.
    fn drop_in(self, id: impl Into<ElementId>) -> AnimationElement<Self> {
        self.with_animation(id, timing(180), |element, delta| {
            element.relative().top(px(-10. * (1. - delta)))
        })
    }

    /// Menus, popups and bars under their anchor slide down.
    fn menu_in(self, id: &'static str) -> AnimationElement<Self> {
        self.with_animation(id, timing(140), |element, delta| {
            element.mt(px(-10. * (1. - delta)))
        })
    }

    /// The menu bar popup drops out of the menu bar and lifts back into it.
    fn tray_motion(self, closing: bool) -> AnimationElement<Self> {
        if closing {
            let animation = Animation::new(TRAY_CLOSE).with_easing(|t| t * t);
            self.with_animation("tray-out", animation, |element, delta| {
                element.mt(px(-16. * delta)).opacity(1. - delta)
            })
        } else {
            self.with_animation("tray-in", timing(220), |element, delta| {
                element.mt(px(-20. * (1. - delta))).opacity(delta)
            })
        }
    }

    /// Panels resting on the bottom edge slide up.
    fn rise_in(self, id: &'static str) -> AnimationElement<Self> {
        self.with_animation(id, timing(160), |element, delta| {
            element.mb(px(-16. * (1. - delta)))
        })
    }

    /// Overlays anchored to the right edge slide in whole.
    fn drawer_in(self, id: &'static str) -> AnimationElement<Self> {
        self.with_animation(id, timing(200), |element, delta| {
            element.mr(px(-320. * (1. - delta)))
        })
    }

    /// An in-flow dock on the right.
    fn slide_from_right(self, id: &'static str) -> AnimationElement<Self> {
        self.with_animation(id, timing(180), |element, delta| {
            element.relative().left(px(48. * (1. - delta)))
        })
    }
}

impl<E: Styled + IntoElement + 'static> Motion for E {}

/// A sidebar that widens from and narrows into the left edge, moving the cards
/// beside it along.
#[derive(Default)]
pub struct Reveal {
    shown: bool,
    seen: bool,
    turn: usize,
    since: Option<std::time::Instant>,
}

const REVEAL: Duration = Duration::from_millis(180);

impl Reveal {
    /// The first state is taken as is, so a restored sidebar does not move.
    pub fn set(&mut self, shown: bool) {
        if self.seen && shown != self.shown {
            self.turn += 1;
            self.since = Some(std::time::Instant::now());
        }
        (self.seen, self.shown) = (true, shown);
    }

    fn moving(&self) -> bool {
        self.since.is_some_and(|since| since.elapsed() < REVEAL)
    }

    /// Whether to draw the content: it stays while it narrows away.
    pub fn present(&self) -> bool {
        self.shown || self.moving()
    }

    /// `gap` is the space the row puts after the content, closed along with it.
    pub fn wrap(&self, content: Div, width: Pixels, gap: f32) -> AnyElement {
        let slot = div()
            .flex()
            .flex_none()
            .min_h_0()
            .justify_end()
            .overflow_hidden()
            .child(content.flex_none().w(width));
        if !self.moving() {
            return slot.into_any_element();
        }
        let shown = self.shown;
        slot.with_animation(
            ("reveal", self.turn),
            Animation::new(REVEAL).with_easing(ease_out_quint()),
            move |slot, delta| {
                let open = if shown { delta } else { 1. - delta };
                slot.w(width * open).mr(px(-gap * (1. - open)))
            },
        )
        .into_any_element()
    }
}

/// A panel that grows from and shrinks into the bottom edge, such as the composer.
#[derive(Default)]
pub struct Slot {
    shown: bool,
    animate: bool,
    /// Changes with every toggle, so each one plays its own animation.
    turn: usize,
    /// The content's natural height, measured as it is drawn.
    height: Rc<Cell<Pixels>>,
}

impl Slot {
    pub fn set(&mut self, shown: bool, animate: bool) {
        if shown != self.shown {
            self.shown = shown;
            self.animate = animate && self.height.get() > px(0.);
            self.turn += 1;
        }
    }

    /// Whether to draw the content: it stays while it shrinks away.
    pub fn present(&self) -> bool {
        self.shown || self.animate
    }

    pub fn wrap(&self, content: Div) -> AnyElement {
        let measure = self.height.clone();
        let content = content.flex_none().relative().child(
            canvas(
                move |bounds, _, _| measure.set(bounds.size.height),
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        );
        let slot = div()
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(content);
        if !self.animate {
            return slot.into_any_element();
        }
        let (shown, height) = (self.shown, self.height.get());
        slot.with_animation(("slot", self.turn), timing(140), move |slot, delta| {
            // Once open it sizes itself again, so a longer draft is not clipped.
            match shown {
                true if delta >= 1. => slot,
                true => slot.h(height * delta),
                false => slot.h(height * (1. - delta)),
            }
        })
        .into_any_element()
    }
}
