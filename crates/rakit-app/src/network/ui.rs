//! Layout and controls shared by the network tools.

use super::{HostTool, OpenHost};
use crate::{icons::icon, prefs::ui_text, ui as controls};
use controls::Enabled;
use gpui::{prelude::*, *};
use gpui_kit::component::{
    Icon, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};
use rakit_core::{
    i18n::{Language, language, t, tf, translate},
    theme::Theme,
};
use std::{rc::Rc, time::Duration};

/// Space between a tool's content and the edge of its page.
pub(crate) const PAGE: f32 = 20.;
/// Height of the main input and button of a tool.
const FIELD: f32 = 32.;

/// Clears a result list.
pub(crate) type Clear = Rc<dyn Fn(&mut Window, &mut App)>;

pub(crate) fn alpha(color: u32, value: u32) -> Rgba {
    rgba(color << 8 | value)
}

fn mix(a: u32, b: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let (a, b) = (((a >> shift) & 255) as f32, ((b >> shift) & 255) as f32);
        ((a + (b - a) * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

pub(crate) fn page(theme: Theme) -> Div {
    div()
        .relative()
        .size_full()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(12.))
        .bg(rgb(theme.surface))
        .font_family(".SystemUIFont")
        .text_size(ui_text(12.))
        .line_height(ui_text(16.))
        .text_color(rgb(theme.text))
}

/// The card holding what a tool is asked to do.
pub(crate) fn toolbar(theme: Theme) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .mx(px(PAGE))
        .p(px(10.))
        .rounded(px(controls::CARD_RADIUS))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.panel))
}

/// The input and its primary button, which take the toolbar's free width.
pub(crate) fn form() -> Div {
    div()
        .flex()
        .items_center()
        .flex_1()
        .min_w(px(250.))
        .gap(px(8.))
}

pub(crate) fn actions() -> Div {
    div().flex().items_center().gap(px(8.)).ml_auto()
}

pub(crate) fn results_toolbar() -> Div {
    div()
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .min_h(px(32.))
        .gap_x(px(12.))
        .gap_y(px(8.))
        .px(px(PAGE))
}

pub(crate) fn summary() -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(10.))
        .gap_y(px(6.))
}

pub(crate) fn title(text: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::MEDIUM).child(text.into())
}

pub(crate) fn action(
    button: Stateful<Div>,
    enabled: bool,
    theme: Theme,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    button.enabled(enabled).when(enabled, |button| {
        button
            .tab_index(0)
            .border_1()
            .border_color(transparent_black())
            .focus_visible(move |button| button.border_color(rgb(theme.accent)))
            .on_click(handler)
    })
}

pub(crate) fn icon_button(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    enabled: bool,
    theme: Theme,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    action(
        controls::icon_button(id, name, label, theme),
        enabled,
        theme,
        handler,
    )
}

pub(crate) fn filled_button(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    enabled: bool,
    theme: Theme,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    icon_button(id, name, label, enabled, theme, handler).bg(rgb(theme.control))
}

pub(crate) fn text_button(
    id: impl Into<ElementId>,
    glyph: Option<&'static str>,
    label: impl Into<SharedString>,
    enabled: bool,
    theme: Theme,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let button = controls::button(id, label, theme).when_some(glyph, |button, name| {
        button
            .flex_row_reverse()
            .gap(px(8.))
            .child(icon(name, 16., theme.secondary))
    });
    action(button, enabled, theme, handler)
}

pub(crate) fn input_box(
    input: &Entity<InputState>,
    label: &'static str,
    disabled: bool,
    theme: Theme,
    window: &Window,
    cx: &App,
) -> Div {
    controls::text_field_control(
        Input::new(input).disabled(disabled).aria_label(t(label)),
        !disabled && input.focus_handle(cx).is_focused(window),
        None,
        Vec::new(),
        theme,
    )
    .min_w_0()
    .h(px(FIELD))
    .when(disabled, |field| field.opacity(0.6))
}

pub(crate) fn search_box(
    input: &Entity<InputState>,
    label: &'static str,
    theme: Theme,
    window: &Window,
    cx: &App,
) -> Div {
    controls::text_field(
        input,
        t(label),
        Some("search"),
        Vec::new(),
        window,
        cx,
        theme,
    )
    .w(px(190.))
}

#[derive(Clone, Copy)]
pub(crate) enum Tone {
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

pub(crate) fn badge(text: impl Into<SharedString>, tone: Tone, theme: Theme) -> Div {
    let color = tone.color(theme);
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(20.))
        .px(px(7.))
        .rounded_full()
        .bg(rgb(mix(theme.control, color, 0.12)))
        .text_color(rgb(color))
        .text_size(ui_text(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .child(text.into())
}

#[derive(Clone, Copy)]
pub(crate) enum Col {
    Fixed(f32),
    /// A share of the space left after fixed columns.
    Flex(f32),
}

pub(crate) fn cell(col: Col) -> Div {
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
pub(crate) fn table_head(columns: &[(&'static str, Col, bool)], theme: Theme) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .h(px(32.))
        .pl(px(16.))
        .pr(px(4.))
        .border_b_1()
        .border_color(rgb(theme.line))
        .text_size(ui_text(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme.muted))
        .whitespace_nowrap()
        .children(columns.iter().map(|&(label, col, right)| {
            cell(col)
                .when(right, |cell| cell.flex().justify_end())
                .when(!label.is_empty(), |cell| cell.child(t(label)))
        }))
}

pub(crate) fn table_row(id: impl Into<ElementId>, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .group("row")
        .flex_none()
        .flex()
        .items_center()
        .w_full()
        .h(px(44.))
        .px(px(12.))
        .rounded(px(controls::CONTROL_RADIUS))
        .whitespace_nowrap()
        .hover(move |row| row.bg(rgb(theme.raised)))
}

/// Row actions that appear on hover or when reached by keyboard.
pub(crate) fn row_actions() -> Stateful<Div> {
    div()
        .id("row-actions")
        .focusable()
        .in_focus(|actions| actions.opacity(1.))
        .flex()
        .items_center()
        .justify_end()
        .gap(px(2.))
        .opacity(0.)
        .group_hover("row", |actions| actions.opacity(1.))
}

/// The framed results: column titles above the rows.
pub(crate) fn table(head: Div, body: impl IntoElement, theme: Theme) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .mx(px(PAGE))
        .mb(px(PAGE - 4.))
        .overflow_hidden()
        .rounded(px(controls::CARD_RADIUS))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.panel))
        .child(head)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .p(px(4.))
                .child(body),
        )
}

/// Resource tables use the surrounding page as their surface.
pub(crate) fn resource_table(
    columns: &[(&'static str, Col, bool)],
    body: impl IntoElement,
    theme: Theme,
) -> Div {
    table(table_head(columns, theme).pr(px(16.)), body, theme)
        .bg(rgb(theme.surface))
        .border_0()
        .rounded_none()
}

pub(crate) fn resource_row(id: impl Into<ElementId>, theme: Theme) -> Stateful<Div> {
    table_row(id, theme)
        .h(px(54.))
        .rounded_none()
        .border_b_1()
        .border_color(rgb(theme.line))
}

/// A row of counters.
pub(crate) fn stats(items: Vec<(&'static str, String, Tone)>, theme: Theme) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_wrap()
        .gap(px(8.))
        .px(px(PAGE))
        .children(items.into_iter().map(|(label, value, tone)| {
            div()
                .flex_1()
                .min_w(px(120.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(12.))
                .py(px(9.))
                .rounded(px(controls::CARD_RADIUS))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.panel))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(ui_text(11.))
                        .text_color(rgb(theme.muted))
                        .child(div().size(px(6.)).rounded_full().bg(rgb(tone.color(theme))))
                        .child(t(label)),
                )
                .child(
                    div()
                        .text_size(ui_text(20.))
                        .line_height(ui_text(26.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.heading))
                        .child(value),
                )
        }))
}

/// The labeled button that starts a run, or stops the one in progress.
pub(crate) fn run_button(
    id: impl Into<ElementId>,
    running: bool,
    label: impl Into<SharedString>,
    enabled: bool,
    theme: Theme,
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (kind, glyph, color) = if running {
        (controls::Kind::Danger, "debug-stop", theme.error)
    } else {
        (controls::Kind::Primary, "play", theme.accent_contrast)
    };
    let button = controls::dialog_button(id, label, kind, enabled, theme)
        .flex_row_reverse()
        .gap(px(6.))
        .h(px(FIELD))
        .child(icon(glyph, 14., color));
    action(button, enabled, theme, handler)
}

pub(crate) fn empty(
    glyph: &'static str,
    title: impl Into<SharedString>,
    detail: Option<SharedString>,
    theme: Theme,
) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .px(px(20.))
        .py(px(30.))
        .text_center()
        .child(
            div()
                .size(px(44.))
                .mb(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(alpha(theme.accent, 0x1f))
                .child(icon(glyph, 20., theme.accent)),
        )
        .child(
            div()
                .text_size(ui_text(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.heading))
                .child(title.into()),
        )
        .when_some(detail, |empty, detail| {
            empty.child(
                div()
                    .max_w(px(360.))
                    .text_color(rgb(theme.muted))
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
pub(crate) fn notice(messages: Vec<String>, theme: Theme) -> Option<Div> {
    (!messages.is_empty()).then(|| {
        div()
            .absolute()
            .right(px(12.))
            .bottom(px(12.))
            .max_w(px(360.))
            .flex()
            .flex_col()
            .gap(px(8.))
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

#[cfg(target_os = "macos")]
pub(crate) fn progress(value: Option<f32>, label: String, theme: Theme) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(PAGE))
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
pub(crate) fn window_layer(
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
pub(crate) fn modal(
    heading: impl Into<SharedString>,
    theme: Theme,
    body: Vec<AnyElement>,
    close: bool,
    dismiss: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let dismiss = Rc::new(dismiss);
    let (backdrop, button) = (dismiss.clone(), dismiss);
    controls::scrim()
        .id("modal-backdrop")
        .on_click(move |_, window, cx| backdrop(window, cx))
        .child(
            controls::dialog(theme)
                .id("modal-panel")
                .on_click(|_, _, cx| cx.stop_propagation())
                .w(px(420.))
                .child(
                    controls::dialog_header("globe", heading, theme).when(close, |header| {
                        header.child(
                            controls::dialog_close("modal-close", theme)
                                .on_click(move |_, window, cx| button(window, cx)),
                        )
                    }),
                )
                .children(body),
        )
}

/// Offered when another tool sends a host while a different one is typed.
pub(crate) fn use_host(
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
        .px(px(PAGE))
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

pub(crate) fn dialog_actions(theme: Theme) -> Div {
    controls::dialog_footer(theme)
}

/// The `…` menu: clear the current result, or open the host in another tool.
pub(crate) fn host_actions(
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
                #[cfg(target_os = "macos")]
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

/// The muted footnote under a results table.
pub(crate) fn note(text: String, theme: Theme) -> Div {
    div()
        .flex_none()
        .px(px(PAGE))
        .pb(px(10.))
        .text_size(ui_text(10.))
        .text_color(rgb(theme.secondary))
        .child(text)
}

/// Uses the decimal mark of the UI language.
pub(crate) fn localized(number: String) -> String {
    match language() {
        Language::English => number,
        Language::Indonesian => number.replace('.', ","),
    }
}

/// At most two decimals, without trailing zeros, as RaKit formats a latency.
pub(crate) fn milliseconds(value: Option<f64>) -> String {
    value.map_or_else(
        || "—".into(),
        |ms| {
            let number = format!("{ms:.2}");
            let number = number.trim_end_matches('0').trim_end_matches('.');
            format!("{} ms", localized(number.into()))
        },
    )
}
