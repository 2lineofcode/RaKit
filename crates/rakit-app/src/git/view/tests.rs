use super::{changes_width, pane_width, px};
use crate::{
    git::{GitPanel, Loaded, SessionTarget},
    prefs::Prefs,
};
use gpui::{Modifiers, TestAppContext, size};
use rakit_terminal::git::Change;

#[gpui::test]
fn worktree_manager_opens_existing_checkout_without_an_agent(cx: &mut TestAppContext) {
    use std::sync::atomic::AtomicBool;
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("project");
    std::fs::create_dir(&repo).unwrap();
    let cwd = repo.to_str().unwrap();
    for args in [
        vec!["init", "-q"],
        vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "test",
        ],
    ] {
        assert!(
            rakit_terminal::git::command(cwd)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    let path = rakit_terminal::git::branches::agent_worktree(cwd, "task", &AtomicBool::new(false))
        .unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let mut panel = GitPanel::new(window, cx);
        panel.target = SessionTarget::Local(Some((cwd.to_owned(), 1)));
        panel.focus.focus(window, cx);
        panel
    });
    let opened = std::rc::Rc::new(std::cell::Cell::new(false));
    let observed = opened.clone();
    panel.update(cx, |_, cx| {
        cx.subscribe(&cx.entity(), move |_, _, event: &crate::git::Event, _| {
            if let crate::git::Event::Worktree(folder, None) = event {
                assert_eq!(folder, &path);
                observed.set(true);
            }
        })
        .detach();
    });
    cx.run_until_parked();
    cx.simulate_resize(size(px(640.), px(420.)));
    cx.run_until_parked();
    let button = cx.debug_bounds("worktree-manager").unwrap();
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| {
        assert!(
            matches!(&panel.ask, Some((super::Ask::Worktrees(rows), _)) if rows.len() == 2),
            "{:?}",
            panel.error
        );
    });
    assert!(cx.debug_bounds("remove-worktree-0").is_none());
    let remove = cx.debug_bounds("remove-worktree-1").unwrap();
    let open = cx.debug_bounds("open-worktree-1").unwrap();
    assert!(open.right() + px(6.) <= remove.left() && remove.right() <= px(640.));
    cx.simulate_click(remove.center(), Modifiers::default());
    cx.run_until_parked();
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    let refresh = cx.debug_bounds("refresh-worktrees").unwrap();
    cx.simulate_click(refresh.center(), Modifiers::default());
    cx.run_until_parked();
    let open = cx.debug_bounds("open-worktree-1").unwrap();
    cx.simulate_click(open.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(opened.get());
}

#[gpui::test]
fn worktree_shortcut_asks_for_branch_then_agent(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let mut panel = GitPanel::new(window, cx);
        panel.target = SessionTarget::Local(Some(("/tmp".into(), 1)));
        panel.focus.focus(window, cx);
        panel
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("w");
    cx.run_until_parked();
    panel.read_with(cx, |panel, _| {
        assert!(matches!(panel.ask, Some((super::Ask::Worktree, _))))
    });
    cx.simulate_input("task-a");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    panel.read_with(cx, |panel, cx| {
        assert!(matches!(&panel.ask, Some((super::Ask::LaunchAgent(name), _)) if name == "task-a"));
        assert_eq!(panel.answer.read(cx).value(), "codex");
    });
}

#[gpui::test]
fn diff_scrolls_code_without_wrapping(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let mut panel = GitPanel::new(window, cx);
        panel.target = SessionTarget::Local(Some(("/tmp".into(), 1)));
        panel.data = Some(Loaded::Changes(vec![]));
        panel.show_diff(
            &format!("@@ -1 +1 @@\n-short\n+{}\n", "café_".repeat(30)),
            cx,
        );
        panel
    });
    cx.simulate_resize(size(px(810.), px(540.)));
    cx.run_until_parked();
    let selectors = ["diff-old", "diff-new"];
    let before = selectors.map(|s| cx.debug_bounds(s).unwrap());
    let scroll = |dx| gpui::ScrollEvent {
        position: before[1].origin + gpui::point(px(4.), px(4.)),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(dx), px(0.))),
        ..Default::default()
    };
    cx.simulate_event(scroll(-80.));
    cx.run_until_parked();
    assert_eq!(panel.update(cx, |p, _| p.diff_x), px(80.));
    for (selector, before) in selectors.into_iter().zip(before) {
        let after = cx.debug_bounds(selector).unwrap();
        assert_eq!(after.left(), before.left() - px(80.));
        assert_eq!(after.top(), before.top());
    }
    cx.simulate_event(scroll(100.));
    cx.run_until_parked();
    assert_eq!(panel.update(cx, |p, _| p.diff_x), px(0.));
}

#[gpui::test]
fn changes_reclaim_action_space_until_hover(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    let (panel, cx) = cx.add_window_view(|window, cx| {
        let mut panel = GitPanel::new(window, cx);
        panel.target = SessionTarget::Local(Some(("/tmp".into(), 1)));
        panel.data = Some(Loaded::Changes(
            [
                "crates/rakit-app/src/preview/group.rs",
                "crates/rakit-app/src/workspace/panes.rs",
                "crates/rakit-core/lib.rs",
            ]
            .into_iter()
            .map(|path| Change {
                path: path.into(),
                group: "modified".into(),
                status: "M".into(),
                original: None,
            })
            .collect(),
        ));
        panel
    });
    cx.simulate_resize(size(px(810.), px(540.)));
    cx.run_until_parked();
    let name = cx.debug_bounds("change-name-4").unwrap();
    assert!(name.size.width >= px(140.), "{name:?}");
    cx.simulate_mouse_move(name.center(), None, Modifiers::default());
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let hovered = cx.debug_bounds("change-name-4").unwrap();
    assert!(
        hovered.size.width <= name.size.width - px(40.) && hovered.size.width >= px(90.),
        "{hovered:?}"
    );
    cx.simulate_mouse_move(gpui::point(px(500.), px(310.)), None, Modifiers::default());
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("change-name-4").unwrap().size.width,
        name.size.width
    );
    panel.update(cx, |panel, cx| {
        panel.widths[panel.tab.index()] = Some(px(200.));
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("change-name-4").unwrap().size.width < name.size.width);
    let position = cx.debug_bounds("git-divider-false").unwrap().center();
    cx.simulate_event(gpui::MouseDownEvent {
        position,
        button: gpui::MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position,
        button: gpui::MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("change-name-4").unwrap().size.width,
        name.size.width
    );
}

#[gpui::test]
fn closing_waits_for_the_dialog_to_leave(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
    });
    let (panel, cx) = cx.add_window_view(GitPanel::new);
    let closed = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = closed.clone();
    cx.update(|_, cx| {
        cx.subscribe(&panel, move |_, event, _| {
            if matches!(event, crate::git::Event::Close) {
                seen.set(seen.get() + 1);
            }
        })
        .detach();
    });
    panel.update(cx, |panel, cx| {
        panel.close(cx);
        panel.close(cx);
    });
    cx.run_until_parked();
    assert_eq!(closed.get(), 0);
    cx.executor().advance_clock(super::LEAVE);
    cx.run_until_parked();
    assert_eq!(closed.get(), 1);
}

#[test]
fn changes_leave_room_for_the_diff() {
    assert_eq!(changes_width(px(715.)), px(260.));
    assert!(changes_width(px(500.)) <= px(231.));
    assert_eq!(changes_width(px(1600.)), px(340.));
}

#[test]
fn branch_columns_leave_room_for_details() {
    let dialog = px(600.);
    let catalog = pane_width(Some(px(900.)), dialog, px(365.));
    let remaining = dialog - catalog - px(5.);
    let history = pane_width(Some(px(900.)), remaining, px(200.));

    assert!(catalog >= px(160.));
    assert!(history >= px(160.));
    assert!(remaining - history - px(5.) >= px(200.));
    assert_eq!(pane_width(None, px(1_000.), px(200.)), px(280.));
}
