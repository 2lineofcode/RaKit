use super::*;

pub fn segmented(theme: Theme) -> Stateful<Div> {
    div()
        .id("segmented")
        .role(Role::TabList)
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(CARD_RADIUS))
        .bg(rgb(theme.control))
}

/// Where the segments of a [`sliding_segments`] are, kept between frames.
#[derive(Default)]
pub struct Slide {
    spots: std::rc::Rc<std::cell::RefCell<Vec<Bounds<Pixels>>>>,
    from: usize,
    to: usize,
}

/// Underlines the selected tab with a bar that slides from the previous one.
/// Draw the returned bar and the tabs inside one relative row.
pub fn sliding_underline(
    slide: &mut Slide,
    selected: usize,
    tabs: Vec<Stateful<Div>>,
    theme: Theme,
) -> Vec<AnyElement> {
    if slide.to != selected {
        (slide.from, slide.to) = (slide.to, selected);
    }
    let spots = slide.spots.borrow().clone();
    let bar = spots.get(selected).copied().map(|to| {
        let from = spots.get(slide.from).copied().unwrap_or(to);
        div()
            .absolute()
            .h(px(2.))
            .bg(rgb(theme.accent))
            .with_animation(
                ("tab-underline", slide.from * 64 + selected),
                crate::motion::timing(260),
                move |bar, delta| {
                    let mix = |a: Pixels, b: Pixels| a + (b - a) * delta;
                    bar.left(mix(from.left(), to.left()))
                        .top(mix(from.bottom(), to.bottom()) - px(2.))
                        .w(mix(from.size.width, to.size.width))
                },
            )
    });
    let count = tabs.len();
    let origin = std::rc::Rc::new(std::cell::Cell::new(Point::default()));
    let start = origin.clone();
    // Prepainted first, so the tabs can measure themselves against it.
    let mut row = vec![
        canvas(
            move |bounds, _, _| start.set(bounds.origin),
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element(),
    ];
    row.extend(tabs.into_iter().enumerate().map(|(index, tab)| {
        let (spots, origin) = (slide.spots.clone(), origin.clone());
        tab.relative()
            .child(
                canvas(
                    move |bounds, window, _| {
                        let mut spots = spots.borrow_mut();
                        spots.resize(count, Bounds::default());
                        // Reaches under the two pixel border of the tab.
                        let spot = Bounds::new(
                            bounds.origin - origin.get(),
                            size(bounds.size.width, bounds.size.height + px(2.)),
                        );
                        if spots[index] != spot {
                            spots[index] = spot;
                            window.request_animation_frame();
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .into_any_element()
    }));
    row.extend(bar.map(IntoElement::into_any_element));
    row
}

/// A [`segmented`] control whose selection slides from the previous segment.
pub fn sliding_segments(
    slide: &mut Slide,
    selected: usize,
    segments: Vec<Stateful<Div>>,
    theme: Theme,
) -> Stateful<Div> {
    if slide.to != selected {
        (slide.from, slide.to) = (slide.to, selected);
    }
    let spots = slide.spots.borrow().clone();
    let pill = spots.get(selected).copied().map(|to| {
        let from = spots.get(slide.from).copied().unwrap_or(to);
        div()
            .absolute()
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface))
            .with_animation(
                ("segment-pill", slide.from * 64 + selected),
                crate::motion::timing(260),
                move |pill, delta| {
                    let mix = |a: Pixels, b: Pixels| a + (b - a) * delta;
                    pill.left(mix(from.left(), to.left()))
                        .top(mix(from.top(), to.top()))
                        .w(mix(from.size.width, to.size.width))
                        .h(mix(from.size.height, to.size.height))
                },
            )
    });
    let measured = pill.is_some();
    let count = segments.len();
    // Prepainted first, so the segments can measure themselves against it.
    let origin = std::rc::Rc::new(std::cell::Cell::new(Point::default()));
    let start = origin.clone();
    segmented(theme)
        .relative()
        .child(
            canvas(
                move |bounds, _, _| start.set(bounds.origin),
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .children(pill)
        .children(segments.into_iter().enumerate().map(|(index, segment)| {
            let (spots, origin) = (slide.spots.clone(), origin.clone());
            segment
                .relative()
                // The pill paints the selection once it knows where to be.
                .when(measured && index == selected, |segment| {
                    segment
                        .bg(transparent_black())
                        .border_color(transparent_black())
                })
                .child(
                    canvas(
                        move |bounds, window, _| {
                            let mut spots = spots.borrow_mut();
                            spots.resize(count, Bounds::default());
                            // The canvas sits inside the segment's one pixel border.
                            let spot = Bounds::new(
                                bounds.origin - origin.get() - point(px(1.), px(1.)),
                                size(bounds.size.width + px(2.), bounds.size.height + px(2.)),
                            );
                            if spots[index] != spot {
                                spots[index] = spot;
                                window.refresh();
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                )
        }))
}

pub fn segment(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    theme: Theme,
) -> Stateful<Div> {
    segment_frame(id, selected, theme)
        .px(px(12.))
        .child(label.into())
}

/// A compact tab with a tooltip and an accessible name.
pub fn icon_segment(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    selected: bool,
    theme: Theme,
) -> Stateful<Div> {
    let hint = hint.into();
    segment_frame(id, selected, theme)
        .w(px(CONTROL_HEIGHT + 8.))
        .justify_center()
        .aria_label(label)
        .tab_index(0)
        .tooltip(move |window, cx| tooltip(hint.clone()).build(window, cx))
        .child(crate::icons::icon(
            glyph,
            14.,
            if selected {
                theme.accent
            } else {
                theme.secondary
            },
        ))
}

fn segment_frame(id: impl Into<ElementId>, selected: bool, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Tab)
        .aria_selected(selected)
        .flex_none()
        .flex()
        .items_center()
        .h(px(COMPACT_HEIGHT))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(transparent_black())
        .cursor_pointer()
        .text_color(rgb(theme.secondary))
        .when(selected, |tab| {
            tab.bg(rgb(theme.surface))
                .border_color(rgb(theme.line))
                .text_color(rgb(theme.heading))
                .font_weight(FontWeight::MEDIUM)
        })
        .when(!selected, |tab| {
            tab.hover(move |tab| tab.bg(rgb(theme.raised)))
        })
        .focus_visible(move |tab| tab.border_color(rgb(theme.accent)))
}

/// A document tab keeps the close target in place as the pointer moves.
pub fn document_tab(
    index: usize,
    label: String,
    icon: (&'static str, u32),
    selected: bool,
    dirty: bool,
    close: Stateful<Div>,
    theme: Theme,
) -> Stateful<Div> {
    let group = SharedString::from(format!("document-{index}"));
    segment_frame(("document", index), selected, theme)
        .group(group.clone())
        .h(px(CONTROL_HEIGHT))
        .max_w(px(210.))
        .pl(px(9.))
        .pr(px(3.))
        .gap(px(6.))
        .when(selected, |tab| {
            tab.bg(rgb(theme.accent_soft))
                .border_color(transparent_black())
        })
        .child(crate::icons::icon(icon.0, 15., icon.1).flex_none())
        .child(div().min_w_0().truncate().child(label))
        .when(dirty, |tab| {
            tab.child(
                div()
                    .flex_none()
                    .size(px(6.))
                    .rounded_full()
                    .bg(rgb(theme.accent)),
            )
        })
        .child(close.size(px(20.)).when(!selected, |button| {
            button
                .invisible()
                .group_hover(group, |button| button.visible())
        }))
}

/// One tab of a page's main sections: an icon and a name.
pub fn page_tab(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: impl Into<SharedString>,
    selected: bool,
    theme: Theme,
) -> Stateful<Div> {
    // The segment holds its label; reversed, the icon leads it.
    segment(id, label, selected, theme)
        .h(px(CONTROL_HEIGHT))
        .flex_row_reverse()
        .gap(px(6.))
        .child(crate::icons::icon(
            glyph,
            14.,
            if selected { theme.accent } else { theme.muted },
        ))
}

/// The row that holds a page's [`page_tab`]s, above everything else on it.
pub fn page_tabs(tabs: impl IntoIterator<Item = impl IntoElement>, theme: Theme) -> Div {
    div()
        .flex_none()
        .flex()
        .px(px(16.))
        .py(px(10.))
        .border_b_1()
        .border_color(rgb(theme.line))
        .child(segmented(theme).children(tabs))
}

pub fn page_number(
    id: impl Into<ElementId>,
    label: String,
    current: bool,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .min_w(px(24.))
        .h(px(23.))
        .px(px(4.))
        .rounded(px(4.))
        .cursor_pointer()
        .tab_index(0)
        .text_size(ui_text(12.))
        .map(|link| {
            if current {
                link.bg(rgb(theme.accent_soft))
                    .text_color(rgb(theme.accent))
            } else {
                link.text_color(rgb(theme.secondary))
                    .hover(|link| link.bg(rgb(theme.raised)))
            }
        })
        .child(label)
}
