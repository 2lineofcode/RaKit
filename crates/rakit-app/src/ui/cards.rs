use super::*;

const CARD_GRID_PADDING: f32 = 16.;
const CARD_GRID_GAP: f32 = 8.;

pub fn card_grid_columns(window: &Window) -> u16 {
    let width = f32::from(window.viewport_size().width) - 2. * (GAP + CARD_GRID_PADDING);
    ((width + CARD_GRID_GAP) / (248. + CARD_GRID_GAP)).max(1.) as u16
}

pub fn card_grid(id: &'static str, columns: u16) -> Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .grid()
        .grid_cols(columns)
        .content_start()
        .gap(px(CARD_GRID_GAP))
        .px(px(CARD_GRID_PADDING))
        .pb(px(12.))
        .overflow_y_scroll()
}

/// Virtualize whole rows so the final partial row keeps the same column widths.
pub fn virtual_card_grid(
    id: &'static str,
    columns: u16,
    count: usize,
    card: impl Fn(usize, &mut Window, &mut App) -> Stateful<Div> + 'static,
) -> UniformList {
    let width = usize::from(columns);
    uniform_list(id, count.div_ceil(width), move |range, window, cx| {
        range
            .map(|row| {
                let first = row * width;
                div()
                    .w_full()
                    .grid()
                    .grid_cols(columns)
                    .gap(px(CARD_GRID_GAP))
                    .px(px(CARD_GRID_PADDING))
                    .pb(px(CARD_GRID_GAP))
                    .children(
                        (first..(first + width).min(count))
                            .map(|i| div().min_w_0().child(card(i, window, cx))),
                    )
            })
            .collect()
    })
    .flex_1()
    .min_h_0()
}

pub fn grid_card(id: impl Into<ElementId>, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .min_w_0()
        .gap(px(8.))
        .p(px(12.))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.panel))
        .hover(move |card| card.border_color(rgba((theme.accent << 8) | 0x80)))
}

/// An icon and title centered in the available space; add actions as children.
pub fn empty_state(glyph: &'static str, title: &'static str, theme: Theme) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .text_center()
        .gap(px(10.))
        .px(px(16.))
        .py(px(24.))
        .child(
            div()
                .size(px(48.))
                .mb(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(14.))
                .bg(rgb(theme.control))
                .child(crate::icons::icon(glyph, 24., theme.secondary)),
        )
        .child(
            div()
                .text_size(ui_text(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.heading))
                .child(title),
        )
}

/// A quiet pill for a count or a state; `tone` colors one that needs notice.
pub fn badge(text: String, tone: Option<u32>, theme: Theme) -> Div {
    let base = div()
        .flex_none()
        .px(px(7.))
        .py(px(2.))
        .rounded_full()
        .border_1();
    match tone {
        Some(tone) => base
            .border_color(rgba((tone << 8) | 0x59))
            .bg(rgba((tone << 8) | 0x1f))
            .text_color(rgb(tone)),
        None => base
            .border_color(rgb(theme.line))
            .bg(rgb(theme.control))
            .text_color(rgb(theme.secondary)),
    }
    .child(text)
}

/// A card on the window frame. GPUI clips to rectangles only, so the corners
/// are masked with the frame color over whatever the content paints.
pub fn card(content: impl IntoElement, frame: Rgba) -> Div {
    let width = CARD_RADIUS;
    div()
        .relative()
        .flex()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(content)
        .child(
            div()
                .absolute()
                .top(px(-width))
                .bottom(px(-width))
                .left(px(-width))
                .right(px(-width))
                .border(px(width))
                .border_color(frame)
                .rounded(px(width * 2.)),
        )
}

/// A named group of rows: a quiet label above a borderless card.
pub fn group(title: impl Into<SharedString>, rows: Vec<AnyElement>, theme: Theme) -> Div {
    div()
        .flex_none()
        .child(
            div()
                .mb(px(8.))
                .text_color(rgb(theme.muted))
                .child(title.into()),
        )
        .child(
            div()
                .rounded(px(CARD_RADIUS))
                .bg(rgb(theme.panel))
                .children(rows.into_iter().enumerate().map(|(index, row)| {
                    div()
                        .when(index > 0, |line| {
                            line.child(div().mx(px(16.)).h(px(1.)).bg(rgb(theme.line)))
                        })
                        .child(row)
                })),
        )
}

/// A selectable row of a list or tree. Hover is a faint tint and selection a
/// stronger one, so both stay apart. The caller sets the height and content.
pub fn list_row(id: impl Into<ElementId>, selected: bool, theme: Theme) -> Stateful<Div> {
    let tint = |color: u32, alpha: u32| rgba((color << 8) | alpha);
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .rounded(px(CONTROL_RADIUS))
        .cursor_pointer()
        .map(|row| {
            if selected {
                row.bg(tint(theme.heading, 0x22))
            } else {
                row.hover(move |row| row.bg(tint(theme.heading, 0x0c)))
            }
        })
}
