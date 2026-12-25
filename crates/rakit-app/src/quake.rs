//! Quake mode: a global hotkey that drops the window from the top of the screen.
//!
//! shortcut: Quake activates the normal window and may switch Spaces.
//! Use a non-activating panel when GPUI supports transferring the workspace and IME.

use crate::prefs::Prefs;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use gpui::{App, Global, Window};
use objc2::{MainThreadMarker, msg_send, rc::Retained};
use objc2_app_kit::{
    NSAnimationContext, NSApplication, NSEvent, NSScreen, NSStatusWindowLevel, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWindowLevel, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use rakit_core::i18n::t;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::time::Duration;

const ANIMATION: Duration = Duration::from_millis(200);

struct Quake {
    manager: GlobalHotKeyManager,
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

pub(crate) fn is_presented(window: &Window) -> bool {
    native_window(window).is_some_and(|window| window.level() == NSStatusWindowLevel)
}

pub fn start(default_enabled: bool, window: &Window, cx: &mut App) {
    let (Some(native), Ok(manager)) = (native_window(window), GlobalHotKeyManager::new()) else {
        eprintln!("Quake mode is unavailable.");
        return;
    };
    let (sender, receiver) = async_channel::bounded(1);
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        if event.state == HotKeyState::Released {
            // A toggle already waiting is enough.
            let _ = sender.try_send(event.id());
        }
    }));
    cx.set_global(Quake {
        manager,
        registered: None,
        default_enabled,
    });
    if let Some(error) = apply(cx) {
        eprintln!("{error}");
    }
    cx.spawn(async move |cx| {
        let mut saved: Option<Saved> = None;
        while let Ok(id) = receiver.recv().await {
            let Some((size, animation)) = cx.update(|cx| {
                if cx.global::<Quake>().registered.map(|key| key.id()) != Some(id) {
                    return None;
                }
                let settings = &Prefs::get(cx).settings;
                Some((
                    (settings.quake_width, settings.quake_height),
                    settings.quake_animation.clone(),
                ))
            }) else {
                continue;
            };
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
                if let Some(main) = MainThreadMarker::new() {
                    NSApplication::sharedApplication(main).hide(None);
                }
                native.setLevel(previous.level);
                native.setCollectionBehavior(previous.behavior);
                native.setFrame_display(previous.frame, false);
                native.setAlphaValue(previous.alpha);
                native.setMinSize(previous.min_size);
            } else if present(&native, &mut saved, size, animation) {
                cx.update(|cx| cx.activate(true));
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
        .then(|| shortcut.parse::<HotKey>().ok())
        .flatten();
    if next == quake.registered {
        return None;
    }
    if let Some(previous) = quake.registered.take() {
        let _ = quake.manager.unregister(previous);
    }
    let next = next?;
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
    (width, height): (u64, u64),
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
    let area = screen.visibleFrame();
    let size = NSSize::new(
        area.size.width * width as f64 / 100.,
        area.size.height * height as f64 / 100.,
    );
    let target = NSRect::new(
        NSPoint::new(
            area.origin.x + (area.size.width - size.width) / 2.,
            area.origin.y + area.size.height - size.height,
        ),
        size,
    );
    saved.get_or_insert_with(|| Saved {
        frame: window.frame(),
        min_size: window.minSize(),
        level: window.level(),
        alpha: window.alphaValue(),
        behavior: window.collectionBehavior(),
    });
    window.setLevel(NSStatusWindowLevel);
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
    window.makeKeyAndOrderFront(None);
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
}
