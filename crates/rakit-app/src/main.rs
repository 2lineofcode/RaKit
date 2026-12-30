mod agent_send;
mod ai;
mod ai_key;
mod background;
mod credential_files;
mod database;
mod docker;
mod dropdown;
mod explorer;
mod git;
mod history;
mod icons;
mod memory;
#[cfg(target_os = "macos")]
mod menu_bar;
mod motion;
mod network;
mod notes;
mod palette;
mod pane;
mod prefs;
mod preview;
#[cfg_attr(target_os = "linux", path = "quake_linux.rs")]
mod quake;
mod recent;
mod runtime;
mod settings;
mod settings_writer;
mod ssh_passwords;
mod store;
mod system_monitor;
mod ui;
mod window_frame;
mod workspace;

use gpui::{
    App, AppContext, Bounds, KeyBinding, Menu, MenuItem, WindowBounds, WindowOptions, actions, px,
    size,
};
use history::History;
use prefs::Prefs;
use rakit_core::{DataDir, keybindings, layout, settings::Settings};
use std::time::Duration;
use std::{cell::RefCell, rc::Rc};
use store::LayoutStore;
use workspace::{Sessions, Workspace};

actions!(rakit, [Quit]);

fn main() {
    if let Some(status) = rakit_terminal::ssh::askpass::run() {
        std::process::exit(status);
    }
    rakit_terminal::ssh::use_saved_passwords(ssh_passwords::typed);

    // Small local reads happen before the event loop starts.
    let data = match DataDir::from_env() {
        Ok(data) => data,
        Err(error) => {
            eprintln!("RaKit data directory is unavailable: {error}");
            std::process::exit(1);
        }
    };
    let unlocked = data.unlock_writes();
    if let Err(error) = rakit_core::settings::recover(&data) {
        eprintln!("{error}");
    }
    let settings = Settings::load(&data);
    let frame_data = data.clone();
    let keys = keybindings::load(&data);
    let (restored, mut notice) = match layout::load(&data) {
        Ok(saved) => (saved, None),
        Err(error) => (None, Some(error)),
    };
    let has_saved_ssh = restored
        .as_ref()
        .is_some_and(|layout| !layout.ssh_hosts.is_empty());
    let history_data = data.clone();
    let quake_default = !data.is_isolated();
    notice = notice.or(unlocked.err());
    let store = match notice {
        Some(_) => None,
        None if !data.is_writable() => None,
        None => LayoutStore::start(data)
            .map_err(|_| notice = Some("Terminal layout will not be saved."))
            .ok(),
    };
    let native_application = gpui_platform::application();
    #[cfg(target_os = "macos")]
    native_application.on_reopen(menu_bar::reopen);
    native_application
        .with_assets(icons::Assets)
        .run(move |cx: &mut App| {
            const APP_ID: &str = "dev.rakit.native.dev";
            cx.set_app_identity(APP_ID, "RaKit");
            #[cfg(target_os = "macos")]
            cx.set_reduce_motion(
                objc2_app_kit::NSWorkspace::sharedWorkspace()
                    .accessibilityDisplayShouldReduceMotion(),
            );
            #[cfg(target_os = "linux")]
            cx.spawn(async move |cx| {
                let reduced = cx
                    .background_executor()
                    .spawn(async {
                        let mut cmd = std::process::Command::new("/usr/bin/gsettings");
                        cmd.args(["get", "org.gnome.desktop.interface", "enable-animations"]);
                        rakit_core::process_wait::run_prepared(
                            cmd,
                            &std::sync::atomic::AtomicBool::new(false),
                            Duration::from_secs(2),
                        )
                        .is_ok_and(|v| v.success && v.stdout.trim() == "false")
                    })
                    .await;
                if reduced {
                    cx.update(|cx| cx.set_reduce_motion(true));
                }
            })
            .detach();
            gpui_kit::init(cx);
            pane::bind_composer(cx);
            notes::bind(cx);
            cx.set_global(Prefs::new(settings));
            #[cfg(target_os = "linux")]
            ui::install_prompts(cx);
            cx.on_app_quit(|cx| {
                let codex = Prefs::get(cx).codex.clone();
                cx.spawn(async move |_| codex.close().await)
            })
            .detach();
            cx.on_app_quit(|_| settings_writer::flush()).detach();
            cx.set_global(History::default());
            // Startup parses fonts, settings and history that are dropped again.
            memory::release_after(Duration::from_secs(8), cx);
            let stored =
                cx.background_spawn(async move { rakit_core::history::load(&history_data) });
            cx.spawn(async move |cx| match stored.await {
                Ok(entries) => cx.update(|cx| History::load(cx, entries)),
                Err(error) => eprintln!("{error}"),
            })
            .detach();
            let sessions = Rc::new(RefCell::new(Sessions::with_store(store)));
            {
                let sessions = sessions.clone();
                cx.on_app_quit(move |cx| sessions.borrow_mut().shutdown(cx))
                    .detach();
            }
            cx.bind_keys(workspace::bindings(&keys, cx).into_iter().chain([
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new(
                    "cmd-enter",
                    git::CommitChanges,
                    Some(git::COMMIT_KEY_CONTEXT),
                ),
            ]));
            cx.set_menus([Menu {
                name: "RaKit".into(),
                disabled: false,
                items: vec![MenuItem::action("Quit RaKit", Quit)],
            }]);
            let load_initial = {
                let data = frame_data.clone();
                cx.background_spawn(async move {
                    let migration = if data.is_writable() {
                        credential_files::migrate(&data).err()
                    } else {
                        None
                    };
                    let hosts = if has_saved_ssh {
                        rakit_core::ssh::hosts(&data).unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    (
                        window_frame::load(&data),
                        hosts,
                        migration,
                        workspace::state::load(&data),
                    )
                })
            };
            cx.spawn(async move |cx| {
                let (frame, restored_hosts, migration, ui_state) = load_initial.await;
                let notice = notice.or(migration);
                let (display_id, bounds) = cx.update(|cx| {
                    frame
                        .and_then(|frame| window_frame::fit(frame, cx))
                        .unwrap_or_else(|| {
                            (None, Bounds::centered(None, size(px(1040.), px(738.)), cx))
                        })
                });
                if cx
                    .open_window(
                        WindowOptions {
                            #[cfg(target_os = "linux")]
                            app_id: Some(APP_ID.into()),
                            #[cfg(target_os = "linux")]
                            icon: image::load_from_memory(include_bytes!("../assets/app-icon.png"))
                                .ok()
                                .map(|icon| icon.into_rgba8().into()),
                            window_bounds: Some(WindowBounds::Windowed(bounds)),
                            window_min_size: Some(window_frame::minimum_size()),
                            display_id,
                            titlebar: Some(gpui::TitlebarOptions {
                                title: Some("RaKit".into()),
                                appears_transparent: true,
                                traffic_light_position: Some(gpui::point(px(12.5), px(11.))),
                            }),
                            // Let GPUI hit-test tabs before AppKit can start a window drag.
                            app_owns_titlebar_drag: true,
                            ..Default::default()
                        },
                        move |window, cx| {
                            let frames = window_frame::writer(frame_data.clone(), cx);
                            quake::start(quake_default, window, cx);
                            let workspace = cx.new(|cx| {
                                cx.observe_window_bounds(window, move |_, window, cx| {
                                    window_frame::remember(window, &frames, cx);
                                })
                                .detach();
                                cx.observe_window_activation(window, |_, window, cx| {
                                    quake::activation_changed(window, cx);
                                    if !window.is_window_active() {
                                        memory::release_after(Duration::from_secs(2), cx);
                                    }
                                })
                                .detach();
                                Workspace::new(
                                    sessions,
                                    frame_data,
                                    (restored, restored_hosts),
                                    ui_state,
                                    notice,
                                    window,
                                    cx,
                                )
                            });
                            let main = window.window_handle();
                            let main_id = main.window_id();
                            cx.on_window_closed(move |cx, id| {
                                if id == main_id {
                                    cx.quit();
                                }
                            })
                            .detach();
                            #[cfg(target_os = "macos")]
                            {
                                let ping = workspace.read(cx).menu_bar_ping(cx);
                                let data = workspace.read(cx).menu_bar_data();
                                menu_bar::start(main, workspace.downgrade(), ping, data, cx);
                            }
                            let weak = workspace.downgrade();
                            window.on_window_should_close(cx, move |window, cx| {
                                #[cfg(target_os = "linux")]
                                if quake::hide(cx) {
                                    return false;
                                }
                                #[cfg(target_os = "macos")]
                                if menu_bar::can_hide(cx) {
                                    menu_bar::hide_main(window, cx);
                                    return false;
                                }
                                let _ = weak
                                    .update(cx, |workspace, cx| workspace.request_quit(window, cx));
                                false
                            });
                            let weak = workspace.downgrade();
                            let handle = window.window_handle();
                            cx.on_action(move |_: &Quit, cx| {
                                let weak = weak.clone();
                                // Key dispatch still owns the window until this callback returns.
                                cx.defer(move |cx| {
                                    let _ = handle.update(cx, |_, window, cx| {
                                        let _ = weak.update(cx, |workspace, cx| {
                                            workspace.request_quit(window, cx)
                                        });
                                    });
                                });
                            });
                            // The component root paints an opaque background, which would
                            // hide Window opacity. The workspace paints its own.
                            cx.new(|cx| {
                                gpui::Styled::bg(
                                    gpui_kit::base::Root::new(workspace, window, cx),
                                    gpui::transparent_black(),
                                )
                            })
                        },
                    )
                    .await
                    .is_err()
                {
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
}
