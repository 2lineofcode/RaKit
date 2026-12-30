use rakit_terminal::{AgentStatus as Status, agent::external};

#[gpui::test]
fn inbox_tracks_live_agents_and_focuses_the_selected_pane(cx: &mut gpui::TestAppContext) {
    use crate::workspace::{
        Sessions, Workspace,
        projects::tests::{setup, split},
    };
    use std::{
        cell::RefCell,
        os::unix::fs::PermissionsExt,
        rc::Rc,
        time::{Duration, Instant},
    };
    let dir = tempfile::tempdir().unwrap();
    let data = rakit_core::DataDir::new(dir.path(), Some(dir.path())).unwrap();
    setup(cx, &data);
    let script = dir.path().join("codex");
    std::fs::write(
        &script,
        "#!/bin/sh\nwhile [ -f \"$0\" ] && [ ! -e \"$1\" ]; do sleep 0.1; done\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    let claude = dir.path().join("claude");
    std::fs::copy(&script, &claude).unwrap();
    let sessions = Rc::new(RefCell::new(Sessions::default()));
    cx.executor().allow_parking();
    let (view, cx) = cx.add_window_view(|window, cx| {
        Workspace::new(
            sessions.clone(),
            data,
            (Some(split()), vec![]),
            Default::default(),
            None,
            window,
            cx,
        )
    });
    let deadline = Instant::now() + Duration::from_secs(15);
    let wait = |cx: &mut gpui::VisualTestContext, n: usize| {
        loop {
            cx.run_until_parked();
            if view.read_with(cx, |ws, cx| {
                ws.views
                    .values()
                    .filter(|v| v.agent_session.is_some())
                    .count()
                    == n
                    && ws.views.values().all(|v| {
                        v.agent_session.is_some() || v.pane.read(cx).broadcast_target().is_some()
                    })
            }) {
                break;
            }
            assert!(Instant::now() < deadline, "expected {n} active agents");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait(cx, 0);
    assert!(cx.debug_bounds("composer-inbox").is_none());
    let id = external::Id {
        agent: "codex",
        pid: 123,
        started: 1,
    };
    let mut external = external::Session::new(id, "Codex");
    external.state.status = Some(Status::Blocked);
    external.source = Some("iTerm2".into());
    external.cwd = Some(dir.path().to_str().unwrap().to_owned());
    view.update(cx, |ws, cx| {
        ws.set_external_sessions(vec![external.clone()], cx)
    });
    cx.run_until_parked();
    view.read_with(cx, |ws, cx| {
        assert!(
            ws.views
                .values()
                .all(|v| v.pane.read(cx).inbox_waiting == Some(1))
        );
    });
    let button = cx.debug_bounds("composer-inbox").unwrap();
    cx.simulate_click(button.center(), Default::default());
    cx.run_until_parked();
    let popup = cx.debug_bounds("palette-dialog").unwrap();
    assert_eq!(popup.size.width, gpui::px(340.));
    let footer = cx.debug_bounds("palette-footer").unwrap();
    assert!(footer.size.height < gpui::px(50.), "single row: {footer:?}");
    assert!(popup.bottom() <= button.top(), "{popup:?} above {button:?}");
    assert!(
        (popup.right() - button.right()).abs() <= gpui::px(2.),
        "{popup:?} aligned with {button:?}"
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    view.update(cx, |ws, cx| {
        assert!(ws.palette.is_none());
        ws.set_external_sessions(Vec::new(), cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("composer-inbox").is_none());
    let ids = view.read_with(cx, |ws, _| ws.tabs[0].layout.panes());
    for (i, id) in ids.iter().enumerate() {
        let script = [&script, &claude][i];
        let command = format!("{} {}/stop{i}", script.display(), dir.path().display());
        view.update_in(cx, |ws, window, cx| {
            ws.views[id].pane.update(cx, |pane, cx| {
                assert!(pane.broadcast_once(
                    &command,
                    pane.broadcast_target().unwrap(),
                    false,
                    window,
                    cx
                ));
            });
        });
        wait(cx, i + 1);
        view.read_with(cx, |ws, _| assert_eq!(ws.inbox_waiting(), Some(0)));
    }
    view.update_in(cx, |ws, window, cx| {
        ws.focus_agent(ids[1], window, cx);
        ws.open_palette("Agent Inbox", window, cx)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |ws, _| assert!(ws.palette.is_some()));
    view.update(cx, |ws, cx| ws.set_external_sessions(vec![external], cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |ws, _| {
        assert!(ws.palette.is_none());
        assert_eq!(ws.tabs[0].active, ids[1]);
    });
    view.update_in(cx, |ws, window, cx| {
        ws.open_palette("agents: iterm", window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.update(cx, |ws, cx| {
        assert!(ws.palette.is_none());
        ws.set_external_sessions(Vec::new(), cx);
    });
    // Agent Inbox resolves actual running sessions, not arbitrary pane IDs.
    for (name, destination) in [("codex", ids[0]), ("claude", ids[1])] {
        view.update_in(cx, |ws, window, cx| {
            ws.open_palette(&format!("agents: {name}"), window, cx)
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.read_with(cx, |ws, _| {
            assert!(ws.palette.is_none());
            assert_eq!(ws.tabs[ws.active_tab].active, destination);
        });
    }
    std::fs::write(dir.path().join("stop0"), "").unwrap();
    wait(cx, 1);
    view.update_in(cx, |ws, window, cx| {
        // A click dispatched before the previous entry disappeared can arrive after exit.
        ws.run_choice(
            crate::palette::Choice::Agent(crate::palette::AgentTarget::Pane(ids[0])),
            window,
            cx,
        );
        assert_eq!(ws.tabs[0].active, ids[1]);
        ws.close(&ids[1..], false, window, cx);
    });
    cx.update(|_, cx| sessions.borrow_mut().shutdown(cx).detach());
}
