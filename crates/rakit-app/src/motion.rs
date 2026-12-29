//! Entrance and exit animations. GPUI shows the end state at once when Reduce
//! Motion is on. Position moves without opacity (D16), except for the Git dialog
//! (D37). The menu bar popup moves its whole window instead (see `menu_bar`).

use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc, time::Duration};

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

    /// Git list rows fade up one after another.
    fn row_in(self, id: impl Into<ElementId>, index: usize) -> AnimationElement<Self> {
        let wait = index.min(12) as f32 * 22.;
        let total = wait + 220.;
        let animation = Animation::new(Duration::from_millis(total as u64));
        self.with_animation(id, animation, move |element, delta| {
            let shown = ease_out_quint()(((delta * total - wait) / 220.).clamp(0., 1.));
            element
                .relative()
                .top(px(10. * (1. - shown)))
                .opacity(shown)
        })
    }

    /// Git content fades in while it settles upwards.
    fn fade_up(self, id: impl Into<ElementId>) -> AnimationElement<Self> {
        self.with_animation(id, timing(240), |element, delta| {
            element.relative().top(px(8. * (1. - delta))).opacity(delta)
        })
    }

    /// Git menus fade while they drop from their anchor.
    fn pop_in(self, id: impl Into<ElementId>) -> AnimationElement<Self> {
        self.with_animation(id, timing(160), |element, delta| {
            element.mt(px(-8. * (1. - delta))).opacity(delta)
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

/// A column that changes width in place, such as a sidebar with a mini mode.
#[derive(Default)]
pub struct Widen {
    from: Pixels,
    to: Pixels,
    turn: usize,
    since: Option<std::time::Instant>,
}

impl Widen {
    pub fn wrap(&mut self, content: Div, width: Pixels) -> AnyElement {
        if width != self.to {
            // The first width is taken as is.
            if self.to > px(0.) {
                self.turn += 1;
                self.since = Some(std::time::Instant::now());
            }
            (self.from, self.to) = (self.to, width);
        }
        let slot = content.flex_none().overflow_hidden().w(width);
        if self.since.is_none_or(|since| since.elapsed() >= REVEAL) {
            return slot.into_any_element();
        }
        let (from, to) = (self.from, self.to);
        slot.with_animation(
            ("widen", self.turn),
            Animation::new(REVEAL).with_easing(ease_out_quint()),
            move |slot, delta| slot.w(from + (to - from) * delta),
        )
        .into_any_element()
    }
}

/// A floating control that slides into view and back out. The caller clips it.
#[derive(Default)]
pub struct Peek {
    shown: bool,
    turn: usize,
    since: Option<std::time::Instant>,
}

impl Peek {
    pub fn set(&mut self, shown: bool) {
        if shown != self.shown {
            self.shown = shown;
            self.turn += 1;
            self.since = Some(std::time::Instant::now());
        }
    }

    fn moving(&self) -> bool {
        self.since.is_some_and(|since| since.elapsed() < REVEAL)
    }

    /// Whether to draw the content: it stays while it slides away.
    pub fn present(&self) -> bool {
        self.shown || self.moving()
    }

    /// `hidden` is how far down (negative: up) the content sits when gone.
    pub fn wrap(&self, content: Stateful<Div>, hidden: Pixels) -> AnyElement {
        let content = content.relative();
        if !self.moving() {
            return content.into_any_element();
        }
        let shown = self.shown;
        content
            .with_animation(("peek", self.turn), timing(180), move |content, delta| {
                content.top(hidden * if shown { 1. - delta } else { delta })
            })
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
