//! Lifetime, navigation and refresh of the Agent Dashboard.

mod filters;
mod render;
mod session;
#[cfg(test)]
mod tests;

use super::{Page, Workspace};
use crate::dropdown::{Dropdown, Picked};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, InputState};
use rakit_core::i18n::t;
pub(super) use session::Session;
use session::Snapshot;
use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(super) struct Dashboard {
    search: Entity<InputState>,
    /// Zero shows every session; otherwise one past the index in `STATES`.
    state: usize,
    /// Agent and project.
    filters: [Entity<Dropdown>; 2],
    _subscriptions: Vec<Subscription>,
    _clock: Task<()>,
    paths: BTreeSet<String>,
    snapshot: Snapshot,
    stop: Arc<AtomicBool>,
    job: Option<Task<()>>,
}

impl Drop for Dashboard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Workspace {
    pub(super) fn open_dashboard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_page(Page::Dashboard, window, cx);
        let search = cx.new(|cx| InputState::new(window, cx));
        search.focus_handle(cx).focus(window, cx);
        search.update(cx, |input, cx| {
            input.set_placeholder(t("Search agents or directories"), window, cx)
        });
        let mut subscriptions = vec![cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify())];
        let filters = ["All agents", "All projects"].map(|label| {
            let filter = cx.new(|cx| Dropdown::new(vec![label], label, 168., cx));
            subscriptions.push(cx.subscribe(&filter, |_, _, _: &Picked, cx| cx.notify()));
            filter
        });
        // Only repaint elapsed time. Detection and Git never run on this clock.
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update(cx, |ws, cx| {
                        if ws.views.values().any(|v| v.agent_session.is_some()) {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        self.dashboard = Some(Dashboard {
            search,
            state: 0,
            filters,
            _subscriptions: subscriptions,
            _clock: clock,
            paths: Default::default(),
            snapshot: Default::default(),
            stop: Default::default(),
            job: None,
        });
        self.sync_dashboard(cx);
    }

    pub(super) fn sync_dashboard(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.dashboard else { return };
        let sessions = || self.views.values().filter_map(|v| v.agent_session.as_ref());
        let paths = sessions()
            .filter(|s| !s.remote)
            .filter_map(|s| s.cwd.clone())
            .collect::<BTreeSet<_>>();
        if paths != d.paths {
            d.stop.store(true, Ordering::Release);
            d.stop = Arc::default();
            d.paths = paths.clone();
            d.snapshot.roots.retain(|cwd, _| paths.contains(cwd));
            d.snapshot
                .summaries
                .retain(|root, _| d.snapshot.roots.values().any(|p| p == root));
            let stop = d.stop.clone();
            d.job = (!paths.is_empty()).then(|| {
                cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_spawn(async move { Snapshot::read(paths, &stop) })
                        .await;
                    let _ = this.update(cx, |ws, cx| {
                        if let Some(d) = &mut ws.dashboard {
                            d.snapshot = result;
                            ws.sync_dashboard(cx);
                        }
                    });
                })
            });
        }
        d.sync_filters(sessions(), cx);
        cx.notify();
    }

    /// A pane can return to the shell between showing a card or inbox item and clicking it.
    pub(super) fn focus_agent(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .views
            .get(&id)
            .is_some_and(|view| view.pane.read(cx).detected_agent().is_some())
        {
            return false;
        }
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.layout.panes().contains(&id))
        else {
            return false;
        };
        self.close_ssh(window, cx);
        self.tabs[index].active = id;
        self.views[&id]
            .preview
            .update(cx, |preview, cx| preview.restore(cx));
        self.select_tab(index, window, cx);
        true
    }
}

impl Dashboard {
    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.search.focus_handle(cx).focus(window, cx);
    }
}
