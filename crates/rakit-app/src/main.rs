mod background;
mod explorer;
mod git;
mod history;
mod icons;
mod motion;
mod palette;
mod pane;
mod prefs;
mod preview;
mod quake;
mod settings;
mod ssh_keychain;
mod store;
mod window_frame;
mod workspace;

use gpui::{
    App, AppContext, Bounds, KeyBinding, Menu, MenuItem, WindowBounds, WindowOptions, actions, px,
    size,
};
use history::History;
use prefs::Prefs;
use rakit_core::{DataDir, keybindings, layout, settings::Settings};
use std::{cell::RefCell, rc::Rc};
use store::LayoutStore;
use workspace::{Sessions, Workspace};

actions!(rakit, [Quit]);

fn main() {
    if let Some(status) = rakit_terminal::ssh::askpass::run() {
        std::process::exit(status);
    }

    // Small local reads happen before the event loop starts.
    let data = match DataDir::from_env() {
        Ok(data) => data,
        Err(error) => {
            eprintln!("RaKit data directory is unavailable: {error}");
            std::process::exit(1);
        }
    };
    let settings = Settings::load(&data);
    let frame_data = data.clone();
    let keys = keybindings::load(&data);
    let (restored, mut notice) = match layout::load(&data) {
        // Saving would drop the SSH mapping while SSH panes are not ported.
        Ok(Some(saved)) if !saved.ssh_hosts.is_empty() => (
            None,
            Some("Saved SSH tabs are kept unchanged until SSH is ported."),
        ),
        Ok(saved) => (saved, None),
        Err(error) => (None, Some(error)),
    };
    let history_data = data.clone();
    let quake_default = !data.is_isolated();
    // RaKit's own profile stays read-only until layout compatibility is verified.
    let store = match notice {
        Some(_) => None,
        None if !data.is_isolated() => None,
        None => LayoutStore::start(data)
            .map_err(|_| notice = Some("Terminal layout will not be saved."))
            .ok(),
    };
    gpui_platform::application()
        .with_assets(icons::Assets)
        .run(move |cx: &mut App| {
            cx.set_reduce_motion(
                objc2_app_kit::NSWorkspace::sharedWorkspace()
                    .accessibilityDisplayShouldReduceMotion(),
            );
            gpui_kit::init(cx);
            pane::bind_composer(cx);
            cx.set_global(Prefs::new(settings));
            cx.set_global(History::default());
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
            cx.on_window_closed(|cx, _| cx.quit()).detach();
            cx.bind_keys(workspace::bindings(&keys, cx).into_iter().chain([
                KeyBinding::new("cmd-q", Quit, None),
                KeyBinding::new(
                    "cmd-enter",
                    git::CommitChanges,
                    Some(git::COMMIT_KEY_CONTEXT),
                ),
            ]));
            cx.set_menus([Menu {
                name: "RaKit Native".into(),
                disabled: false,
                items: vec![MenuItem::action("Quit RaKit Native", Quit)],
            }]);
            let load_frame = {
                let data = frame_data.clone();
                cx.background_spawn(async move { window_frame::load(&data) })
            };
            cx.spawn(async move |cx| {
                let frame = load_frame.await;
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
                            window_bounds: Some(WindowBounds::Windowed(bounds)),
                            window_min_size: Some(window_frame::minimum_size()),
                            display_id,
                            titlebar: Some(gpui::TitlebarOptions {
                                title: Some("RaKit Native".into()),
                                appears_transparent: true,
                                traffic_light_position: Some(gpui::point(px(12.5), px(11.))),
                            }),
                            // Let GPUI hit-test tabs before AppKit can start a window drag.
                            app_owns_titlebar_drag: true,
                            ..Default::default()
                        },
                        move |window, cx| {
                            let frames = window_frame::writer(frame_data, cx);
                            quake::start(quake_default, window, cx);
                            let workspace = cx.new(|cx| {
                                cx.observe_window_bounds(window, move |_, window, cx| {
                                    window_frame::remember(window, &frames, cx);
                                })
                                .detach();
                                Workspace::new(sessions, restored, notice, window, cx)
                            });
                            let weak = workspace.downgrade();
                            window.on_window_should_close(cx, move |window, cx| {
                                let _ = weak
                                    .update(cx, |workspace, cx| workspace.request_quit(window, cx));
                                false
                            });
                            let weak = workspace.downgrade();
                            let handle = window.window_handle();
                            cx.on_action(move |_: &Quit, cx| {
                                let _ = handle.update(cx, |_, window, cx| {
                                    let _ = weak.update(cx, |workspace, cx| {
                                        workspace.request_quit(window, cx)
                                    });
                                });
                            });
                            cx.new(|cx| gpui_kit::base::Root::new(workspace, window, cx))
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
