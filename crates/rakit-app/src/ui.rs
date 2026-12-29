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

/// A keystroke as `keybindings.json` writes it.
pub fn chord_of(keystroke: &Keystroke) -> String {
    let modifiers = &keystroke.modifiers;
    let mut parts: Vec<&str> = [
        ("cmd", modifiers.platform),
        ("ctrl", modifiers.control),
        ("alt", modifiers.alt),
        ("shift", modifiers.shift),
    ]
    .into_iter()
    .filter_map(|(name, held)| held.then_some(name))
    .collect();
    parts.push(&keystroke.key);
    parts.join("+")
}

pub fn shortcut(binding: KeyBinding) -> String {
    binding
        .keystrokes()
        .iter()
        .map(|key| {
            if cfg!(target_os = "linux") {
                rakit_core::keybindings::format_chord(&chord_of(key.inner()))
            } else {
                key.display(OperatingSystem::Mac).to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// AppKit styles the destructive action and chooses the layout from the button titles.
pub fn confirm_destructive(
    window: &mut Window,
    title: &str,
    detail: &str,
    action: &str,
    cx: &mut App,
) -> Task<bool> {
    let cancel = rakit_core::i18n::t("Cancel");
    #[cfg(target_os = "macos")]
    if let Some(parent) = crate::quake::native_window(window) {
        use block2::RcBlock;
        use objc2::MainThreadOnly;
        use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertStyle};
        use objc2_foundation::NSString;

        let alert = NSAlert::new(parent.mtm());
        alert.setAlertStyle(NSAlertStyle::Warning);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(detail));
        let button = alert.addButtonWithTitle(&NSString::from_str(action));
        button.setHasDestructiveAction(true);
        button.setKeyEquivalent(&NSString::from_str(""));
        let cancel = alert.addButtonWithTitle(&NSString::from_str(cancel));
        cancel.setKeyEquivalent(&NSString::from_str("\x1b"));

        let (tx, rx) = async_channel::bounded(1);
        let reply = RcBlock::new(move |response: isize| {
            let _ = tx.try_send(response == NSAlertFirstButtonReturn);
        });
        alert.beginSheetModalForWindow_completionHandler(&parent, Some(&reply));
        return cx.spawn(async move |_| rx.recv().await.unwrap_or(false));
    }
    let answer = window.prompt(
        PromptLevel::Warning,
        title,
        Some(detail),
        &[cancel, action],
        cx,
    );
    cx.spawn(async move |_| answer.await == Ok(1))
}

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

pub fn icon_button(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    let label = label.into();
    icon_button_base(id, name, theme)
        .role(Role::Button)
        .aria_label(label.clone())
        .tooltip(move |window, cx| crate::ui::tooltip(label.clone()).build(window, cx))
}

/// A named action floating over content, such as a jump in the terminal. The
/// caller places it and attaches the click.
pub fn floating_pill(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .occlude()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(5.))
        .h(px(COMPACT_HEIGHT))
        .pl(px(8.))
        .pr(px(10.))
        .rounded_full()
        .border_1()
        .border_color(rgba((theme.heading << 8) | 0x18))
        .bg(rgb(theme.surface))
        .shadow_md()
        .cursor_pointer()
        .font_family(".SystemUIFont")
        .text_size(ui_text(11.))
        .line_height(ui_text(16.))
        .text_color(rgb(theme.secondary))
        .hover(move |pill| pill.bg(rgb(theme.raised)).text_color(rgb(theme.text)))
        .child(crate::icons::icon(name, 12., theme.secondary))
        .child(label)
}

/// An [`icon_button`] that stays highlighted while its mode is on.
pub fn icon_toggle(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    on: bool,
    theme: Theme,
) -> Stateful<Div> {
    icon_button(id, name, label, theme)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .when(on, |button| button.bg(rgb(theme.accent_soft)))
}

/// A row action with a visible edge, for tables whose actions must stand out.
pub fn outlined(button: Stateful<Div>, theme: Theme) -> Stateful<Div> {
    button
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.surface))
}

pub fn icon_button_base(
    id: impl Into<ElementId>,
    name: &'static str,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(CONTROL_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CONTROL_RADIUS))
        .cursor_pointer()
        .hover(move |item| item.bg(rgb(theme.raised)))
        .child(crate::icons::icon(name, 16., theme.secondary))
}

/// A toolbar action with an icon and a name. The caller attaches the click.
pub fn action_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    label: impl Into<SharedString>,
    color: u32,
    theme: Theme,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .flex_none()
        .h(px(COMPACT_HEIGHT + 2.))
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(transparent_black())
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label.clone())
        .tab_index(0)
        .text_size(ui_text(11.))
        .text_color(rgb(color))
        .hover(move |button| button.bg(rgb(theme.raised)))
        .focus_visible(move |button| button.border_color(rgb(theme.heading)))
        .child(crate::icons::icon(glyph, 14., color))
        .child(label)
}

#[derive(Clone, Copy)]
enum ToastKind {
    Success,
    Info,
    Warn,
    Error,
}

impl ToastKind {
    /// How long it stays by default. Failures wait to be closed.
    fn stays(self) -> Option<Duration> {
        match self {
            Self::Success | Self::Info => Some(Duration::from_secs(3)),
            Self::Warn => Some(Duration::from_secs(6)),
            Self::Error => None,
        }
    }
}

/// Tells toasts apart, so a page can take back the one it raised.
struct ToastId;

/// How often each toast was raised, so that the timer of an earlier one does
/// not close the one that replaced it.
#[derive(Default)]
struct ToastTurns(std::collections::HashMap<SharedString, u64>);

impl Global for ToastTurns {}

/// The one floating message of the app, stacked in the top right corner, under the title bar, with
/// a close button: `Toast::success("Copied").show(window, cx)`.
pub struct Toast {
    kind: ToastKind,
    title: Option<SharedString>,
    message: SharedString,
    stays: Option<Duration>,
}

impl Toast {
    fn new(kind: ToastKind, message: impl Into<SharedString>) -> Self {
        Self {
            kind,
            title: None,
            message: message.into(),
            stays: kind.stays(),
        }
    }

    pub fn success(message: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Success, message)
    }

    pub fn info(message: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Info, message)
    }

    // Only the Linux hotkey warnings raise one so far.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn warn(message: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Warn, message)
    }

    pub fn error(message: impl Into<SharedString>) -> Self {
        Self::new(ToastKind::Error, message)
    }

    #[allow(dead_code)]
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Leaves on its own after `time`, whatever its type.
    #[allow(dead_code)]
    pub fn dismiss_after(mut self, time: Duration) -> Self {
        self.stays = Some(time);
        self
    }

    /// Stays until it is closed.
    #[allow(dead_code)]
    pub fn sticky(mut self) -> Self {
        self.stays = None;
        self
    }

    /// The content of the toast. Its text can be selected to be copied, so only
    /// a press that stays in place counts as the click that closes it.
    fn card(
        &self,
        key: SharedString,
    ) -> impl Fn(&mut Notification, &mut Window, &mut Context<Notification>) -> AnyElement + 'static
    {
        let (kind, title, message) = (self.kind, self.title.clone(), self.message.clone());
        let pressed = std::rc::Rc::new(std::cell::Cell::new(None::<Point<Pixels>>));
        move |_, _, cx| {
            let theme = crate::prefs::Prefs::get(cx).theme;
            let (glyph, color) = match kind {
                ToastKind::Success => ("check", theme.success),
                ToastKind::Info => ("info", theme.accent),
                ToastKind::Warn => ("warning", theme.warning),
                ToastKind::Error => ("error", theme.error),
            };
            let (down, up, key) = (pressed.clone(), pressed.clone(), key.clone());
            div()
                .id("toast")
                .debug_selector(|| "toast".into())
                .flex()
                .items_start()
                .gap(px(12.))
                // Room on the right for the close button.
                .py(px(14.))
                .pl(px(16.))
                .pr(px(32.))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |event, _, _| {
                    down.set(Some(event.position));
                })
                .on_mouse_up(MouseButton::Left, move |event, window, cx| {
                    let still = up.take().is_some_and(|from| {
                        (event.position.x - from.x).abs() < px(3.)
                            && (event.position.y - from.y).abs() < px(3.)
                    });
                    if still {
                        let key = key.clone();
                        window.defer(cx, move |window, cx| {
                            window.remove_notification1::<ToastId>(ElementId::Name(key), cx);
                        });
                    }
                })
                .child(crate::icons::icon(glyph, 16., color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .text_sm()
                        .children(title.clone().map(|title| {
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(Label::new(title).selectable(true))
                        }))
                        .child(Label::new(message.clone()).selectable(true)),
                )
                .into_any_element()
        }
    }

    pub fn show(self, window: &mut Window, cx: &mut App) {
        // Only a window with a root has somewhere to draw it.
        if window.root::<gpui_kit::base::Root>().flatten().is_none() {
            return;
        }
        let key: SharedString = match &self.title {
            Some(title) => format!("{title}\n{}", self.message).into(),
            None => self.message.clone(),
        };
        let turns = &mut cx.default_global::<ToastTurns>().0;
        let turn = turns.entry(key.clone()).or_default();
        *turn += 1;
        let turn = *turn;
        // The kit can only leave after five seconds, so the time is kept here.
        // Its own parts are left out: the whole card is drawn below, so that a
        // click anywhere on it closes it.
        let note = Notification::new()
            .autohide(false)
            .p_0()
            .id1::<ToastId>(ElementId::Name(key.clone()))
            .content(self.card(key.clone()));
        window.push_notification(note, cx);
        if let Some(time) = self.stays {
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor().timer(time).await;
                    let _ = cx.update(|window, cx| {
                        if cx.default_global::<ToastTurns>().0.get(&key) == Some(&turn) {
                            window.remove_notification1::<ToastId>(ElementId::Name(key), cx);
                        }
                    });
                })
                .detach();
        }
    }
}

/// The failures a page currently reports. Each raises one toast when it appears
/// and takes it back when it is over.
#[derive(Default)]
pub struct Toasts(Vec<String>);

impl Toasts {
    /// Call while rendering with every failure that holds now, in English keys.
    pub fn show(&mut self, messages: Vec<String>, window: &mut Window, cx: &mut App) {
        if messages == self.0 {
            return;
        }
        let old = std::mem::replace(&mut self.0, messages);
        let new = self.0.clone();
        // The toast list is not to be changed in the middle of a frame.
        window.defer(cx, move |window, cx| {
            for gone in old.iter().filter(|message| !new.contains(message)) {
                if window.root::<gpui_kit::base::Root>().flatten().is_some() {
                    let key = ElementId::Name(rakit_core::i18n::translate(gone).into());
                    window.remove_notification1::<ToastId>(key, cx);
                }
            }
            for message in new.iter().filter(|message| !old.contains(message)) {
                Toast::error(rakit_core::i18n::translate(message)).show(window, cx);
            }
        });
    }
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

/// The default button: a soft fill without a border.
pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    base(id, label.into())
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

/// An on/off switch. The caller attaches the click handler.
pub fn toggle(id: impl Into<ElementId>, on: bool, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(32.))
        .h(px(18.))
        .flex()
        .items_center()
        .px(px(1.))
        .border_1()
        .border_color(transparent_black())
        .focus_visible(move |track| track.border_color(rgb(theme.heading)))
        .rounded_full()
        .bg(rgb(if on {
            theme.accent
        } else {
            theme.control_border
        }))
        .when(on, |track| track.justify_end())
        .cursor_pointer()
        .role(Role::Switch)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .child(
            div()
                .relative()
                .size(px(14.))
                .rounded_full()
                .bg(rgb(theme.accent_contrast))
                // A new id on each change replays the slide from the other side.
                .with_animation(
                    ("knob", usize::from(on)),
                    crate::motion::timing(160),
                    move |knob, delta| {
                        let from = if on { -14. } else { 14. };
                        knob.left(px(from * (1. - delta)))
                    },
                ),
        )
}

/// A labeled switch for forms. Attach the action to the switch before rendering.
pub fn toggle_row(label: &'static str, switch: Stateful<Div>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(div().flex_1().child(label))
        .child(switch.aria_label(label))
}

pub fn checkbox(id: impl Into<ElementId>, label: &'static str, on: bool, theme: Theme) -> Checkbox {
    Checkbox::new(id)
        .accessibility_label(label)
        .checked(on)
        .small()
        .text_size(ui_text(12.))
        .child(
            div()
                // The component's own label is larger than the app's text.
                .text_size(ui_text(12.))
                .text_color(rgb(theme.muted))
                .child(label),
        )
}

/// A checkbox that selects a table row; `label` is read out, not drawn.
pub fn select_box(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    theme: Theme,
) -> Checkbox {
    Checkbox::new(id)
        .accessibility_label(label.into())
        .checked(on)
        .small()
        .text_color(rgb(theme.muted))
}

/// A small on/off choice beside a form field, such as NULL or a column flag.
/// Attach the click handler only when `enabled`.
pub fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    enabled: bool,
    theme: Theme,
) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .flex_none()
        .h(px(COMPACT_HEIGHT))
        .flex()
        .items_center()
        .px(px(8.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(rgb(if on {
            theme.accent
        } else {
            theme.control_border
        }))
        .when(on, |chip| chip.bg(rgb(theme.accent_soft)))
        .text_size(ui_text(11.))
        .text_color(rgb(if on { theme.accent } else { theme.secondary }))
        .when(enabled, |chip| {
            chip.cursor_pointer()
                .tab_index(0)
                .focus_visible(move |chip| chip.border_color(rgb(theme.heading)))
        })
        .when(!enabled, |chip| chip.opacity(0.6))
        .child(label)
}

/// Room around the [`composer_card`], at least as wide as its glow.
pub const COMPOSER_MARGIN: f32 = 10.;

/// The command composer: a card floating over the terminal that glows in the
/// accent color while it has the keyboard.
pub fn composer_card(focused: bool, theme: Theme) -> Div {
    let (border, shadow, blur) = if focused {
        (
            rgba((theme.accent << 8) | 0x90),
            rgba((theme.accent << 8) | 0x24),
            8.,
        )
    } else {
        (rgb(theme.line), rgba(0x0000_0014), 6.)
    };
    div()
        .relative()
        // Inserted with the focus, so it runs once each time the focus arrives.
        .when(focused, |card| card.child(composer_sweep(theme)))
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(10.))
        .px(px(12.))
        .pt(px(10.))
        .pb(px(8.))
        .rounded(px(CARD_RADIUS + 2.))
        // A hairline: one device pixel on a Retina screen.
        .border(px(0.5))
        .border_color(border)
        // Opaque, so the shadow does not show through the card.
        .bg(rgb(theme.terminal.background))
        .shadow(vec![BoxShadow {
            color: shadow.into(),
            offset: point(px(0.), px(1.)),
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        }])
}

/// A light that runs once around the [`composer_card`]. Reduce Motion jumps to
/// its end, where nothing is drawn.
fn composer_sweep(theme: Theme) -> impl IntoElement {
    /// Length of the tail, and the pieces it fades over.
    const TAIL: f32 = 140.;
    const STEPS: u32 = 20;
    let color = theme.accent;
    div().absolute().inset_0().with_animation(
        "composer-sweep",
        Animation::new(std::time::Duration::from_millis(700)).with_easing(ease_in_out),
        move |layer, delta| {
            layer.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        if delta >= 1. {
                            return;
                        }
                        let radius = CARD_RADIUS + 2.;
                        let width = f32::from(bounds.size.width);
                        let height = f32::from(bounds.size.height);
                        let length =
                            2. * (width + height - 4. * radius) + std::f32::consts::TAU * radius;
                        // The head leaves the end of the loop until the tail is in.
                        let head = delta * (length + TAIL);
                        for step in 0..STEPS {
                            let from = head - TAIL * (step + 1) as f32 / STEPS as f32;
                            let to = head - TAIL * step as f32 / STEPS as f32;
                            let (from, to) = (from.max(0.), to.min(length));
                            if to <= from {
                                continue;
                            }
                            let at = |along| {
                                let (x, y) = on_rounded_rect(width, height, radius, along);
                                bounds.origin + point(px(x), px(y))
                            };
                            let mut line = PathBuilder::stroke(px(1.5));
                            line.move_to(at(from));
                            // Short chords keep the corners round.
                            let chords = ((to - from) / 3.).ceil() as u32;
                            for chord in 1..=chords {
                                line.line_to(at(from + (to - from) * chord as f32 / chords as f32));
                            }
                            let fade = 1. - step as f32 / STEPS as f32;
                            if let Ok(line) = line.build() {
                                window.paint_path(line, rgba((color << 8) | (fade * 255.) as u32));
                            }
                        }
                    },
                )
                .size_full(),
            )
        },
    )
}

/// The point `along` a rounded rectangle's edge, clockwise from the end of its
/// top left corner.
fn on_rounded_rect(width: f32, height: f32, radius: f32, along: f32) -> (f32, f32) {
    use std::f32::consts::{FRAC_PI_2, PI};
    let (across, down) = (width - 2. * radius, height - 2. * radius);
    let arc = FRAC_PI_2 * radius;
    let corner = |x: f32, y: f32, start: f32, along: f32| {
        let angle = start + along / radius;
        (x + radius * angle.cos(), y + radius * angle.sin())
    };
    let mut left = along;
    for side in 0..4 {
        let straight = if side % 2 == 0 { across } else { down };
        if left <= straight {
            return match side {
                0 => (radius + left, 0.),
                1 => (width, radius + left),
                2 => (width - radius - left, height),
                _ => (0., height - radius - left),
            };
        }
        left -= straight;
        if left <= arc {
            return match side {
                0 => corner(width - radius, radius, -FRAC_PI_2, left),
                1 => corner(width - radius, height - radius, 0., left),
                2 => corner(radius, height - radius, FRAC_PI_2, left),
                _ => corner(radius, radius, PI, left),
            };
        }
        left -= arc;
    }
    (radius, 0.)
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

/// The single-line text field: a soft fill that becomes one accent border when
/// focused. Option buttons sit inside it, after the text.
pub fn text_field(
    input: &Entity<InputState>,
    label: impl Into<SharedString>,
    icon: Option<&'static str>,
    trailing: Vec<AnyElement>,
    window: &Window,
    cx: &App,
    theme: Theme,
) -> Div {
    let focused = input.focus_handle(cx).is_focused(window);
    text_field_control(
        Input::new(input).aria_label(label),
        focused,
        icon,
        trailing,
        theme,
    )
}

pub fn text_field_control(
    input: Input,
    focused: bool,
    icon: Option<&'static str>,
    trailing: Vec<AnyElement>,
    theme: Theme,
) -> Div {
    div()
        .h(px(CONTROL_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .gap(px(2.))
        .pl(px(8.))
        .pr(px(3.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(rgb(if focused { theme.accent } else { theme.control }))
        .bg(rgb(if focused {
            theme.terminal.background
        } else {
            theme.control
        }))
        .text_size(ui_text(12.))
        .children(icon.map(|name| crate::icons::icon(name, 14., theme.muted)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                // The component's own text is larger than the app's.
                .child(input.small().appearance(false).text_size(ui_text(12.))),
        )
        .children(trailing)
}

/// A [`text_field`] under its label, for forms.
pub fn form_field(
    label: &'static str,
    state: &Entity<InputState>,
    disabled: bool,
    window: &Window,
    cx: &App,
    theme: Theme,
) -> Div {
    let label = rakit_core::i18n::t(label);
    let focused = state.focus_handle(cx).is_focused(window);
    let input = Input::new(state).aria_label(label).disabled(disabled);
    let field = text_field_control(input, focused, None, Vec::new(), theme);
    dialog_field(label, field, theme)
}

/// A multi-line form input without a label.
pub fn form_area(
    state: &Entity<TextareaState>,
    disabled: bool,
    window: &Window,
    cx: &App,
    theme: Theme,
) -> Div {
    let focused = state.focus_handle(cx).is_focused(window);
    text_area_control(Textarea::new(state).disabled(disabled), focused, theme)
        .text_size(ui_text(12.))
}

/// Multi-line input with the same focus border and fill as the text field.
pub fn text_area_control(input: Textarea, focused: bool, theme: Theme) -> Div {
    div()
        .py(px(2.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(rgb(if focused { theme.accent } else { theme.control }))
        .bg(rgb(if focused {
            theme.terminal.background
        } else {
            theme.control
        }))
        .child(input.appearance(false))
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

pub fn keycap(label: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .flex_none()
        .rounded(px(CONTROL_RADIUS))
        .bg(rgb(theme.control))
        .px(px(8.))
        .py(px(2.))
        .text_size(ui_text(12.))
        .text_color(rgb(theme.secondary))
        .child(label.into())
}

/// The current value of a setting that opens a list of choices: a soft fill with
/// the value and a chevron.
pub fn value_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    open: bool,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex_none()
        .h(px(CONTROL_HEIGHT))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.))
        .px(px(10.))
        .rounded(px(CONTROL_RADIUS))
        .cursor_pointer()
        .role(Role::Button)
        .bg(rgb(if open { theme.raised } else { theme.control }))
        .hover(move |button| button.bg(rgb(theme.raised)))
        .child(div().min_w_0().truncate().child(label.into()))
        .child(crate::icons::icon("chevron-down", 12., theme.muted))
}

/// A floating panel over the content, such as a picker or the command history.
pub fn popup(theme: Theme) -> Div {
    div()
        .occlude()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(CARD_RADIUS + 2.))
        .border_1()
        .border_color(rgba((theme.heading << 8) | 0x18))
        .bg(rgb(theme.surface))
        .shadow_lg()
        .font_family(".SystemUIFont")
        .text_size(ui_text(12.))
        .line_height(ui_text(17.))
        .text_color(rgb(theme.text))
}

/// The panel of every dropdown list.
pub fn menu(theme: Theme) -> Stateful<Div> {
    div()
        .id("menu")
        .occlude()
        .flex()
        .flex_col()
        .gap(px(1.))
        .min_w(px(160.))
        .max_h(px(280.))
        .overflow_y_scroll()
        .p(px(4.))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(rgba((theme.heading << 8) | 0x18))
        .bg(rgb(theme.surface))
        .shadow_lg()
        .font_family(".SystemUIFont")
        .text_size(ui_text(12.))
        .line_height(ui_text(17.))
        .text_color(rgb(theme.text))
}

/// A row of a [`menu`]. `highlighted` follows the mouse and the arrow keys;
/// `chosen` is the current value.
pub fn menu_item(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    chosen: bool,
    highlighted: bool,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(COMPACT_HEIGHT + 4.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .px(px(8.))
        .rounded(px(CONTROL_RADIUS))
        .cursor_pointer()
        .when(highlighted, |row| {
            row.bg(rgba((theme.heading << 8) | 0x18))
                .text_color(rgb(theme.heading))
        })
        .child(div().whitespace_nowrap().child(label.into()))
        .child(
            div()
                .flex_none()
                .size(px(14.))
                .children(chosen.then(|| crate::icons::icon("check", 14., theme.accent))),
        )
}

/// Show the current shortcut for a control in its page context.
pub fn shortcut_hint(
    label: &str,
    action: &dyn Action,
    context: &str,
    window: &Window,
    _cx: &App,
) -> String {
    KeyContext::parse(context)
        .ok()
        .and_then(|context| {
            window.highest_precedence_binding_for_action_in_context(action, context)
        })
        .map_or_else(
            || label.to_owned(),
            |binding| format!("{label} ({})", shortcut(binding)),
        )
}

/// Every hover hint. The component's default text is larger than the app's.
pub fn tooltip(label: impl Into<SharedString>) -> Tooltip {
    Tooltip::new(label.into()).text_size(ui_text(11.))
}

/// The panel of a hover card: richer than a `tooltip`, shown without a delay.
pub fn hover_card(theme: Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .w(px(260.))
        .m(px(8.))
        .p(px(10.))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .border_color(rgba((theme.heading << 8) | 0x18))
        .bg(rgb(theme.surface))
        .shadow_lg()
        .font_family(".SystemUIFont")
        .text_size(ui_text(11.))
        .line_height(ui_text(16.))
        .text_color(rgb(theme.text))
}

/// The dimmed layer behind a dialog, centering it. It blocks what is below.
pub fn scrim() -> Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .p(px(16.))
        .bg(rgba(0x0000_0080))
}

/// Every dialog's panel. The caller sets the width.
pub fn dialog(theme: Theme) -> Div {
    div()
        .relative()
        .occlude()
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(12.))
        .p(px(20.))
        .rounded(px(14.))
        .border_1()
        .border_color(rgba((theme.heading << 8) | 0x18))
        .bg(rgb(theme.surface))
        .shadow_xl()
        .text_size(ui_text(12.))
        .line_height(ui_text(17.))
        .text_color(rgb(theme.text))
}

pub fn dialog_title(glyph: &'static str, title: impl Into<SharedString>, theme: Theme) -> Div {
    // What destroys or interrupts something is marked in red.
    let tone = match glyph {
        "trash" | "discard" | "debug-stop" => theme.error,
        _ => theme.accent,
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .flex_none()
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(CARD_RADIUS))
                .bg(rgba((tone << 8) | 0x1f))
                .child(crate::icons::icon(glyph, 16., tone)),
        )
        .child(
            div()
                .min_w_0()
                .text_size(ui_text(14.))
                .line_height(ui_text(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.heading))
                .child(title.into()),
        )
}

/// The title row; add the close button as a child.
pub fn dialog_header(glyph: &'static str, title: impl Into<SharedString>, theme: Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(32.))
        .child(dialog_title(glyph, title, theme))
}

/// The close button of a dialog header.
pub fn dialog_close(id: impl Into<ElementId>, theme: Theme) -> Stateful<Div> {
    icon_button(id, "x", rakit_core::i18n::t("Close"), theme)
        .size(px(COMPACT_HEIGHT))
        .mr(px(-4.))
        .tab_index(0)
}

/// The buttons at the bottom of a dialog: a bar across the panel's lower edge.
/// It takes back the panel's padding, so it has to be the last thing in it.
pub fn dialog_footer(theme: Theme) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(8.))
        .mt(px(6.))
        .mx(px(-20.))
        .mb(px(-20.))
        .px(px(20.))
        .py(px(12.))
        .border_t_1()
        .border_color(rgb(theme.line))
        .rounded_b(px(13.))
        .bg(rgb(theme.panel))
}

/// A labelled control inside a dialog.
pub fn dialog_field(
    label: impl Into<SharedString>,
    control: impl IntoElement,
    theme: Theme,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(ui_text(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.secondary))
                .child(label.into()),
        )
        .child(control)
}

/// One of a few actions to pick from: an icon, its name, and what it does.
/// Lay them out in a wrapping row. Attach the click handler only when usable.
pub fn choice_card(
    id: impl Into<ElementId>,
    glyph: &'static str,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    selected: bool,
    theme: Theme,
) -> Stateful<Div> {
    let color = if selected {
        theme.accent
    } else {
        theme.secondary
    };
    let mark = crate::icons::icon(glyph, 16., color);
    choice_card_with(id, mark, title, detail, selected, theme)
}

/// A [`choice_card`] with its own mark, such as a logo, in place of the icon.
pub fn choice_card_with(
    id: impl Into<ElementId>,
    mark: impl IntoElement,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    selected: bool,
    theme: Theme,
) -> Stateful<Div> {
    let tint = |color: u32, alpha: u32| rgba((color << 8) | alpha);
    div()
        .id(id)
        .role(Role::Button)
        .aria_selected(selected)
        .flex()
        .gap(px(10.))
        .p(px(10.))
        .rounded(px(CARD_RADIUS))
        .border_1()
        .cursor_pointer()
        .tab_index(0)
        .map(|card| {
            if selected {
                card.border_color(rgb(theme.accent))
                    .bg(tint(theme.accent, 0x14))
            } else {
                card.border_color(rgb(theme.line))
                    .hover(move |card| card.bg(tint(theme.heading, 0x0c)))
            }
        })
        .focus_visible(move |card| card.border_color(rgb(theme.heading)))
        .child(mark)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.heading))
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(ui_text(11.))
                        .line_height(ui_text(15.))
                        .text_color(rgb(theme.muted))
                        .child(detail.into()),
                ),
        )
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Plain,
    Primary,
    Danger,
}

/// A dialog action. Attach the click handler only when `enabled`.
pub fn dialog_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: Kind,
    enabled: bool,
    theme: Theme,
) -> Stateful<Div> {
    match kind {
        Kind::Plain => button(id, label, theme),
        Kind::Primary => primary_button(id, label, theme),
        Kind::Danger => {
            let tint = |alpha: u32| rgba((theme.error << 8) | alpha);
            base(id, label.into())
                .bg(tint(0x24))
                .text_color(rgb(theme.error))
                .font_weight(FontWeight::MEDIUM)
                .hover(move |button| button.bg(tint(0x3a)))
        }
    }
    .min_w(px(76.))
    .h(px(30.))
    .border_1()
    .border_color(transparent_black())
    .text_size(ui_text(12.))
    .tab_index(0)
    .focus_visible(move |button| button.border_color(rgb(theme.heading)))
    .enabled(enabled)
}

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

#[cfg(test)]
mod sweep_tests {
    use super::on_rounded_rect;

    #[test]
    fn the_sweep_path_is_continuous_and_closed() {
        let (width, height, radius) = (400., 80., 12.);
        let length = 2. * (width + height - 4. * radius) + std::f32::consts::TAU * radius;
        let at = |along| on_rounded_rect(width, height, radius, along);
        let mut last = at(0.);
        for step in 1..=length as u32 {
            let next = at(step as f32);
            assert!((next.0 - last.0).hypot(next.1 - last.1) < 1.01);
            last = next;
        }
        let end = at(length);
        assert!((end.0 - radius).abs() < 0.01 && end.1.abs() < 0.01);
    }
}
