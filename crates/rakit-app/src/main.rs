mod explorer;
mod pane;
mod workspace;

use gpui::{
    App, AppContext, Bounds, KeyBinding, Menu, MenuItem, WindowBounds, WindowOptions, actions, px,
    size,
};
use std::{cell::RefCell, rc::Rc};
use workspace::{Sessions, Workspace};

actions!(rakit, [Quit]);

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        gpui_kit::init(cx);
        let sessions = Rc::new(RefCell::new(Sessions::default()));
        {
            let sessions = sessions.clone();
            cx.on_app_quit(move |cx| sessions.borrow_mut().shutdown(cx))
                .detach();
        }
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.bind_keys(
            workspace::bindings()
                .into_iter()
                .chain([KeyBinding::new("cmd-q", Quit, None)]),
        );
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
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    move |window, cx| {
                        let workspace = cx.new(|cx| Workspace::new(sessions, window, cx));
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
