use super::*;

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
