//! Recent projects through the start screen and the Command Palette.

use super::test_support;
use rakit_core::projects;

#[gpui::test]
fn projects_are_recorded_shown_opened_pinned_and_removed_without_running_anything(
    cx: &mut gpui::TestAppContext,
) {
    let (harness, view, cx) = test_support::open(cx);
    let repo = harness.root.path().join("api");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    let repo = repo.canonicalize().unwrap();
    test_support::idle(&view, cx);
    let pane = view.read_with(cx, |ws, _| ws.active_panes()[0].clone());
    cx.update(|window, cx| {
        pane.update(cx, |pane, cx| {
            pane.change_directory(repo.to_str().unwrap(), window, cx)
        })
    });
    test_support::wait(cx, |cx| {
        cx.update(|_, cx| crate::recent::list(cx).iter().any(|p| p.path == repo))
    });
    let stored = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        crate::settings_writer::flush_blocking();
        projects::load(&harness.data).unwrap()
    };
    let project = stored(cx).remove(0);
    assert_eq!(project.path, repo);
    assert_eq!(project.branch.as_deref(), Some("main"));

    // The start screen of an empty terminal lists it and opens it in a tab.
    cx.simulate_keystrokes("cmd-t");
    cx.run_until_parked();
    test_support::wait(cx, |cx| cx.debug_bounds("start-project-0").is_some());
    let tabs = |cx: &mut gpui::VisualTestContext| view.read_with(cx, |ws, _| ws.tabs.len());
    let before = tabs(cx);
    let row = cx.debug_bounds("start-project-0").unwrap();
    cx.simulate_click(row.center(), Default::default());
    test_support::wait(cx, |cx| tabs(cx) == before + 1);
    test_support::idle(&view, cx);
    view.read_with(cx, |ws, cx| {
        let pane = ws.active_panes()[0].read(cx);
        assert_eq!(pane.shell_context().cwd.as_deref(), repo.to_str());
        assert!(pane.last_command().is_none(), "nothing is run");
    });

    // The palette pins and removes; the folder stays.
    let run_action = |keys: &str, cx: &mut gpui::VisualTestContext| {
        cx.update(|window, cx| {
            view.update(cx, |ws, cx| {
                ws.open_project_actions(repo.clone(), window, cx)
            })
        });
        cx.run_until_parked();
        cx.simulate_keystrokes(keys);
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
    };
    run_action("down enter", cx);
    assert!(stored(cx)[0].pinned);
    run_action("down down enter", cx);
    assert!(stored(cx).is_empty());
    assert!(repo.is_dir());
    // A removed project is not brought back by commands run inside it.
    cx.update(|window, cx| {
        view.update(cx, |ws, cx| {
            let pane = ws.active_panes()[0].clone();
            pane.update(cx, |pane, cx| {
                let target = pane.broadcast_target().unwrap();
                assert!(pane.broadcast_once("true", target, false, window, cx));
            });
        })
    });
    test_support::idle(&view, cx);
    assert!(stored(cx).is_empty());
    harness.close(cx);
}

#[gpui::test]
fn a_missing_folder_offers_to_be_located_or_forgotten(cx: &mut gpui::TestAppContext) {
    let (harness, view, cx) = test_support::open(cx);
    let gone = harness.root.path().join("gone");
    let data = harness.data.clone();
    let path = gone.clone();
    cx.update(|_, cx| {
        crate::recent::change(
            &data,
            move |list| projects::visit(list, path, None, None, 1),
            cx,
        );
        crate::recent::check(cx);
    });
    test_support::wait(cx, |cx| {
        cx.update(|_, cx| crate::recent::is_missing(&gone, cx))
    });
    let tabs = view.read_with(cx, |ws, _| ws.tabs.len());
    cx.update(|window, cx| {
        view.update(cx, |ws, cx| {
            ws.open_project_folder(gone.clone(), window, cx)
        })
    });
    test_support::wait(cx, |cx| cx.debug_bounds("project-action-0").is_some());
    assert_eq!(view.read_with(cx, |ws, _| ws.tabs.len()), tabs);
    // Locate, pin, remove: the last one forgets it.
    cx.simulate_keystrokes("down down enter");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| crate::recent::list(cx).iter().all(|p| p.path != gone)));
    harness.close(cx);
}
