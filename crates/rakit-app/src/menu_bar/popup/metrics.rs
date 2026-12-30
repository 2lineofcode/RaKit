use super::*;

impl Popup {
    pub(super) fn detail<const N: usize>(
        &self,
        label: &'static str,
        tag: String,
        badge: Option<(&'static str, u32)>,
        rows: [(&'static str, String); N],
        theme: Theme,
        cx: &Context<Self>,
    ) -> Popover {
        details(label, tag, badge, rows, theme)
            .open(self.details == Some(label))
            .on_open_change(cx.listener(move |this, open: &bool, _, cx| {
                if *open {
                    this.details = Some(label);
                } else if this.details == Some(label) {
                    this.details = None;
                }
                cx.notify();
            }))
    }
}

fn details<const N: usize>(
    label: &'static str,
    tag: String,
    badge: Option<(&'static str, u32)>,
    rows: [(&'static str, String); N],
    theme: Theme,
) -> Popover {
    let button = Button::new("details-trigger")
        .ghost()
        .xsmall()
        .h(px(18.))
        .min_w_0()
        .px(px(3.))
        .rounded_full()
        .bg(rgb(theme.control))
        .child(match badge {
            Some((glyph, color)) => icon(glyph, 10., color).into_any_element(),
            None => div()
                .text_size(ui_text(10.))
                .text_color(rgb(theme.muted))
                .child(tag)
                .into_any_element(),
        });
    Popover::new(label)
        .trigger(button)
        .appearance(false)
        .anchor(if label == "RAM" {
            Anchor::TopRight
        } else {
            Anchor::TopLeft
        })
        .offset(px(4.))
        .content(move |_, _, _| {
            div()
                .min_w(px(180.))
                .max_w(px(320.))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(theme.control_border))
                .bg(rgb(theme.panel))
                .shadow_lg()
                .font_family(".SystemUIFont")
                .line_height(relative(1.18))
                .text_size(ui_text(12.))
                .text_color(rgb(theme.text))
                .children(rows.iter().map(|(label, value)| {
                    div()
                        .flex()
                        .justify_between()
                        .items_baseline()
                        .gap(px(12.))
                        .py(px(4.))
                        .child(div().text_color(rgb(theme.muted)).child(t(label)))
                        .child(value.clone())
                }))
        })
}

/// Counts from the last reading to the new one; `id` changes with each sample.
pub(super) fn tween(
    id: (&'static str, usize),
    from: f64,
    to: f64,
    draw: impl Fn(f64) -> Div + 'static,
) -> AnyElement {
    div()
        .with_animation(id, timing(SETTLE), move |slot, delta| {
            slot.child(draw(from + (to - from) * f64::from(delta)))
        })
        .into_any_element()
}

pub(super) fn fixed(value: f64, id: bool) -> String {
    format!("{value:.1}").replace('.', if id { "," } else { "." })
}

pub(super) fn metric_label(label: &'static str, glyph: &'static str, size: f32, color: u32) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .font_weight(FontWeight::MEDIUM)
        .child(icon(glyph, size, color))
        .child(t(label))
}

/// A heading number with its smaller unit, `gap` apart.
pub(super) fn value(
    number: String,
    unit: Option<String>,
    gap: f32,
    points: f32,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .items_baseline()
        .whitespace_nowrap()
        .overflow_hidden()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.heading))
        .text_size(ui_text(points))
        .line_height(relative(1.14))
        .child(number)
        .when_some(unit, |row, unit| {
            row.child(
                div()
                    .ml(px(gap))
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.secondary))
                    .child(unit),
            )
        })
}

pub(super) fn split_unit(text: String) -> (String, Option<String>) {
    match text.split_once('\u{2009}') {
        Some((number, unit)) => (number.to_owned(), Some(unit.to_owned())),
        None => (text, None),
    }
}

pub(super) fn uptime(seconds: u64, id: bool) -> String {
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    let unit = |value: u64, english: &str, indonesian: &str| {
        if id {
            format!("{value} {indonesian}")
        } else if english == "day" && value != 1 {
            format!("{value} days")
        } else {
            format!("{value} {english}")
        }
    };
    let join = |large: String, rest: u64, small: String| {
        if rest == 0 {
            large
        } else {
            format!("{large}, {small}")
        }
    };
    let value = if days > 0 {
        join(
            unit(days, "day", "hr"),
            hours % 24,
            unit(hours % 24, "hr", "j"),
        )
    } else if hours > 0 {
        join(
            unit(hours, "hr", "j"),
            minutes % 60,
            unit(minutes % 60, "min", "mnt"),
        )
    } else {
        unit(minutes, "min", "mnt")
    };
    tf("Up {0}", &[&value])
}
