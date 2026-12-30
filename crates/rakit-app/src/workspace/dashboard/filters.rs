//! Filter options and the visible sessions in display order.

use super::{Dashboard, Session, Workspace};
use crate::dropdown::Dropdown;
use gpui::{App, EntityId, SharedString};
use rakit_core::i18n::t;
use rakit_terminal::AgentStatus as Status;
use std::collections::BTreeSet;

pub(super) const STATES: [(Option<Status>, &str); 6] = [
    (Some(Status::Working), "Running"),
    (Some(Status::Blocked), "Waiting for you"),
    (Some(Status::Done), "Done"),
    (Some(Status::Failed), "Failed"),
    (Some(Status::Cancelled), "Cancelled"),
    (None, "Active"),
];

impl Session {
    pub(super) fn matches(
        &self,
        query: &str,
        state: usize,
        name: Option<&str>,
        project: Option<&str>,
        root: Option<&str>,
    ) -> bool {
        (state == 0 || STATES[state - 1].0 == self.status)
            && name.is_none_or(|n| n == self.name)
            && project.is_none_or(|p| Some(p) == root)
            && (self.name.to_lowercase().contains(query)
                || self
                    .cwd
                    .as_ref()
                    .is_some_and(|p| p.to_lowercase().contains(query)))
    }
}

fn selected(filter: &Dropdown) -> Option<&str> {
    if filter.selected == 0 {
        return None;
    }
    filter.items.get(filter.selected).map(|item| item.as_ref())
}

/// Lower sorts first.
fn urgency(status: Option<Status>) -> u8 {
    match status {
        Some(Status::Blocked) => 0,
        Some(Status::Failed) => 1,
        Some(Status::Working) | None => 2,
        Some(Status::Done) => 3,
        Some(Status::Cancelled) => 4,
    }
}

pub(super) struct Row<'a> {
    pub id: EntityId,
    pub tab_index: usize,
    pub pane_index: usize,
    pub session: &'a Session,
}

pub(super) struct Listing<'a> {
    pub counts: [usize; STATES.len()],
    pub rows: Vec<Row<'a>>,
}

impl Dashboard {
    pub(super) fn sync_filters<'a>(
        &self,
        sessions: impl Iterator<Item = &'a Session>,
        cx: &mut App,
    ) {
        let mut names = BTreeSet::new();
        let mut projects = BTreeSet::new();
        for session in sessions {
            names.insert(session.name);
            if let Some(project) = self.snapshot.project(session) {
                projects.insert(project);
            }
        }
        for (filter, (label, values)) in self
            .filters
            .iter()
            .zip([("All agents", names), ("All projects", projects)])
        {
            filter.update(cx, |f, cx| {
                let items = std::iter::once(t(label))
                    .chain(values)
                    .map(|s| SharedString::from(s.to_owned()))
                    .collect::<Vec<_>>();
                f.selected = selected(f)
                    .and_then(|v| items.iter().position(|i| i.as_ref() == v))
                    .unwrap_or(0);
                f.items = items;
                cx.notify();
            });
        }
    }

    pub(super) fn listing<'a>(&self, workspace: &'a Workspace, cx: &App) -> Listing<'a> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let [name, project] = self.filters.each_ref().map(|f| f.read(cx));
        let name = selected(name);
        let project = selected(project);
        let mut counts = [0usize; STATES.len()];
        let mut rows = Vec::new();
        for (tab_index, tab) in workspace.tabs.iter().enumerate() {
            for (pane_index, id) in tab.layout.panes().into_iter().enumerate() {
                let Some(view) = workspace.views.get(&id) else {
                    continue;
                };
                let Some(s) = &view.agent_session else {
                    continue;
                };
                if let Some(i) = STATES.iter().position(|(status, _)| *status == s.status) {
                    counts[i] += 1;
                }
                let root = self.snapshot.project(s);
                if !s.matches(&query, self.state, name, project, root) {
                    continue;
                }
                rows.push(Row {
                    id,
                    tab_index,
                    pane_index,
                    session: s,
                });
            }
        }
        // Stable sort keeps tab and pane order for equal priorities.
        rows.sort_by_key(|row| urgency(row.session.status));
        Listing { counts, rows }
    }
}
