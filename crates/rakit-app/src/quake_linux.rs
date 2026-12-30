//! Linux desktop integrations. X11 owns global grabs and window placement.
#[path = "quake_portal.rs"]
mod portal;
use crate::prefs::Prefs;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use gpui::{App, Global, Window};
use ksni::TrayMethods;
use rakit_core::i18n::t;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::Cell;

thread_local! {static PRESENTED:Cell<bool>=const{Cell::new(false)};}
pub fn is_presented(_: &Window) -> bool {
    PRESENTED.get()
}

enum Message {
    Toggle(u32),
    PortalFailed(u32),
    Hide,
    Restore,
    Show,
    Open(usize),
    Refresh,
    Blur,
}
struct Desktop {
    x11: bool,
    hidden: bool,
    alt: Option<gpui::Task<()>>,
    sender: async_channel::Sender<Message>,
    tray: Option<ksni::Handle<Tray>>,
    stats: Option<gpui::Task<()>>,
    registered: Option<HotKey>,
    default_enabled: bool,
}
impl Global for Desktop {}
impl Drop for Desktop {
    fn drop(&mut self) {
        self.sender.close();
        if let Some(tray) = self.tray.take() {
            drop(tray.shutdown());
        }
    }
}
struct Tray(async_channel::Sender<Message>, String);

fn stats(handle: ksni::Handle<Tray>, cx: &App) -> gpui::Task<()> {
    let worker = cx.background_executor().clone();
    cx.background_executor().spawn(async move {
        let mut monitor = rakit_network::system_monitor::Dashboard::default();
        while !handle.is_closed() {
            let s = monitor.tray_sample();
            let mut fields = Vec::new();
            if let Some(cpu) = s.cpu {
                fields.push(format!("CPU {cpu:.0}%"));
            }
            if let Some(ram) = s.ram_used {
                fields.push(format!("RAM {:.1} GiB", ram as f64 / 1073741824.));
            }
            if let Some(rate) = s.traffic {
                fields.push(format!(
                    "↓ {:.0}  ↑ {:.0} KiB/s",
                    rate.download / 1024.,
                    rate.upload / 1024.
                ));
            }
            if handle
                .update(move |tray| tray.1 = fields.join(" · "))
                .await
                .is_none()
            {
                break;
            }
            worker.timer(std::time::Duration::from_secs(5)).await;
        }
    })
}
impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "dev.rakit.native".into()
    }
    fn title(&self) -> String {
        "RaKit".into()
    }
    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        let _ = self.0.try_send(Message::Restore);
        false
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "RaKit".into(),
            description: self.1.clone(),
            ..Default::default()
        }
    }
    fn icon_name(&self) -> String {
        "utilities-terminal".into()
    }
    fn activate(&mut self, _: i32, _: i32) {
        let _ = self.0.try_send(Message::Show);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        [
            "RaKit",
            "System Monitor",
            "Network Tools",
            "SSH",
            "Notes",
            "Database",
            "Settings",
            "Quit",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, label)| {
            ksni::menu::StandardItem {
                label: if i == 0 && !self.1.is_empty() {
                    self.1.clone()
                } else {
                    t(label).into()
                },
                activate: Box::new(move |tray: &mut Self| {
                    let _ = tray.0.try_send(Message::Open(i));
                }),
                ..Default::default()
            }
            .into()
        })
        .collect()
    }
}
fn xid(window: &Window) -> Option<u32> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Xcb(h) => Some(h.window.get()),
        RawWindowHandle::Xlib(h) => u32::try_from(h.window).ok(),
        _ => None,
    }
}
/// Only X11 lets a client ask the window manager for this.
pub fn can_stay_on_top(window: &Window, _: &App) -> bool {
    xid(window).is_some()
}
pub fn stay_on_top(window: &Window, on: bool, cx: &mut App) {
    let Some(id) = xid(window) else { return };
    // The window manager ignores the request until the window is mapped.
    let mapped = cx
        .background_executor()
        .timer(std::time::Duration::from_millis(200));
    gpui::AppContext::background_spawn(cx, async move {
        mapped.await;
        if let Err(error) = above(id, on) {
            eprintln!("Unable to keep the window on top: {error}");
        }
    })
    .detach();
}
fn above(id: u32, on: bool) -> Result<(), Box<dyn std::error::Error>> {
    use x11rb::{connection::Connection, protocol::xproto::*};
    let (c, screen) = x11rb::connect(None)?;
    let root = c.setup().roots[screen].root;
    let state = c.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let above = c.intern_atom(false, b"_NET_WM_STATE_ABOVE")?.reply()?.atom;
    let event = ClientMessageEvent::new(32, id, state, [u32::from(on), above, 0, 1, 0]);
    c.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    )?
    .check()?;
    Ok(())
}
thread_local! {static ALT:Cell<(bool,bool)>=const{Cell::new((false,false))};}
pub fn meta(mode: &str) -> bool {
    let (left, right) = ALT.get();
    match mode {
        "left" => left,
        "right" => right,
        "both" => true,
        _ => false,
    }
}

// GPUI reports a single Alt modifier. Resolve the side only on an Alt modifier
// change in the focused app, and only when a side-specific binding is selected.
pub fn modifiers(event: &gpui::ModifiersChangedEvent, window: &mut Window, cx: &mut App) {
    if !x11(cx) {
        ALT.set((event.modifiers.alt, event.modifiers.alt));
        return;
    }
    cx.global_mut::<Desktop>().alt = None;
    ALT.set((false, false));
    if !event.modifiers.alt
        || !window.is_window_active()
        || !matches!(
            Prefs::get(cx).settings.option_as_meta_mode.as_str(),
            "left" | "right"
        )
    {
        return;
    }
    let Some(id) = xid(window) else { return };
    let task = cx.spawn(async move |cx| {
        let side = cx
            .background_executor()
            .spawn(async move { alt_side(id) })
            .await;
        if let Some(side) = side {
            ALT.set(side);
        }
    });
    cx.global_mut::<Desktop>().alt = Some(task);
}
fn alt_side(id: u32) -> Option<(bool, bool)> {
    use x11rb::{connection::Connection, protocol::xproto::ConnectionExt};
    let (c, _) = x11rb::connect(None).ok()?;
    if c.get_input_focus().ok()?.reply().ok()?.focus != id {
        return None;
    }
    let first = c.setup().min_keycode;
    let count = c.setup().max_keycode.checked_sub(first)?.checked_add(1)?;
    let layout = c.get_keyboard_mapping(first, count).ok()?.reply().ok()?;
    if layout.keysyms_per_keycode == 0 {
        return None;
    }
    let state = c.query_keymap().ok()?.reply().ok()?;
    let down = |symbol| {
        layout
            .keysyms
            .chunks(layout.keysyms_per_keycode as usize)
            .enumerate()
            .any(|(i, syms)| {
                let key = first as usize + i;
                syms.first() == Some(&symbol)
                    && state
                        .keys
                        .get(key / 8)
                        .is_some_and(|b| b & (1 << (key % 8)) != 0)
            })
    };
    Some((down(0xffe9), down(0xffea)))
}

pub fn x11(cx: &App) -> bool {
    cx.try_global::<Desktop>().is_some_and(|d| d.x11)
}
pub fn hide(cx: &App) -> bool {
    can_hide(cx)
        && cx
            .global::<Desktop>()
            .sender
            .try_send(Message::Hide)
            .is_ok()
}
fn can_hide(cx: &App) -> bool {
    Prefs::get(cx).settings.menu_bar.close_to_tray
        && cx
            .try_global::<Desktop>()
            .and_then(|d| d.tray.as_ref())
            .is_some_and(|h| !h.is_closed())
}
pub fn available(shortcut: &str, cx: &App) -> bool {
    cx.has_global::<Desktop>() && hotkey(shortcut).is_some()
}
pub fn apply(cx: &mut App) -> Option<&'static str> {
    let _ = cx
        .try_global::<Desktop>()?
        .sender
        .try_send(Message::Refresh);
    None
}
pub fn activation_changed(window: &Window, cx: &mut App) {
    if !window.is_window_active() {
        ALT.set((false, false));
        cx.global_mut::<Desktop>().alt = None;
    }
    if PRESENTED.get()
        && !window.is_window_active()
        && let Some(d) = cx.try_global::<Desktop>()
    {
        let _ = d.sender.try_send(Message::Blur);
    }
}
pub fn start(default_enabled: bool, window: &Window, cx: &mut App) {
    let main = window.window_handle();
    let id = xid(window);
    let manager = id.and_then(|_| GlobalHotKeyManager::new().ok());
    let (sender, receiver) = async_channel::bounded(8);
    let keys = sender.clone();
    if manager.is_some() {
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state == HotKeyState::Released {
                let _ = keys.try_send(Message::Toggle(event.id()));
            }
        }));
    }
    cx.set_global(Desktop {
        x11: manager.is_some(),
        hidden: false,
        alt: None,
        sender,
        tray: None,
        stats: None,
        registered: None,
        default_enabled: default_enabled && id.is_some(),
    });
    if let Some(error) = apply(cx) {
        eprintln!("{error}");
    }
    cx.spawn(async move |cx| desktop_events(cx, main, id, manager, receiver).await)
        .detach();
}

async fn desktop_events(
    cx: &mut gpui::AsyncApp,
    main: gpui::AnyWindowHandle,
    id: Option<u32>,
    manager: Option<GlobalHotKeyManager>,
    receiver: async_channel::Receiver<Message>,
) {
    let mut saved = None;

    let mut portal_stop = None;

    let manager = manager.map(std::sync::Arc::new);
    while let Ok(msg) = receiver.recv().await {
        let (show, active, tx, blur, mut registered) = cx.update(|cx| {
            let d = cx.global::<Desktop>();
            let s = &Prefs::get(cx).settings;
            (
                s.menu_bar.show_icon,
                d.tray.as_ref().is_some_and(|h| !h.is_closed()),
                d.sender.clone(),
                s.window_opacity < 100 && s.window_blur_radius > 0,
                d.registered,
            )
        });
        if matches!(msg, Message::Refresh) {
            let next = cx.update(|cx| {
                let s = &Prefs::get(cx).settings;
                s.quake_enabled
                    .unwrap_or(cx.global::<Desktop>().default_enabled)
                    .then(|| hotkey(&s.quake_shortcut))
                    .flatten()
            });
            if next != registered && manager.is_none() {
                drop(portal_stop.take());

                registered = next;
                if let Some(key) = next {
                    let chord = cx.update(|cx| Prefs::get(cx).settings.quake_shortcut.clone());
                    let (cancel, stop) = async_channel::bounded(1);
                    portal_stop = Some(cancel);
                    cx.background_executor()
                        .spawn(portal::listen(chord, key.id(), tx.clone(), stop))
                        .detach();
                }
            }
            if next != registered
                && let Some(m) = manager.clone()
            {
                let ok = cx
                    .background_executor()
                    .spawn(async move {
                        if let Some(k) = next
                            && m.register(k).is_err()
                        {
                            return false;
                        }
                        if let Some(k) = registered {
                            let _ = m.unregister(k);
                        }
                        true
                    })
                    .await;
                if ok {
                    registered = next;
                } else {
                    let _ = main.update(cx, |_, window, cx| {
                        crate::ui::Toast::warn(t(
                            "Quake hotkey is unavailable. Choose a different shortcut.",
                        ))
                        .show(window, cx);
                    });
                }
            }
        }
        if matches!(msg, Message::Refresh) && show != active {
            if show {
                match cx
                    .background_executor()
                    .spawn(async move { Tray(tx, String::new()).spawn().await })
                    .await
                {
                    Ok(handle) => cx.update(|cx| {
                        let task = stats(handle.clone(), cx);
                        let desktop = cx.global_mut::<Desktop>();
                        desktop.stats = Some(task);
                        desktop.tray = Some(handle);
                    }),
                    Err(_) => eprintln!("RaKit: system tray unavailable."),
                }
            } else if let Some(handle) = cx.update(|cx| cx.global_mut::<Desktop>().tray.take()) {
                cx.update(|cx| cx.global_mut::<Desktop>().stats = None);
                handle.shutdown().await;
            }
        }
        if let Message::PortalFailed(k) = msg
            && registered.is_some_and(|h| h.id() == k)
        {
            registered = None;
            let _ = main.update(cx, |_, window, cx| {
                crate::ui::Toast::warn(t(
                    "The Wayland shortcut was declined or the desktop portal is unavailable.",
                ))
                .show(window, cx);
            });
        }
        if let Some(id) = id {
            let (hidden, hide, skip) = cx.update(|cx| {
                let d = cx.global::<Desktop>();
                let hide = matches!(msg, Message::Hide) && can_hide(cx);
                let skip = d.tray.as_ref().is_some_and(|h| !h.is_closed())
                    && Prefs::get(cx).settings.menu_bar.hide_from_dock
                    && !matches!(msg, Message::Restore);
                (d.hidden, hide, skip)
            });
            let restore = hidden
                && (matches!(
                    msg,
                    Message::Show | Message::Open(_) | Message::Restore | Message::Toggle(_)
                ) || !show);
            if hide || restore || matches!(msg, Message::Refresh | Message::Restore) {
                let ok = cx
                    .background_executor()
                    .spawn(async move {
                        visibility(
                            id,
                            if hide {
                                Some(false)
                            } else if restore {
                                Some(true)
                            } else {
                                None
                            },
                            skip,
                        )
                        .is_ok()
                    })
                    .await;
                if ok && (hide || restore) {
                    cx.update(|cx| cx.global_mut::<Desktop>().hidden = hide);
                    if hide {
                        continue;
                    }
                }
                if matches!(msg, Message::Restore) && !hidden {
                    continue;
                }
            }
        }
        let Ok(frame) = main.update(cx, |_, window, cx| {
            let desktop = cx.global_mut::<Desktop>();
            if desktop.registered != registered {
                desktop.registered = registered;
                window.refresh();
            }
            let key = registered;
            let s = &Prefs::get(cx).settings;
            let scale = window.scale_factor();
            match msg {
                Message::Open(i) => {
                    use crate::workspace::*;
                    window.activate_window();
                    let action: Box<dyn gpui::Action> = match i {
                        1 => Box::new(OpenSystemMonitor),
                        2 => Box::new(OpenNetwork),
                        3 => Box::new(OpenSsh),
                        4 => Box::new(OpenNotes),
                        5 => Box::new(OpenDatabase),
                        6 => Box::new(OpenSettings),
                        7 => Box::new(crate::Quit),
                        _ => return None,
                    };
                    window.dispatch_action(action, cx);
                    return None;
                }
                Message::Hide if can_hide(cx) => {
                    window.minimize_window();
                    return None;
                }
                Message::Show | Message::Restore => {
                    window.activate_window();
                    return None;
                }
                Message::Toggle(k) if key.map(|h| h.id()) == Some(k) => {
                    if saved.is_none() {
                        let bounds = window.display(cx)?.bounds();
                        let min = crate::window_frame::minimum_size();
                        let w = (bounds.size.width * (s.quake_width as f32 / 100.)).max(min.width);
                        let h =
                            (bounds.size.height * (s.quake_height as f32 / 100.)).max(min.height);
                        saved = Some(window.bounds());
                        PRESENTED.set(true);
                        window.activate_window();
                        if id.is_none() {
                            window.resize(gpui::size(w, h));
                        }
                        return Some((
                            gpui::Bounds::new(
                                gpui::point(
                                    bounds.origin.x + (bounds.size.width - w) * 0.5,
                                    bounds.origin.y,
                                ),
                                gpui::size(w, h),
                            ),
                            scale,
                        ));
                    }
                }
                Message::Blur if !window.is_window_active() => {}
                Message::Refresh if key.is_none() => {}
                _ => return None,
            }
            let old = saved.take()?;
            PRESENTED.set(false);
            if id.is_none() {
                window.resize(old.size);
            }
            if !matches!(msg, Message::Refresh) {
                window.minimize_window();
            }
            Some((old, scale))
        }) else {
            break;
        };
        if let Some(id) = id
            && (frame.is_some() || matches!(msg, Message::Refresh))
        {
            let animation = cx.update(|cx| {
                if PRESENTED.get() && frame.is_some() && !cx.reduce_motion() {
                    Prefs::get(cx).settings.quake_animation.clone()
                } else {
                    "off".into()
                }
            });
            cx.background_executor()
                .spawn(async move {
                    if configure(id, frame, blur, &animation).is_err() {
                        eprintln!("RaKit: X11 window configuration failed.");
                    }
                })
                .await;
        }
    }
}

fn visibility(id: u32, mapped: Option<bool>, skip: bool) -> Result<(), Box<dyn std::error::Error>> {
    use x11rb::{connection::Connection, protocol::xproto::*};
    let (c, screen) = x11rb::connect(None)?;
    let root = c.setup().roots[screen].root;
    if mapped == Some(true) {
        c.map_window(id)?.check()?;
    }
    let state = c.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let taskbar = c
        .intern_atom(false, b"_NET_WM_STATE_SKIP_TASKBAR")?
        .reply()?
        .atom;
    let event = ClientMessageEvent::new(32, id, state, [u32::from(skip), taskbar, 0, 1, 0]);
    c.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    )?
    .check()?;
    if mapped == Some(false) {
        c.unmap_window(id)?.check()?;
    }
    Ok(())
}
fn configure(
    id: u32,
    frame: Option<(gpui::Bounds<gpui::Pixels>, f32)>,
    blur: bool,
    animation: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    use x11rb::{protocol::xproto::*, wrapper::ConnectionExt as _};
    let (c, _) = x11rb::connect(None)?;
    let prop = c
        .intern_atom(false, b"_KDE_NET_WM_BLUR_BEHIND_REGION")?
        .reply()?
        .atom;
    if blur {
        c.change_property32(PropMode::REPLACE, id, prop, AtomEnum::CARDINAL, &[])?
            .check()?;
    } else {
        c.delete_property(id, prop)?.check()?;
    }
    if let Some((b, scale)) = frame {
        let p = |v: gpui::Pixels| (f32::from(v) * scale).round();
        let opacity = if animation == "fade" {
            Some(
                c.intern_atom(false, b"_NET_WM_WINDOW_OPACITY")?
                    .reply()?
                    .atom,
            )
        } else {
            None
        };
        let steps = if animation == "off" { 1 } else { 10 };
        for step in 1..=steps {
            let progress = 1. - (1. - step as f32 / steps as f32).powi(3);
            let mut x = p(b.origin.x);
            let mut y = p(b.origin.y);
            let mut width = p(b.size.width);
            let mut height = p(b.size.height);
            match animation {
                "slide" => y -= height * (1. - progress),
                "genie" => {
                    let factor = 0.5 + progress * 0.5;
                    x += width * (1. - factor) * 0.5;
                    width *= factor;
                    height *= factor;
                }
                _ => {}
            }
            c.configure_window(
                id,
                &ConfigureWindowAux::new()
                    .x(x as i32)
                    .y(y as i32)
                    .width(width as u32)
                    .height(height as u32),
            )?
            .check()?;
            if let Some(atom) = opacity {
                if step == steps {
                    c.delete_property(id, atom)?.check()?;
                } else {
                    c.change_property32(
                        PropMode::REPLACE,
                        id,
                        atom,
                        AtomEnum::CARDINAL,
                        &[(progress * u32::MAX as f32) as u32],
                    )?
                    .check()?;
                }
            }
            if step < steps {
                std::thread::sleep(std::time::Duration::from_millis(16));
            }
        }
    }
    Ok(())
}

pub fn shortcut(cx: &App) -> Option<&str> {
    let key = &Prefs::get(cx).settings.quake_shortcut;
    (cx.try_global::<Desktop>()?.registered? == hotkey(key)?).then_some(key)
}

pub fn toggle(cx: &App) {
    if let Some(state) = cx.try_global::<Desktop>()
        && let Some(key) = state.registered
    {
        let _ = state.sender.try_send(Message::Toggle(key.id()));
    }
}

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

#[test]
fn quake_requires_a_supported_chord() {
    assert!(hotkey("Super+Shift+X").is_some());
    assert!(hotkey("Ctrl+Alt+F12").is_some());
    assert!(hotkey("A").is_none());
    assert!(hotkey("Ctrl+Alt+F13").is_none());
}

#[test]
fn x11_applies_geometry_and_blur_to_an_unmapped_window() {
    use x11rb::{connection::Connection, protocol::xproto::*};
    if std::env::var_os("DISPLAY").is_none() {
        return;
    }
    let (c, screen) = x11rb::connect(None).unwrap();
    let root = c.setup().roots[screen].root;
    let id = c.generate_id().unwrap();
    c.create_window(
        0,
        id,
        root,
        0,
        0,
        10,
        10,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().override_redirect(1),
    )
    .unwrap()
    .check()
    .unwrap();
    let b = gpui::Bounds::new(
        gpui::point(gpui::px(20.), gpui::px(0.)),
        gpui::size(gpui::px(800.), gpui::px(450.)),
    );
    let prop = c
        .intern_atom(false, b"_KDE_NET_WM_BLUR_BEHIND_REGION")
        .unwrap()
        .reply()
        .unwrap()
        .atom;
    let blurred = || {
        c.get_property(false, id, prop, AtomEnum::ANY, 0, 1)
            .unwrap()
            .reply()
            .unwrap()
            .type_
            != 0
    };
    for mode in ["off", "slide", "genie", "fade"] {
        configure(id, Some((b, 1.)), true, mode).unwrap();
        let g = c.get_geometry(id).unwrap().reply().unwrap();
        assert_eq!((g.x, g.y, g.width, g.height), (20, 0, 800, 450));
        assert!(blurred());
    }
    configure(id, None, false, "off").unwrap();
    for (mapped, expected) in [(true, MapState::VIEWABLE), (false, MapState::UNMAPPED)] {
        visibility(id, Some(mapped), false).unwrap();
        assert_eq!(
            c.get_window_attributes(id)
                .unwrap()
                .reply()
                .unwrap()
                .map_state,
            expected
        );
    }
    assert!(!blurred());
}

#[test]
fn meta_only_uses_selected_side() {
    ALT.set((true, false));
    assert!(meta("left") && !meta("right") && meta("both"));
    ALT.set((false, true));
    assert!(!meta("left") && meta("right") && !meta("none"));
    ALT.set((false, false));
}

#[test]
fn tray_shows_metrics_and_routes_activation() {
    use ksni::Tray as _;
    let (tx, rx) = async_channel::bounded(1);
    let mut tray = Tray(tx, "CPU 15% · RAM 4 GiB".into());
    assert!(tray.tool_tip().description.contains("15%"));
    tray.activate(0, 0);
    assert!(matches!(rx.try_recv(), Ok(Message::Show)));
}
