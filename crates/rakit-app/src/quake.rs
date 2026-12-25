//! Quake mode: a global hotkey that drops the window from the top of the screen.
//!
//! shortcut: Quake activates the normal window and may switch Spaces.
//! Use a non-activating panel when GPUI supports transferring the workspace and IME.

use crate::prefs::Prefs;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use gpui::{App, Global, Window};
use objc2::{MainThreadMarker, msg_send, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSEvent, NSScreen, NSStatusWindowLevel, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWindowLevel, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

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
    level: NSWindowLevel,
    behavior: NSWindowCollectionBehavior,
}

fn native_window(window: &Window) -> Option<Retained<NSWindow>> {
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
        let mut saved = None;
        while let Ok(id) = receiver.recv().await {
            let Some((size, animate)) = cx.update(|cx| {
                if cx.global::<Quake>().registered.map(|key| key.id()) != Some(id) {
                    return None;
                }
                let settings = &Prefs::get(cx).settings;
                Some((
                    (settings.quake_width, settings.quake_height),
                    settings.quake_animate,
                ))
            }) else {
                continue;
            };
            // AppKit resizes call back into GPUI, so no app state is borrowed here.
            if toggle(&native, &mut saved, size, animate) {
                cx.update(|cx| cx.activate(true));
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
        return Some("Quake hotkey is unavailable. Choose a different shortcut.");
    }
    quake.registered = Some(next);
    None
}

/// Present or dismiss the window; true requests app activation for keyboard input.
fn toggle(
    window: &NSWindow,
    saved: &mut Option<Saved>,
    (width, height): (u64, u64),
    animate: bool,
) -> bool {
    let Some(main_thread) = MainThreadMarker::new() else {
        return false;
    };
    if window.attachedSheet().is_some()
        || window.styleMask().contains(NSWindowStyleMask::FullScreen)
    {
        return false;
    }
    if window.isVisible()
        && let Some(previous) = saved.take()
    {
        // Hide before restoring the regular geometry and Space association.
        // AppKit can then return focus to the previous application.
        NSApplication::sharedApplication(main_thread).hide(None);
        window.setLevel(previous.level);
        window.setCollectionBehavior(previous.behavior);
        window.setFrame_display(previous.frame, false);
        return false;
    }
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
        level: window.level(),
        behavior: window.collectionBehavior(),
    });
    window.setLevel(NSStatusWindowLevel);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::CanJoinAllApplications,
    );
    let animate =
        animate && !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
    if animate {
        let collapsed = size.height.min(28.);
        window.setFrame_display(
            NSRect::new(
                NSPoint::new(
                    target.origin.x,
                    area.origin.y + area.size.height - collapsed,
                ),
                NSSize::new(size.width, collapsed),
            ),
            false,
        );
    }
    window.makeKeyAndOrderFront(None);
    if animate {
        // SAFETY: NSWindow's animator proxy accepts the NSWindow setters.
        let animator: Retained<NSWindow> = unsafe { msg_send![window, animator] };
        animator.setFrame_display(target, true);
    } else {
        window.setFrame_display(target, true);
    }
    true
}
