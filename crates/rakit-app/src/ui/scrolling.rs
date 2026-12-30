use super::*;

/// A scrollbar laid over a scroll area that cannot hold it itself, from `top`
/// down. The parent is `relative` and as large as the area.
pub fn scrollbar<H: ScrollbarHandle + Clone>(
    id: &'static str,
    handle: &H,
    axis: Axis,
    top: f32,
) -> Div {
    div()
        .absolute()
        .top(px(top))
        .bottom_0()
        .left_0()
        .right_0()
        .child(
            Scrollbar::new(handle)
                .id(id)
                .axis(axis)
                .viewport_from_layout(),
        )
}

const SCROLL_LANE: f32 = 12.;

/// A list of long lines with the scrollbar that shows it moves sideways.
/// `list` must be tracked by `handle`.
pub fn sideways_list(id: &'static str, list: UniformList, handle: &UniformListScrollHandle) -> Div {
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .size_full()
        // The bar gets its own lane, so it never covers the last line.
        .child(div().size_full().pb(px(SCROLL_LANE)).child(list))
        .child(scrollbar(id, handle, Axis::Horizontal, 0.))
}

/// Width of the grabbable area of a resize handle.
pub const HANDLE_SIZE: f32 = 5.;

/// Where a resize handle draws its line.
#[derive(Clone, Copy, PartialEq)]
pub enum HandleLine {
    /// Between two areas, with a line that is always visible.
    Middle,
    /// In the space between two cards, invisible until used.
    Gap,
    /// Over the right edge of a panel that already has a border.
    End,
}

/// Put a `HandleLine::Gap` handle between two cards of a row spaced by `GAP`:
/// it sits centered in the gap and takes no width of its own.
pub fn between_cards(handle: Stateful<Div>) -> Stateful<Div> {
    handle.mx(px(-(GAP + HANDLE_SIZE) / 2.))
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
            HandleLine::Middle | HandleLine::Gap => handle.justify_center(),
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
