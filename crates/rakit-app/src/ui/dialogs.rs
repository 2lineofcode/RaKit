use super::*;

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
    compact_close(id, rakit_core::i18n::t("Close"), theme)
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
            buttons::base(id, label.into())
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
