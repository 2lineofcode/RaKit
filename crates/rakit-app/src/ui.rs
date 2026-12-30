//! Shared UI components. Screens take their controls from here instead of
//! styling their own, so sizes, shapes, and states stay the same everywhere.

use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Sizable,
    checkbox::Checkbox,
    input::{Input, InputState, Textarea, TextareaState},
    scroll::{Scrollbar, ScrollbarHandle},
    tooltip::Tooltip,
};
use gpui_kit::component::{WindowExt as _, label::Label, notification::Notification};
use rakit_core::theme::Theme;
use std::time::Duration;

mod buttons;
mod cards;
mod composer;
mod dialogs;
mod fields;
mod menus;
mod navigation;
mod scrolling;
mod shortcuts;
mod toast;

pub use buttons::*;
pub use cards::*;
pub use composer::*;
pub use dialogs::*;
pub use fields::*;
pub use menus::*;
pub use navigation::*;
pub use scrolling::*;
pub use shortcuts::*;
pub use toast::*;
#[cfg(target_os = "linux")]
mod prompt;

#[cfg(target_os = "linux")]
pub use prompt::install_prompts;

/// Height of a button, input, or select.
pub const CONTROL_HEIGHT: f32 = 28.;
/// Height of compact controls: tabs, header icons, tree rows.
pub const COMPACT_HEIGHT: f32 = 24.;
/// Corner radius of a control (`docs/design.md`).
pub const CONTROL_RADIUS: f32 = 6.;
/// Corner radius of cards, popups, and dialogs.
pub const CARD_RADIUS: f32 = 10.;
/// Space between cards and around the window edge.
pub const GAP: f32 = 6.;

/// Scale rem-based library chrome within this element, including deferred popovers.
pub fn scale_rem(scale: f32, child: impl IntoElement) -> impl IntoElement {
    RemScope {
        scale,
        child: child.into_any_element(),
    }
}

struct RemScope {
    scale: f32,
    child: AnyElement,
}

impl Element for RemScope {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let layout = window.with_rem_size(Some(window.rem_size() * self.scale), |window| {
            self.child.request_layout(window, cx)
        });
        (layout, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_rem_size(Some(window.rem_size() * self.scale), |window| {
            self.child.prepaint(window, cx)
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_rem_size(Some(window.rem_size() * self.scale), |window| {
            self.child.paint(window, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{div, scale_rem};
    use gpui::{Context, Render, TestAppContext, Window, deferred, prelude::*, px, rems};

    struct RemTest;

    impl Render for RemTest {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            window.set_rem_size(px(16.));
            div()
                .child(scale_rem(
                    0.75,
                    deferred(
                        div()
                            .size(rems(1.))
                            .debug_selector(|| "scaled-popup".into()),
                    ),
                ))
                .child(div().size(rems(1.)).debug_selector(|| "unscaled".into()))
        }
    }

    #[gpui::test]
    fn rem_scale_reaches_popovers_without_affecting_siblings(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| RemTest);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(cx.debug_bounds("scaled-popup").unwrap().size.width, px(12.));
        assert_eq!(cx.debug_bounds("unscaled").unwrap().size.width, px(16.));
    }
}
