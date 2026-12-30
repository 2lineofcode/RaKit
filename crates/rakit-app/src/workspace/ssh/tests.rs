use super::{DataDir, Host, Page, Prefs, Tab, Workspace};
use crate::{history::History, workspace::Sessions};
use gpui::{TestAppContext, VisualTestContext, px, size};
use rakit_core::settings::Settings;
use std::{cell::RefCell, rc::Rc, time::Duration};

fn settle(cx: &mut VisualTestContext) {
    cx.executor().advance_clock(Duration::from_millis(50));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn startup_opens_the_saved_page_and_tab(cx: &mut TestAppContext) {
    use crate::workspace::state::{self, State};
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    state::save(
        &data,
        &State {
            page: state::Page::Ssh,
            ssh_tab: 2,
            explorer: true,
            ..State::default()
        },
    )
    .unwrap();
    let saved = state::load(&data);
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Settings::default()));
        cx.set_global(History::default());
    });
    cx.executor().allow_parking();
    let (view, cx) = cx.add_window_view(|window, cx| {
        Workspace::new(
            Rc::new(RefCell::new(Sessions::default())),
            data,
            (None, Vec::new()),
            saved,
            None,
            window,
            cx,
        )
    });
    settle(cx);
    view.read_with(cx, |view, cx| {
        assert!(matches!(view.page, Page::Ssh(_)));
        assert!(view.explorer_visible);
        assert!(view.ssh.as_ref().unwrap().read(cx).tab == Tab::Tunnels);
    });
}

#[gpui::test]
fn ssh_workspace_shortcut_and_tab_navigation(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    let keys = rakit_core::keybindings::load(&data);
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::pane::bind_composer(cx);
        crate::notes::bind(cx);
        cx.set_global(Prefs::new(Settings::default()));
        cx.set_global(History::default());
        cx.bind_keys(crate::workspace::bindings(&keys, cx));
    });
    let sessions = Rc::new(RefCell::new(Sessions::default()));
    cx.executor().allow_parking();
    let (view, cx) = cx.add_window_view(|window, cx| {
        Workspace::new(
            sessions.clone(),
            data,
            (None, Vec::new()),
            Default::default(),
            None,
            window,
            cx,
        )
    });
    settle(cx);
    cx.simulate_keystrokes("alt-3");
    settle(cx);
    let vault = view.read_with(cx, |view, _| {
        assert!(matches!(view.page, Page::Ssh(_)));
        view.ssh.clone().unwrap()
    });
    assert!(vault.read_with(cx, |vault, _| vault.ready));
    std::fs::create_dir(root.path().join(".ssh")).unwrap();
    std::fs::write(
        root.path().join(".ssh/config"),
        "Host demo DEMO *.test\n  ProxyJump example.test\n",
    )
    .unwrap();
    for answer in ["Cancel", "Import"] {
        vault.update_in(cx, |vault, window, cx| {
            vault.import_config(Some(root.path().to_owned()), window, cx)
        });
        settle(cx);
        let (_, detail) = cx.pending_prompt().unwrap();
        assert!(detail.contains("proxyjump") && !detail.contains("example.test"));
        cx.simulate_prompt_answer(answer);
        settle(cx);
        vault.read_with(cx, |vault, _| {
            let hosts = rakit_core::ssh::hosts(&vault.data).unwrap();
            assert_eq!(hosts.len(), usize::from(answer == "Import"));
            assert_eq!(hosts.len(), vault.hosts.len());
        });
    }
    cx.simulate_resize(size(px(980.), px(640.)));
    cx.update(|window, cx| {
        vault.update(cx, |vault, cx| {
            vault.set_hosts(
                (1..=500)
                    .map(|id| Host {
                        id,
                        label: format!("Host {id}"),
                        address: "localhost".into(),
                        ..Host::default()
                    })
                    .collect(),
                cx,
            );
            vault.focus_row(0, window, cx);
        });
    });
    settle(cx);
    let bounds = ["ssh-host-1", "ssh-host-2", "ssh-host-3", "ssh-host-4"]
        .map(|id| cx.debug_bounds(id).unwrap());
    assert!(bounds[1].left() > bounds[0].left());
    assert!(bounds[2].right() > px(900.));
    assert_eq!(bounds[0].size.width, bounds[3].size.width);
    assert_eq!(bounds[0].top(), bounds[2].top());
    assert!(bounds[3].top() > bounds[0].top());
    cx.simulate_keystrokes("right down");
    settle(cx);
    assert_eq!(vault.read_with(cx, |vault, _| vault.current), Some(5));
    assert!(cx.debug_bounds("ssh-host-500").is_none());
    cx.simulate_keystrokes("end");
    settle(cx);
    assert!(cx.debug_bounds("ssh-host-500").is_some());
    cx.simulate_keystrokes("home");
    settle(cx);
    cx.simulate_resize(size(px(490.), px(640.)));
    settle(cx);
    let first = cx.debug_bounds("ssh-host-1").unwrap();
    let second = cx.debug_bounds("ssh-host-2").unwrap();
    assert!(first.left() == second.left() && first.top() < second.top());
    cx.update(|window, cx| {
        vault.update(cx, |vault, cx| {
            vault.tab_focus[0].focus(window, cx);
        });
    });
    cx.simulate_keystrokes("right");
    settle(cx);
    assert!(vault.read_with(cx, |vault, _| vault.tab == Tab::Sftp));
    cx.simulate_keystrokes("right");
    settle(cx);
    assert!(vault.read_with(cx, |vault, _| vault.tab == Tab::Tunnels));
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(view.read_with(cx, |view, _| !matches!(view.page, Page::Ssh(_))));
    cx.simulate_keystrokes("alt-3");
    settle(cx);
    assert!(view.read_with(cx, |view, _| matches!(view.page, Page::Ssh(_))));
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.request_quit(window, cx));
    });
    settle(cx);
    assert!(sessions.borrow().shutting_down);
    assert!(sessions.borrow().active.is_empty());
}

#[gpui::test]
fn close_shortcuts_leave_the_terminal_under_a_page_alone(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    let keys = rakit_core::keybindings::load(&data);
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::pane::bind_composer(cx);
        crate::notes::bind(cx);
        cx.set_global(Prefs::new(Settings::default()));
        cx.set_global(History::default());
        cx.bind_keys(crate::workspace::bindings(&keys, cx));
    });
    let sessions = Rc::new(RefCell::new(Sessions::default()));
    cx.executor().allow_parking();
    let (view, cx) = cx.add_window_view(|window, cx| {
        Workspace::new(
            sessions.clone(),
            data,
            (None, Vec::new()),
            Default::default(),
            None,
            window,
            cx,
        )
    });
    settle(cx);
    cx.simulate_keystrokes("ctrl-r");
    settle(cx);
    cx.simulate_keystrokes("alt-s");
    settle(cx);
    assert!(!view.read_with(cx, |ws, _| ws.page == Page::Monitor));
    cx.simulate_keystrokes("escape");
    settle(cx);
    for key in ["alt-a", "alt-s"] {
        for visible in [true, false] {
            cx.simulate_keystrokes(key);
            settle(cx);
            view.read_with(cx, |ws, _| {
                assert_eq!(ws.dashboard.is_some(), visible && key == "alt-a");
                assert_eq!(ws.page == Page::Monitor, visible && key == "alt-s");
            });
        }
    }
    // ⌘W closes Notes and Network Tools. ⇧⌘W is bound to the terminal only.
    // Neither may close the tab underneath.
    for open in ["alt-2", "alt-1"] {
        cx.simulate_keystrokes(open);
        settle(cx);
        assert!(view.read_with(cx, |view, _| view.page == Page::Notes
            || view.page == Page::Network));
        cx.simulate_keystrokes("cmd-shift-w");
        settle(cx);
        assert_eq!(view.read_with(cx, |view, _| view.tabs.len()), 1, "{open}");
        cx.simulate_keystrokes("cmd-w");
        settle(cx);
        view.read_with(cx, |view, _| {
            assert!(
                view.page != Page::Notes && view.page != Page::Network,
                "{open}"
            );
            assert_eq!(view.tabs.len(), 1);
        });
    }
    cx.update(|window, cx| {
        view.update(cx, |view, cx| view.request_quit(window, cx));
    });
    settle(cx);
}
