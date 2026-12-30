use super::{Anchor, Prefs, Side};
use crate::preview::PreviewGroup;
use crate::{
    history::History,
    workspace::{Sessions, Workspace},
};
use gpui::{
    AppContext, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext, point,
    px, size,
};
use std::{cell::RefCell, rc::Rc};

fn settle(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn drag(cx: &mut VisualTestContext, from: Point<Pixels>, to: Point<Pixels>, cancel: bool) {
    let button = MouseButton::Left;
    cx.simulate_mouse_move(from, None, Modifiers::default());
    cx.simulate_mouse_down(from, button, Modifiers::default());
    for step in 1..=5 {
        cx.simulate_mouse_move(
            from + (to - from) * (step as f32 / 5.),
            button,
            Modifiers::default(),
        );
        settle(cx);
    }
    if cancel {
        cx.simulate_keystrokes("escape");
    }
    cx.simulate_mouse_up(to, button, Modifiers::default());
    settle(cx);
}

#[gpui::test]
fn drag_split_move_cancel_merge_and_restore(cx: &mut TestAppContext) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let data = rakit_core::DataDir::new(&root, Some(&root)).unwrap();
    let paths = ["first.txt", "second.txt"].map(|name| {
        let p = root.join(name);
        std::fs::write(&p, name).unwrap();
        p.to_str().unwrap().to_owned()
    });
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(Prefs::new(Default::default()));
        cx.set_global(History::default());
    });
    cx.executor().allow_parking();
    let sessions = Rc::new(RefCell::new(Sessions::default()));
    let (workspace, cx) = cx.add_window_view(|window, cx| {
        Workspace::new(
            sessions.clone(),
            data.clone(),
            (None, vec![]),
            Default::default(),
            None,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1250.), px(700.)));
    settle(cx);
    cx.update(|window, cx| {
        workspace.update(cx, |ws, cx| ws.split(super::Axis::Horizontal, window, cx))
    });
    settle(cx);
    let group = workspace.read_with(cx, |ws, cx| ws.explorer.read(cx).preview.clone());
    let explorer = workspace.read_with(cx, |ws, _| ws.explorer.clone());
    cx.update(|window, cx| {
        explorer.update(cx, |e, cx| {
            e.set_root(Some(root.to_str().unwrap().into()), window, cx);
            for path in &paths {
                e.open_file(path.clone(), window, cx);
            }
        })
    });
    settle(cx);
    for expanded in [true, false] {
        let position = cx.debug_bounds("preview-grip").unwrap().center();
        cx.simulate_event(gpui::MouseDownEvent {
            position,
            button: MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position,
            button: MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        settle(cx);
        assert_eq!(group.read_with(cx, |g, cx| g.covers_terminal(cx)), expanded);
    }
    let card = cx.debug_bounds("dock-File(0)").unwrap();
    let handle = point(card.left() - px(3.), card.center().y);
    drag(cx, handle, handle + point(px(-60.), px(0.)), false);
    assert!(cx.debug_bounds("dock-File(0)").unwrap().size.width > card.size.width + px(40.));
    cx.simulate_click(card.center(), Modifiers::default());
    settle(cx);
    cx.simulate_input("unsaved edit");
    settle(cx);
    assert!(group.read_with(cx, |g, cx| g.has_drafts(cx)));
    let first = cx.debug_bounds("preview-tab-0").unwrap().center();
    let second = cx.debug_bounds("preview-tab-1").unwrap().center();
    drag(cx, first, second, false);
    assert_eq!(
        group.read_with(cx, |g, cx| g.saved_view(cx).unwrap().files[0].1.clone()),
        paths[1]
    );
    let first = cx.debug_bounds("preview-tab-0").unwrap().center();
    let card = cx.debug_bounds("dock-File(0)").unwrap();
    let bottom = point(card.center().x, card.bottom() - px(50.));
    drag(cx, first, bottom, false);
    group.read_with(cx, |g, _| assert_eq!(g.slots.len(), 2));
    let small = cx.debug_bounds("dock-File(1)").unwrap();
    assert!(small.top() > card.center().y);
    let handle = point(small.center().x, small.top() - px(3.));
    drag(cx, handle, handle + point(px(0.), px(-45.)), false);
    assert!(cx.debug_bounds("dock-File(1)").unwrap().size.height > small.size.height + px(30.));
    let saved = group.read_with(cx, |g, cx| g.saved_view(cx).unwrap());
    assert_eq!(saved.peers[0].dock.side, Side::Down);
    assert!(
        !serde_json::to_string(&saved)
            .unwrap()
            .contains("unsaved edit")
    );
    assert!(group.read_with(cx, |g, cx| g.has_edits_under(None, &paths[1], cx)));
    let snapshot = crate::workspace::state::State {
        previews: [(1, saved.clone())].into(),
        ..Default::default()
    };
    crate::workspace::state::save(&data, &snapshot).unwrap();
    let loaded = crate::workspace::state::load(&data)
        .previews
        .remove(&1)
        .unwrap();
    cx.update(|window, cx| {
        let restored = cx.new(PreviewGroup::new);
        restored.update(cx, |g, cx| g.restore_view(loaded, window, cx));
        assert_eq!(restored.read(cx).saved_view(cx), Some(saved.clone()));
    });
    let area = cx.debug_bounds("dock-Root").unwrap();
    let left = point(area.left() + px(8.), area.center().y);
    let grip = cx.debug_bounds("preview-grip").unwrap().center();
    drag(cx, grip, left, true);
    let after_cancel = group.read_with(cx, |g, cx| g.saved_view(cx).unwrap());
    assert_eq!(after_cancel.dock.at, saved.dock.at);
    assert_eq!(after_cancel.peers[0].dock.at, saved.peers[0].dock.at);
    let grip = cx.debug_bounds("preview-grip").unwrap().center();
    drag(cx, grip, left, false);
    group.read_with(cx, |g, _| {
        assert!(
            g.slots
                .iter()
                .any(|s| s.dock.at == Anchor::Root && s.dock.side == Side::Left)
        )
    });
    let tab = cx.debug_bounds("preview-tab-0").unwrap().center();
    let target = if cx.debug_bounds("dock-File(0)").unwrap().contains(&tab) {
        "dock-File(1)"
    } else {
        "dock-File(0)"
    };
    let to = cx.debug_bounds(target).unwrap().center();
    drag(cx, tab, to, false);
    group.read_with(cx, |g, cx| {
        assert_eq!(g.slots.len(), 1);
        assert!(g.has_edits_under(None, &paths[1], cx));
        assert_eq!(g.saved_view(cx).unwrap().files.len(), 2);
    });
    let grip = cx.debug_bounds("preview-grip").unwrap().center();
    let terminal = workspace.read_with(cx, |ws, _| ws.views[&ws.tabs[0].layout.panes()[0]].id);
    let rect = cx
        .debug_bounds(format!("dock-Terminal({terminal})").leak())
        .unwrap();
    let between = point(rect.right() - px(30.), rect.center().y);
    drag(cx, grip, between, false);
    group.read_with(cx, |g, _| {
        assert_eq!(g.slots[0].dock.at, Anchor::Terminal(terminal));
        assert_eq!(g.slots[0].dock.side, Side::Right);
    });
    cx.update(|window, cx| {
        group.update(cx, |g, cx| {
            g.open(root.to_str().unwrap().into(), paths[1].clone(), window, cx)
        })
    });
    settle(cx);
    cx.dispatch_action(crate::workspace::SaveCommand);
    settle(cx);
    assert!(
        std::fs::read_to_string(&paths[1])
            .unwrap()
            .contains("unsaved edit")
    );
    assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), "first.txt");
    assert!(!group.read_with(cx, |g, cx| g.has_drafts(cx)));
    cx.update(|_, cx| sessions.borrow_mut().shutdown(cx).detach());
}
