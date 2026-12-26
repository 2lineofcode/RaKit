//! Controls measured from RaKit's network tool stylesheets, shared by all five tools.

use super::{HostTool, OpenHost};
use crate::{icons::icon, prefs::ui_text};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Icon, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    tooltip::Tooltip,
};
use rakit_core::{
    i18n::{Language, language, t, tf, translate},
    theme::Theme,
};
use std::{rc::Rc, time::Duration};

/// Clears a result list.
pub(super) type Clear = Rc<dyn Fn(&mut Window, &mut App)>;

pub(super) fn alpha(color: u32, value: u32) -> Rgba {
    rgba(color << 8 | value)
}

fn mix(a: u32, b: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let (a, b) = (((a >> shift) & 255) as f32, ((b >> shift) & 255) as f32);
        ((a + (b - a) * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

pub(super) fn page(theme: Theme) -> Div {
    div()
        .relative()
        .size_full()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .bg(rgb(theme.surface))
        .font_family(".SystemUIFont")
        .text_size(ui_text(12.))
        .line_height(ui_text(16.))
        .text_color(rgb(theme.text))
}

pub(super) fn toolbar() -> Div {
    div()
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .min_h(px(54.))
        .gap_x(px(16.))
        .gap_y(px(8.))
        .p(px(12.))
}

/// The input and its primary button, which take the toolbar's free width.
pub(super) fn form() -> Div {
    div()
        .flex()
        .items_center()
        .flex_1()
        .min_w(px(250.))
        .gap(px(6.))
}

pub(super) fn actions() -> Div {
    div().flex().items_center().gap(px(6.)).ml_auto()
}

pub(super) fn results_toolbar() -> Div {
    div()
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .min_h(px(42.))
        .gap_x(px(12.))
        .gap_y(px(6.))
        .px(px(12.))
        .py(px(7.))
}

pub(super) fn summary() -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(10.))
        .gap_y(px(6.))
}

pub(super) fn title(text: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::MEDIUM).child(text.into())
}

fn control(
    id: impl Into<ElementId>,
    enabled: bool,
    theme: Theme,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(transparent_black())
        .text_color(rgb(theme.secondary))
        .map(|button| {
            if !enabled {
                return button.opacity(0.35);
            }
            button
                .cursor_pointer()
                .tab_index(0)
                .focus_visible(move |button| button.border_color(rgb(theme.secondary)))
                .hover(move |button| button.bg(rgb(theme.raised)).text_color(rgb(theme.heading)))
                .on_click(handler)
        })
}

/// A 28px ghost button showing one icon.
pub(super) fn icon_button(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    enabled: bool,
    theme: Theme,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    control(id, enabled, theme, handler)
        .size(px(28.))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        .child(icon(name, 17., theme.secondary))
}

/// The bordered 30px variant used beside inputs.
pub(super) fn boxed_button(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    enabled: bool,
    theme: Theme,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    icon_button(id, name, label, enabled, theme, handler)
        .size(px(30.))
        .border_color(rgb(theme.control_border))
        .bg(rgb(theme.control))
}

pub(super) fn text_button(
    id: impl Into<ElementId>,
    glyph: Option<&'static str>,
    label: impl Into<SharedString>,
    enabled: bool,
    theme: Theme,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    control(id, enabled, theme, handler)
        .h(px(30.))
        .px(px(11.))
        .gap(px(7.))
        .border_color(rgb(theme.control_border))
        .bg(rgb(theme.control))
        .when_some(glyph, |button, name| {
            button.child(icon(name, 15., theme.secondary))
        })
        .child(label.into())
}

/// The bordered field around a GPUI Kit input.
pub(super) fn input_box(
    input: &Entity<InputState>,
    label: &'static str,
    disabled: bool,
    theme: Theme,
    window: &Window,
    cx: &App,
) -> Div {
    let focused = input.focus_handle(cx).is_focused(window);
    div()
        .flex()
        .items_center()
        .h(px(30.))
        .min_w_0()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(if focused {
            theme.accent
        } else {
            theme.control_border
        }))
        .bg(rgb(theme.panel))
        .when(disabled, |field| field.opacity(0.6))
        .child(
            Input::new(input)
                .disabled(disabled)
                .appearance(false)
                .small()
                .aria_label(t(label)),
        )
}

pub(crate) fn search_box(
    input: &Entity<InputState>,
    label: &'static str,
    theme: Theme,
    window: &Window,
    cx: &App,
) -> Div {
    input_box(input, label, false, theme, window, cx)
        .h(px(28.))
        .w(px(190.))
        .pl(px(8.))
        .gap(px(2.))
        .flex_row_reverse()
        .child(icon("search", 13., theme.secondary))
}

#[derive(Clone, Copy)]
pub(super) enum Tone {
    Accent,
    Neutral,
    Success,
    Warning,
    Error,
}

impl Tone {
    pub(super) fn color(self, theme: Theme) -> u32 {
        match self {
            Self::Accent => theme.accent,
            Self::Neutral => theme.secondary,
            Self::Success => theme.success,
            Self::Warning => theme.warning,
            Self::Error => theme.error,
        }
    }
}

pub(super) fn badge(text: impl Into<SharedString>, tone: Tone, theme: Theme) -> Div {
    let color = tone.color(theme);
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(20.))
        .px(px(7.))
        .rounded_full()
        .border_1()
        .border_color(rgb(mix(theme.line, color, 0.35)))
        .bg(rgb(mix(theme.control, color, 0.12)))
        .text_color(rgb(color))
        .text_size(ui_text(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(text.into())
}

#[derive(Clone, Copy)]
pub(super) enum Col {
    Fixed(f32),
    /// A share of the space left after fixed columns.
    Flex(f32),
}

pub(super) fn cell(col: Col) -> Div {
    let cell = div().min_w_0().pr(px(12.)).overflow_hidden();
    match col {
        Col::Fixed(width) => cell.flex_none().w(px(width)),
        Col::Flex(share) => {
            let mut cell = cell;
            cell.style().flex_grow = Some(share);
            cell.style().flex_shrink = Some(1.);
            cell.flex_basis(px(0.))
        }
    }
}

/// The column titles; `right` aligns numeric columns.
pub(super) fn table_head(columns: &[(&'static str, Col, bool)], theme: Theme) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(30.))
        .pl(px(12.))
        .bg(rgb(theme.frame))
        .border_y_1()
        .border_color(rgb(theme.raised))
        .text_size(ui_text(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme.secondary))
        .whitespace_nowrap()
        .children(columns.iter().map(|&(label, col, right)| {
            cell(col)
                .when(right, |cell| cell.flex().justify_end())
                .when(!label.is_empty(), |cell| cell.child(t(label)))
        }))
}

pub(super) fn table_row(id: impl Into<ElementId>, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .group("row")
        .flex_none()
        .flex()
        .items_center()
        .w_full()
        .h(px(44.))
        .pl(px(12.))
        .border_b_1()
        .border_color(rgb(theme.frame))
        .whitespace_nowrap()
        .hover(move |row| row.bg(rgb(theme.control)))
}

/// Row actions that appear on hover, as in RaKit's tables.
pub(super) fn row_actions() -> Div {
    div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(2.))
        .opacity(0.)
        .group_hover("row", |actions| actions.opacity(1.))
}

pub(super) fn empty(
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.))
        .px(px(20.))
        .py(px(30.))
        .text_center()
        .child(div().font_weight(FontWeight::MEDIUM).child(title.into()))
        .when_some(detail, |empty, detail| {
            empty.child(
                div()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.secondary))
                    .child(detail),
            )
        })
}

pub(crate) fn loading(label: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .py(px(30.))
        .text_size(ui_text(11.))
        .text_color(rgb(theme.secondary))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .children((0..6u8).map(|index| {
                    div()
                        .w(px(2.))
                        .h(px(8.))
                        .bg(rgb(theme.accent))
                        .with_animation(
                            ("loading-bar", index as usize),
                            Animation::new(Duration::from_millis(1200)).repeat(),
                            move |bar, delta| {
                                let phase = (delta + index as f32 / 6.) % 1.;
                                bar.opacity(if phase < 0.3 { 1. } else { 0.2 })
                            },
                        )
                })),
        )
        .child(label.into())
}

/// The floating message RaKit shows for failures and warnings.
pub(super) fn notice(messages: Vec<String>, theme: Theme) -> Option<Div> {
    (!messages.is_empty()).then(|| {
        div()
            .absolute()
            .right(px(12.))
            .bottom(px(12.))
            .max_w(px(360.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(messages.into_iter().map(|message| {
                div()
                    .flex()
                    .gap(px(8.))
                    .p(px(10.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.frame))
                    .shadow_lg()
                    .child(
                        div()
                            .flex_none()
                            .mt(px(5.))
                            .size(px(6.))
                            .rounded_full()
                            .bg(rgb(theme.error)),
                    )
                    .child(div().min_w_0().child(translate(&message)))
            }))
    })
}

pub(super) fn progress(value: Option<f32>, label: String, theme: Theme) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .pb(px(16.))
        .text_size(ui_text(11.))
        .text_color(rgb(theme.secondary))
        .child(
            div()
                .flex_1()
                .h(px(5.))
                .rounded_full()
                .overflow_hidden()
                .bg(rgb(theme.control))
                .child(
                    div()
                        .h_full()
                        .w(relative(value.unwrap_or(0.15).clamp(0., 1.)))
                        .bg(rgb(theme.accent)),
                ),
        )
        .child(div().whitespace_nowrap().child(label))
}

/// Draws `layer` over the whole window, title bar included, as RaKit's modal
/// `<dialog>` does. A higher `priority` paints above a lower one.
pub(super) fn window_layer(
    layer: impl IntoElement,
    priority: usize,
    theme: Theme,
    window: &Window,
) -> impl IntoElement {
    let size = window.viewport_size();
    deferred(
        anchored().position(point(px(0.), px(0.))).child(
            page(theme)
                .w(size.width)
                .h(size.height)
                .bg(transparent_black())
                .child(layer),
        ),
    )
    .with_priority(priority)
}

/// A dimmed backdrop centering one small dialog over the tool. Add it last.
pub(super) fn modal(
    heading: impl Into<SharedString>,
    theme: Theme,
    body: Vec<AnyElement>,
    close: bool,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let dismiss = Rc::new(dismiss);
    let (backdrop, button) = (dismiss.clone(), dismiss);
    div()
        .id("modal-backdrop")
        .on_click(move |_, window, cx| backdrop(window, cx))
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x00000066))
        .occlude()
        .child(
            div()
                .relative()
                .occlude()
                .w(px(410.))
                .p(px(25.))
                .rounded(px(9.))
                .border_1()
                .border_color(rgb(theme.control_border))
                .bg(rgb(theme.frame))
                .shadow_lg()
                .child(
                    div()
                        .mb(px(14.))
                        .text_size(ui_text(18.))
                        .line_height(ui_text(24.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.heading))
                        .child(heading.into()),
                )
                .children(body)
                .when(close, |card| {
                    card.child(
                        icon_button(
                            "modal-close",
                            "x",
                            t("Close"),
                            true,
                            theme,
                            move |_, window, cx| button(window, cx),
                        )
                        .absolute()
                        .top(px(14.))
                        .right(px(14.)),
                    )
                }),
        )
}

/// Offered when another tool sends a host while a different one is typed.
pub(super) fn use_host(
    address: String,
    enabled: bool,
    theme: Theme,
    apply: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(12.))
        .pt(px(8.))
        .child(text_button(
            "use-host",
            None,
            tf("Use {0}", &[&address]),
            enabled,
            theme,
            apply,
        ))
        .child(icon_button(
            "dismiss-host",
            "x",
            t("Dismiss target"),
            true,
            theme,
            dismiss,
        ))
}

pub(super) fn dialog_actions() -> Div {
    div().flex().justify_end().gap(px(8.)).mt(px(22.))
}

/// The `…` menu: clear the current result, or open the host in another tool.
pub(super) fn host_actions(
    id: impl Into<ElementId>,
    host: String,
    current: Option<HostTool>,
    clear: Option<(bool, Clear)>,
) -> impl IntoElement {
    let destinations: Vec<(HostTool, &'static str)> =
        if rakit_network::host_history::validate_host(&host).is_ok() {
            [
                (HostTool::Ping, "Ping"),
                (HostTool::Traceroute, "Traceroute"),
                (HostTool::PortScan, "Port Scan"),
                (HostTool::Ssh, "SSH"),
            ]
            .into_iter()
            .filter(|(tool, _)| Some(*tool) != current)
            .collect()
        } else {
            Vec::new()
        };
    let visible = clear.is_some() || !destinations.is_empty();
    div().when(visible, |wrapper| {
        wrapper.child(
            Button::new(id)
                .ghost()
                .small()
                .icon(Icon::empty().path("ellipsis"))
                .tooltip(t("Open in another tool"))
                .dropdown_menu(move |mut menu, _, _| {
                    if let Some((enabled, clear)) = &clear {
                        let clear = clear.clone();
                        menu = menu.item(
                            PopupMenuItem::new(t("Clear"))
                                .disabled(!enabled)
                                .on_click(move |_, window, cx| clear(window, cx)),
                        );
                        if !destinations.is_empty() {
                            menu = menu.separator();
                        }
                    }
                    for &(tool, label) in &destinations {
                        menu = menu.menu(t(label), Box::new(OpenHost(tool, host.clone())));
                    }
                    menu
                }),
        )
    })
}

/// `1234567` with the separator of the UI language.
pub(crate) fn grouped(value: usize) -> String {
    let separator = match language() {
        Language::English => ',',
        Language::Indonesian => '.',
    };
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(digit);
    }
    out
}

/// The bordered 30px drop-down that stands in for RaKit's `<select>`.
pub(super) fn select(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Button {
    Button::new(id).outline().small().h(px(30.)).child(
        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(label.into())
            .child(icon("chevron-down", 12., theme.secondary)),
    )
}

/// The muted footnote under a results table.
pub(super) fn note(text: String, theme: Theme) -> Div {
    div()
        .flex_none()
        .px(px(12.))
        .py(px(10.))
        .text_size(ui_text(10.))
        .text_color(rgb(theme.secondary))
        .child(text)
}

/// Uses the decimal mark of the UI language.
pub(super) fn localized(number: String) -> String {
    match language() {
        Language::English => number,
        Language::Indonesian => number.replace('.', ","),
    }
}

/// At most two decimals, without trailing zeros, as RaKit formats a latency.
pub(super) fn milliseconds(value: Option<f64>) -> String {
    value.map_or_else(
        || "—".into(),
        |ms| {
            let number = format!("{ms:.2}");
            let number = number.trim_end_matches('0').trim_end_matches('.');
            format!("{} ms", localized(number.into()))
        },
    )
}
