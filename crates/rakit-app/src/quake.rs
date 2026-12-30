//! Quake mode: a global hotkey that drops the window from the top of the screen.
//!
//! Like RaKit, Quake is a non-activating panel so it stays over other Spaces and
//! full screen apps. GPUI cannot move a workspace between windows, so the normal
//! window turns into GPUI's own panel class while presented, then turns back.

use crate::prefs::Prefs;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use gpui::{App, Global, Window};
use objc2::{
    MainThreadMarker, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, NSObjectProtocol},
    sel,
};
use objc2_app_kit::{
    NSAnimationContext, NSApplication, NSEvent, NSFloatingWindowLevel, NSNormalWindowLevel,
    NSScreen, NSStatusWindowLevel, NSView, NSWindow, NSWindowButton, NSWindowCollectionBehavior,
    NSWindowLevel, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use rakit_core::i18n::t;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::time::Duration;

const ANIMATION: Duration = Duration::from_millis(200);
const HIDE_POLL: Duration = Duration::from_millis(20);
const HIDE_SETTLE: Duration = Duration::from_millis(120);

enum Message {
    Toggle(u32),
    /// The window lost keyboard focus.
    Blur,
    /// Settings changed while the window may be presented.
    Refresh,
}

struct Quake {
    manager: GlobalHotKeyManager,
    sender: async_channel::Sender<Message>,
    registered: Option<HotKey>,
    /// RaKit's own profile enables Quake by default; isolated profiles do not,
    /// so a development build never takes the daily app's hotkey unasked.
    default_enabled: bool,
}

impl Global for Quake {}

/// What the window looked like before it was presented.
struct Saved {
    frame: NSRect,
    min_size: NSSize,
    level: NSWindowLevel,
    alpha: f64,
    behavior: NSWindowCollectionBehavior,
    class: &'static AnyClass,
    style: NSWindowStyleMask,
    hides_on_deactivate: bool,
}

pub(crate) fn native_window(window: &Window) -> Option<Retained<NSWindow>> {
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    // SAFETY: GPUI hands out its live NSView and this runs on the main thread.
    let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    view.window()
}

pub fn can_stay_on_top(window: &Window, _: &App) -> bool {
    native_window(window).is_some()
}

pub fn stay_on_top(window: &Window, on: bool, _: &mut App) {
    if let Some(native) = native_window(window) {
        native.setLevel(if on {
            NSFloatingWindowLevel
        } else {
            NSNormalWindowLevel
        });
    }
}

pub(crate) fn is_presented(window: &Window) -> bool {
    native_window(window).is_some_and(|window| window.level() == NSStatusWindowLevel)
}

/// Only Linux has windowing systems to tell apart; shared code still asks.
pub fn x11(_: &App) -> bool {
    false
}

pub fn start(default_enabled: bool, window: &Window, cx: &mut App) {
    let (Some(native), Ok(manager)) = (native_window(window), GlobalHotKeyManager::new()) else {
        eprintln!("Quake mode is unavailable.");
        return;
    };
    let (sender, receiver) = async_channel::bounded(4);
    let hotkeys = sender.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state == HotKeyState::Released {
            // A toggle already waiting is enough.
            let _ = hotkeys.try_send(Message::Toggle(event.id()));
        }
    }));
    cx.set_global(Quake {
        manager,
        sender,
        registered: None,
        default_enabled,
    });
    if let Some(error) = apply(cx) {
        eprintln!("{error}");
    }
    cx.spawn(async move |cx| {
        let mut saved: Option<Saved> = None;
        let mut presented_size = (0, 0);
        while let Ok(message) = receiver.recv().await {
            let (registered, size, animation) = cx.update(|cx| {
                let settings = &Prefs::get(cx).settings;
                (
                    cx.global::<Quake>().registered.map(|key| key.id()),
                    (settings.quake_width, settings.quake_height),
                    settings.quake_animation.clone(),
                )
            });
            match message {
                Message::Toggle(id) if registered == Some(id) => {}
                Message::Toggle(_) => continue,
                Message::Blur => {
                    // A notice can be stale, and focus moving to a dialog or popup of
                    // RaKit itself keeps Quake open.
                    let app_key = MainThreadMarker::new()
                        .and_then(|main| NSApplication::sharedApplication(main).keyWindow());
                    if saved.is_none() || !native.isVisible() || app_key.is_some() {
                        continue;
                    }
                }
                Message::Refresh => {
                    if registered.is_none() {
                        // Without a hotkey the panel could never be dismissed.
                        if let Some(previous) = saved.take() {
                            restore(&native, &previous);
                            native.setAlphaValue(previous.alpha);
                        }
                    } else if saved.is_some()
                        && size != presented_size
                        && native.isVisible()
                        && let Some(screen) = native.screen()
                    {
                        presented_size = size;
                        native.setFrame_display(
                            quake_frame(screen.visibleFrame(), native.minSize(), size),
                            true,
                        );
                    }
                    continue;
                }
            }
            // AppKit resizes call back into GPUI, so no app state is borrowed here.
            if native.attachedSheet().is_some()
                || native.styleMask().contains(NSWindowStyleMask::FullScreen)
            {
                continue;
            }
            let animation =
                if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
                    "off"
                } else {
                    animation.as_str()
                };
            if native.isVisible()
                && let Some(previous) = saved.take()
            {
                if animation != "off" {
                    let (frame, fades) = endpoint(native.frame(), animation);
                    native.setMinSize(NSSize::new(1., 1.));
                    animate(&native, frame, fades.then_some(0.));
                    cx.background_executor().timer(ANIMATION).await;
                }
                // Hiding lands later than the restore, which would flash the
                // normal window, so it stays clear until the app is gone.
                native.setAlphaValue(0.);
                // Hiding the application would take the floating terminal
                // with it, so then only this window leaves.
                let app = MainThreadMarker::new()
                    .map(NSApplication::sharedApplication)
                    .filter(|_| !cx.update(crate::workspace::floating_is_open));
                match &app {
                    Some(app) => app.hide(None),
                    None => native.orderOut(None),
                }
                restore(&native, &previous);
                for _ in 0..25 {
                    if app.as_ref().is_none_or(|app| app.isHidden()) {
                        break;
                    }
                    cx.background_executor().timer(HIDE_POLL).await;
                }
                // `isHidden` turns true slightly before the window leaves the screen.
                cx.background_executor().timer(HIDE_SETTLE).await;
                native.setAlphaValue(previous.alpha);
            } else if present(&native, &mut saved, size, animation) {
                presented_size = size;
                if animation != "off" {
                    cx.background_executor().timer(ANIMATION).await;
                    if let Some(previous) = &saved {
                        native.setMinSize(previous.min_size);
                    }
                }
            }
        }
    })
    .detach();
}

/// Hide a presented Quake window once focus leaves it.
pub fn activation_changed(window: &Window, cx: &App) {
    if !window.is_window_active()
        && is_presented(window)
        && let Some(quake) = cx.try_global::<Quake>()
    {
        // A full queue already holds a toggle or refresh from the user.
        let _ = quake.sender.try_send(Message::Blur);
    }
}

/// Give the window back the frame and level it had before being presented.
fn restore(window: &NSWindow, previous: &Saved) {
    set_panel(window, previous.class, previous.style);
    window.setHidesOnDeactivate(previous.hides_on_deactivate);
    hide_window_buttons(window, false);
    window.setLevel(previous.level);
    window.setCollectionBehavior(previous.behavior);
    window.setFrame_display(previous.frame, false);
    window.setMinSize(previous.min_size);
}

/// Swap between the window's own class and GPUI's panel class.
fn set_panel(window: &NSWindow, class: &AnyClass, style: NSWindowStyleMask) {
    let responder = window.firstResponder();
    let object: &AnyObject = window;
    // SAFETY: GPUI declares GPUIWindow and GPUIPanel with the same single ivar and
    // methods, and NSPanel adds no storage to NSWindow.
    unsafe { AnyObject::set_class(object, class) };
    window.setStyleMask(style);
    // AppKit only tells the window server about this flag at init (FB16484811).
    if window.respondsToSelector(sel!(_setPreventsActivation:)) {
        let prevents = style.contains(NSWindowStyleMask::NonactivatingPanel);
        // SAFETY: the selector exists and takes one BOOL.
        let _: () = unsafe { msg_send![window, _setPreventsActivation: prevents] };
    }
    window.makeFirstResponder(responder.as_deref());
}

/// The Quake window is dismissed by its hotkey, so it has no traffic lights.
fn hide_window_buttons(window: &NSWindow, hidden: bool) {
    for kind in [
        NSWindowButton::CloseButton,
        NSWindowButton::MiniaturizeButton,
        NSWindowButton::ZoomButton,
    ] {
        if let Some(button) = window.standardWindowButton(kind) {
            button.setHidden(hidden);
        }
    }
}

pub fn shortcut(cx: &App) -> Option<&str> {
    let key = &Prefs::get(cx).settings.quake_shortcut;
    (cx.try_global::<Quake>()?.registered? == hotkey(key)?).then_some(key)
}

pub fn toggle(cx: &App) {
    if let Some(state) = cx.try_global::<Quake>()
        && let Some(key) = state.registered
    {
        let _ = state.sender.try_send(Message::Toggle(key.id()));
    }
}

/// The hotkeys RaKit accepts: a fixed set of modifiers and one key.
fn hotkey(value: &str) -> Option<HotKey> {
    if value.len() > 32 {
        return None;
    }
    let (modifiers, key) = value.rsplit_once('+')?;
    let supported = matches!(
        modifiers,
        "Ctrl+Alt" | "Ctrl+Alt+Shift" | "Ctrl+Super" | "Super+Shift"
    ) && (key == "Backquote"
        || matches!(key.as_bytes(), [b'A'..=b'Z' | b'0'..=b'9'])
        || key.strip_prefix('F').is_some_and(|number| {
            number
                .parse::<u8>()
                .is_ok_and(|n| (1..=12).contains(&n) && n.to_string() == number)
        }));
    supported.then(|| value.parse().ok()).flatten()
}

/// Centered at the top of `visible`, never below the window's minimum size
/// nor beyond the screen.
fn quake_frame(visible: NSRect, minimum: NSSize, (width, height): (u64, u64)) -> NSRect {
    let width = (visible.size.width * width as f64 / 100.)
        .max(minimum.width)
        .min(visible.size.width);
    let height = (visible.size.height * height as f64 / 100.)
        .max(minimum.height)
        .min(visible.size.height);
    NSRect::new(
        NSPoint::new(
            visible.origin.x + (visible.size.width - width) / 2.,
            visible.origin.y + visible.size.height - height,
        ),
        NSSize::new(width, height),
    )
}

/// Whether `shortcut` can be registered, or already is.
pub fn available(shortcut: &str, cx: &App) -> bool {
    let (Some(quake), Some(next)) = (cx.try_global::<Quake>(), hotkey(shortcut)) else {
        return true;
    };
    if quake.registered == Some(next) {
        return true;
    }
    let free = quake.manager.register(next).is_ok();
    if free {
        let _ = quake.manager.unregister(next);
    }
    free
}

/// Register the configured hotkey, replacing the previous one.
pub fn apply(cx: &mut App) -> Option<&'static str> {
    if !cx.has_global::<Quake>() {
        return None;
    }
    let settings = &Prefs::get(cx).settings;
    let enabled = settings.quake_enabled;
    let shortcut = settings.quake_shortcut.clone();
    let quake = cx.global_mut::<Quake>();
    let next = enabled
        .unwrap_or(quake.default_enabled)
        .then(|| hotkey(&shortcut))
        .flatten();
    if next == quake.registered {
        // A full queue already holds a message that reads the current settings.
        let _ = quake.sender.try_send(Message::Refresh);
        return None;
    }
    if let Some(previous) = quake.registered.take() {
        let _ = quake.manager.unregister(previous);
    }
    let Some(next) = next else {
        let _ = quake.sender.try_send(Message::Refresh);
        return None;
    };
    if quake.manager.register(next).is_err() {
        return Some(t(
            "Quake hotkey is unavailable. Choose a different shortcut.",
        ));
    }
    quake.registered = Some(next);
    None
}

/// Present the Quake window on the screen under the pointer.
fn present(
    window: &NSWindow,
    saved: &mut Option<Saved>,
    size: (u64, u64),
    animation: &str,
) -> bool {
    let Some(main_thread) = MainThreadMarker::new() else {
        return false;
    };
    let pointer = NSEvent::mouseLocation();
    let screen = NSScreen::screens(main_thread)
        .iter()
        .find(|screen| {
            let frame = screen.frame();
            pointer.x >= frame.origin.x
                && pointer.y >= frame.origin.y
                && pointer.x < frame.origin.x + frame.size.width
                && pointer.y < frame.origin.y + frame.size.height
        })
        .or_else(|| NSScreen::mainScreen(main_thread));
    let Some(screen) = screen else {
        return false;
    };
    let Some(panel) = AnyClass::get(c"GPUIPanel") else {
        return false;
    };
    // A repeated presentation keeps the normal window's minimum, not a collapsed one.
    let minimum = saved
        .as_ref()
        .map_or_else(|| window.minSize(), |previous| previous.min_size);
    let target = quake_frame(screen.visibleFrame(), minimum, size);
    saved.get_or_insert_with(|| Saved {
        frame: window.frame(),
        min_size: window.minSize(),
        level: window.level(),
        alpha: window.alphaValue(),
        behavior: window.collectionBehavior(),
        class: AnyObject::class(window),
        style: window.styleMask(),
        hides_on_deactivate: window.hidesOnDeactivate(),
    });
    // A window already on a Space only joins the others once ordered in again.
    window.orderOut(None);
    set_panel(
        window,
        panel,
        window.styleMask() | NSWindowStyleMask::NonactivatingPanel,
    );
    window.setHidesOnDeactivate(false);
    window.setLevel(NSStatusWindowLevel);
    hide_window_buttons(window, true);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::CanJoinAllApplications,
    );
    let (initial, fades) = endpoint(target, animation);
    let alpha = saved.as_ref().map_or(1., |previous| previous.alpha);
    if animation != "off" {
        window.setMinSize(NSSize::new(1., 1.));
    }
    window.setFrame_display(initial, false);
    window.setAlphaValue(if fades { 0. } else { alpha });
    // Showing the panel keeps the frontmost app and its Space active.
    NSApplication::sharedApplication(main_thread).unhideWithoutActivation();
    window.orderFrontRegardless();
    window.makeKeyWindow();
    if animation != "off" {
        animate(window, target, fades.then_some(alpha));
    }
    true
}

fn endpoint(mut frame: NSRect, animation: &str) -> (NSRect, bool) {
    let size = match animation {
        "slide" => NSSize::new(frame.size.width, frame.size.height.min(28.)),
        // shortcut: rectangular collapse matches RaKit; use a compositor for a curved warp.
        "genie" => NSSize::new(
            frame.size.width * 0.45,
            (frame.size.height * 0.18).max(40.).min(frame.size.height),
        ),
        _ => frame.size,
    };
    frame.origin.x += (frame.size.width - size.width) / 2.;
    frame.origin.y += frame.size.height - size.height;
    frame.size = size;
    (frame, matches!(animation, "fade" | "genie"))
}

fn animate(window: &NSWindow, frame: NSRect, alpha: Option<f64>) {
    NSAnimationContext::beginGrouping();
    NSAnimationContext::currentContext().setDuration(ANIMATION.as_secs_f64());
    // SAFETY: NSWindow's animator proxy accepts these NSWindow setters.
    let animator: Retained<NSWindow> = unsafe { msg_send![window, animator] };
    animator.setFrame_display(frame, true);
    if let Some(alpha) = alpha {
        animator.setAlphaValue(alpha);
    }
    NSAnimationContext::endGrouping();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quake_endpoints_keep_the_top_center() {
        let frame = NSRect::new(NSPoint::new(10., 20.), NSSize::new(1000., 500.));
        assert_eq!(endpoint(frame, "fade"), (frame, true));
        let (slide, fades) = endpoint(frame, "slide");
        assert!(!fades);
        assert_eq!(
            slide,
            NSRect::new(NSPoint::new(10., 492.), NSSize::new(1000., 28.))
        );
        let (genie, fades) = endpoint(frame, "genie");
        assert!(fades);
        assert_eq!(
            genie,
            NSRect::new(NSPoint::new(285., 430.), NSSize::new(450., 90.))
        );
    }

    #[test]
    fn hotkey_requires_supported_modifiers_and_one_supported_key() {
        for value in [
            "Ctrl+Alt+Backquote",
            "Ctrl+Alt+Shift+F12",
            "Ctrl+Super+0",
            "Ctrl+Super+Q",
            "Super+Shift+X",
        ] {
            assert!(hotkey(value).is_some(), "{value}");
        }
        for value in [
            "A",
            "Ctrl+Alt+Escape",
            "Ctrl+A",
            "Ctrl+Super+F01",
            "Ctrl+Alt+Shift+A+B",
            "Ctrl+Alt+F13",
        ] {
            assert!(hotkey(value).is_none(), "{value}");
        }
    }

    #[test]
    fn frame_centers_at_top_and_clamps_to_minimum_and_screen_bounds() {
        let visible = NSRect::new(NSPoint::new(-1920., 32.), NSSize::new(1920., 800.));
        let minimum = NSSize::new(640., 420.);
        assert_eq!(
            quake_frame(visible, minimum, (100, 50)),
            NSRect::new(NSPoint::new(-1920., 412.), NSSize::new(1920., 420.))
        );
        assert_eq!(
            quake_frame(visible, minimum, (75, 60)),
            NSRect::new(NSPoint::new(-1680., 352.), NSSize::new(1440., 480.))
        );
        assert_eq!(quake_frame(visible, minimum, (1, 1)).size, minimum);
        assert_eq!(
            quake_frame(visible, NSSize::new(2000., 900.), (100, 100)),
            visible
        );
    }
}
