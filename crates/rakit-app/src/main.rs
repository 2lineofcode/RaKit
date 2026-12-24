mod background;
mod explorer;
mod git;
mod history;
mod icons;
mod palette;
mod pane;
mod prefs;
mod preview;
mod quake;
mod settings;
mod store;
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
    // Small local reads happen before the event loop starts.
    let data = match DataDir::from_env() {
        Ok(data) => data,
        Err(error) => {
            eprintln!("RaKit data directory is unavailable: {error}");
            std::process::exit(1);
        }
    };
    let settings = Settings::load(&data);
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
            gpui_kit::init(cx);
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
            cx.on_action(|_: &Quit, cx| cx.quit());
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
            let bounds = Bounds::centered(None, size(px(1040.), px(738.)), cx);
            cx.spawn(async move |cx| {
                if cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(bounds)),
                            titlebar: Some(gpui::TitlebarOptions {
                                title: Some("RaKit Native".into()),
                                appears_transparent: true,
                                traffic_light_position: Some(gpui::point(px(14.), px(13.))),
                            }),
                            ..Default::default()
                        },
                        move |window, cx| {
                            quake::start(quake_default, window, cx);
                            let workspace =
                                cx.new(|cx| Workspace::new(sessions, restored, notice, window, cx));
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
