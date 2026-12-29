//! A headless workspace over an isolated profile, shared by workspace tests.

use super::{Sessions, Workspace, state};
use crate::{pane::Pane, prefs::Prefs};
use gpui::{Entity, TestAppContext, VisualTestContext};
use rakit_core::DataDir;
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

pub(super) struct Harness {
    pub root: tempfile::TempDir,
    pub data: DataDir,
    pub sessions: Rc<RefCell<Sessions>>,
}

pub(super) fn open(
    cx: &mut TestAppContext,
) -> (Harness, Entity<Workspace>, &mut VisualTestContext) {
    let root = tempfile::tempdir().unwrap();
    let data = DataDir::new(root.path(), Some(root.path())).unwrap();
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::pane::bind_composer(cx);
        cx.set_global(Prefs::new(Default::default()));
        cx.set_global(crate::history::History::default());
        cx.bind_keys(crate::workspace::bindings(
            &rakit_core::keybindings::load(&data),
            cx,
        ));
    });
    cx.executor().allow_parking();
    let sessions = Rc::new(RefCell::new(Sessions::default()));
    let (view, cx) = cx.add_window_view(|window, cx| {
        Workspace::new(
            sessions.clone(),
            data.clone(),
            (Some(Default::default()), vec![]),
            state::State::default(),
            None,
            window,
            cx,
        )
    });
    cx.run_until_parked();
    let harness = Harness {
        root,
        data,
        sessions,
    };
    (harness, view, cx)
}

impl Harness {
    pub(super) fn close(&self, cx: &mut VisualTestContext) {
        cx.update(|_, cx| self.sessions.borrow_mut().shutdown(cx).detach());
    }
}

/// Run what is pending and let shells report, until `ready`.
#[track_caller]
pub(super) fn wait(
    cx: &mut VisualTestContext,
    mut ready: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        cx.executor().advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
        if ready(cx) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
}

impl Workspace {
    /// The panes of the active tab, in layout order.
    pub(super) fn active_panes(&self) -> Vec<Entity<Pane>> {
        self.tabs[self.active_tab]
            .layout
            .panes()
            .iter()
            .map(|id| self.views[id].pane.clone())
            .collect()
    }
}

/// Every pane of the active tab sits at an idle prompt.
pub(super) fn idle(view: &Entity<Workspace>, cx: &mut VisualTestContext) {
    let view = view.clone();
    wait(cx, move |cx| {
        view.read_with(cx, |ws, cx| {
            ws.active_panes()
                .iter()
                .all(|pane| pane.read(cx).broadcast_target().is_some())
        })
    });
}
