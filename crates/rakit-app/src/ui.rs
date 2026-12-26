//! Shared UI components. Screens take their controls from here instead of
//! styling their own, so sizes, shapes, and states stay the same everywhere.

use gpui::{prelude::*, *};
use rakit_core::theme::Theme;

/// Height of a button, input, or select.
pub const CONTROL_HEIGHT: f32 = 30.;
/// Corner radius of a control (`docs/design.md`).
pub const CONTROL_RADIUS: f32 = 6.;

/// The default, bordered button.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    base(id, label.into())
        .border_color(rgb(theme.control_border))
        .bg(rgb(theme.control))
        .text_color(rgb(theme.secondary))
        .hover(move |button| button.bg(rgb(theme.raised)).text_color(rgb(theme.heading)))
}

/// The one main action of a dialog or form.
pub fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    base(id, label.into())
        .border_color(rgb(theme.accent))
        .bg(rgb(theme.accent))
        .text_color(rgb(theme.accent_contrast))
        .font_weight(FontWeight::MEDIUM)
        .hover(|button| button.opacity(0.9))
}

fn base(id: impl Into<ElementId>, label: SharedString) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(CONTROL_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .px(px(12.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label.clone())
        .child(label)
}

pub trait Enabled: Styled + Sized {
    /// Dim a control whose action is not available. The handler still has to
    /// ignore the click.
    fn enabled(self, enabled: bool) -> Self {
        if enabled {
            self
        } else {
            self.opacity(0.45).cursor_default()
        }
    }
}

impl Enabled for Stateful<Div> {}

/// Width of the grabbable area of a resize handle.
pub const HANDLE_SIZE: f32 = 5.;

/// Where a resize handle draws its line.
#[derive(Clone, Copy, PartialEq)]
pub enum HandleLine {
    /// Between two areas, with a line that is always visible.
    Middle,
    /// Over the left edge of a panel that already has a border.
    Start,
    /// Over the right edge of a panel that already has a border.
    End,
}

/// The only resize handle. `axis` is the direction it is dragged. The caller
/// positions it and attaches the drag and keyboard handlers.
pub fn resize_handle(
    id: impl Into<ElementId>,
    axis: Axis,
    line: HandleLine,
    dragging: bool,
    theme: Theme,
) -> Stateful<Div> {
    let id = id.into();
    let group = SharedString::from(id.to_string());
    let horizontal = axis == Axis::Horizontal;
    let thickness = px(if dragging { 2. } else { 1. });
    div()
        .id(id)
        .group(group.clone())
        .flex_none()
        .flex()
        .when(!horizontal, |handle| handle.flex_col())
        .map(|handle| match line {
            HandleLine::Middle => handle.justify_center(),
            HandleLine::Start => handle.justify_start(),
            HandleLine::End => handle.justify_end(),
        })
        .map(|handle| {
            if horizontal {
                handle.w(px(HANDLE_SIZE)).cursor_col_resize()
            } else {
                handle.h(px(HANDLE_SIZE)).cursor_row_resize()
            }
        })
        .role(Role::Splitter)
        .focus_visible(move |handle| handle.bg(rgb(theme.accent_soft)))
        .child(
            div()
                .flex_none()
                .when(dragging, |mark| mark.bg(rgb(theme.accent)))
                .when(!dragging && line == HandleLine::Middle, |mark| {
                    mark.bg(rgb(theme.line))
                })
                .map(|mark| {
                    if horizontal {
                        mark.w(thickness).h_full()
                    } else {
                        mark.h(thickness).w_full()
                    }
                })
                .group_hover(group, move |mark| {
                    let mark = mark.bg(rgb(theme.accent));
                    if horizontal {
                        mark.w(px(2.))
                    } else {
                        mark.h(px(2.))
                    }
                }),
        )
}
