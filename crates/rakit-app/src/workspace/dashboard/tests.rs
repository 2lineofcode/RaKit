use super::{Session, Snapshot, filters::STATES};
use rakit_terminal::{AgentStatus as Status, ShellContext, git};
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn dashboard_tracks_only_live_sessions_and_filters() {
    let mut shell = ShellContext::default();
    shell.cwd = Some("/Work/RaKit/src".into());
    let mut slot = None;
    assert!(Session::observe(&mut slot, Some("Codex"), &shell));
    let first = slot.as_ref().unwrap();
    let start = first.since;
    assert!(first.matches("cod", 6, None, None, None));
    assert!(!first.matches("", 1, None, None, None));
    shell.agent.status = Some(Status::Blocked);
    assert!(Session::observe(&mut slot, Some("Codex"), &shell));
    let s = slot.as_ref().unwrap();
    assert_eq!(s.since, start);
    assert!(s.matches(
        "rakit",
        2,
        Some("Codex"),
        Some("/Work/RaKit"),
        Some("/Work/RaKit")
    ));
    assert!(!s.matches("", 0, Some("OpenCode"), None, None));
    assert!(!s.matches("", 0, None, Some("/other"), Some("/Work/RaKit")));
    assert!(!Session::observe(&mut slot, Some("Codex"), &shell));
    for (i, (status, _)) in STATES.iter().enumerate() {
        shell.agent.status = *status;
        Session::observe(&mut slot, Some("Codex"), &shell);
        assert!(slot.as_ref().unwrap().matches("", i + 1, None, None, None));
    }
    assert!(Session::observe(&mut slot, None, &shell));
    assert!(slot.is_none());
}

#[test]
fn dashboard_shares_one_snapshot_across_nested_directories() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let nested = root.join("nested");
    std::fs::create_dir(&nested).unwrap();
    assert!(
        git::command(root.to_str().unwrap())
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(nested.join("test"), "test").unwrap();
    let paths = [root, nested].map(|p| p.to_str().unwrap().to_owned());
    let snapshot = Snapshot::read(paths.clone().into(), &AtomicBool::new(false));
    assert_eq!(snapshot.roots[&paths[1]], paths[0]);
    assert_eq!(snapshot.summaries.len(), 1);
    assert_eq!(snapshot.summaries[&paths[0]].as_ref().unwrap().files, 1);
    assert!(
        Snapshot::read(paths.into(), &AtomicBool::new(true))
            .roots
            .is_empty()
    );
}

#[gpui::test]
fn dashboard_panes_and_cleanup(cx: &mut gpui::TestAppContext) {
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
    view.update_in(cx, |ws, window, cx| {
        ws.open_palette("Agent Dashboard", window, cx)
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let ids = view.read_with(cx, |ws, _| {
        assert!(ws.dashboard.is_some());
        ws.tabs[0].layout.panes()
    });
    cx.run_until_parked();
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
    }
    let (stop, search) = view.read_with(cx, |ws, cx| {
        let d = ws.dashboard.as_ref().unwrap();
        assert_eq!(d.filters[0].read(cx).items.len(), 3);
        (d.stop.clone(), d.search.downgrade())
    });
    let second = cx.debug_bounds("dashboard-0-1").unwrap();
    cx.simulate_click(second.center(), Default::default());
    cx.run_until_parked();
    view.read_with(cx, |ws, _| {
        assert_eq!(ws.tabs[0].active, ids[1]);
        assert!(ws.dashboard.is_none());
    });
    cx.run_until_parked();
    assert!(stop.load(Ordering::Acquire));
    assert!(search.upgrade().is_none());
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
    for _ in 0..5 {
        let refs = view.update_in(cx, |ws, window, cx| {
            ws.open_dashboard(window, cx);
            let d = ws.dashboard.as_ref().unwrap();
            (
                d.search.downgrade(),
                d.filters[0].downgrade(),
                d.stop.clone(),
            )
        });
        cx.run_until_parked();
        view.update_in(cx, |ws, window, cx| {
            ws.switch_page(super::Page::Terminal, window, cx)
        });
        cx.run_until_parked();
        assert!(refs.0.upgrade().is_none() && refs.1.upgrade().is_none());
        assert!(refs.2.load(Ordering::Acquire));
    }
    view.update_in(cx, |ws, window, cx| ws.open_dashboard(window, cx));
    view.update(cx, |ws, cx| {
        let d = ws.dashboard.as_ref().unwrap();
        d.filters[0].update(cx, |filter, _| {
            filter.selected = filter
                .items
                .iter()
                .position(|name| name == "Codex")
                .unwrap();
        });
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("dashboard-0-0").is_some());
    assert!(cx.debug_bounds("dashboard-0-1").is_none());
    std::fs::write(dir.path().join("stop0"), "").unwrap();
    wait(cx, 1);
    view.update_in(cx, |ws, window, cx| {
        // A click dispatched before the previous frame disappeared can arrive after exit.
        ws.run_choice(crate::palette::Choice::AgentPane(ids[0]), window, cx);
        let d = ws.dashboard.as_ref().unwrap();
        assert_eq!(d.filters[0].read(cx).selected, 0);
        assert_eq!(ws.tabs[0].active, ids[1]);
    });
    assert!(cx.debug_bounds("dashboard-0-0").is_none());
    let remaining = cx.debug_bounds("dashboard-0-1").unwrap();
    cx.simulate_click(remaining.center(), Default::default());
    cx.run_until_parked();
    view.update_in(cx, |ws, window, cx| {
        assert_eq!(ws.page, super::Page::Terminal);
        assert_eq!(ws.tabs[0].active, ids[1]);
        ws.open_dashboard(window, cx);
        ws.close(&ids[1..], false, window, cx);
        let d = ws.dashboard.as_ref().unwrap();
        assert!(d.paths.is_empty() && d.job.is_none());
        assert_eq!(d.filters[0].read(cx).items.len(), 1);
        ws.switch_page(super::Page::Terminal, window, cx);
    });
    cx.update(|_, cx| sessions.borrow_mut().shutdown(cx).detach());
}
