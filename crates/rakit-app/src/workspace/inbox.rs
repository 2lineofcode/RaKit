//! Live agent entries for the command palette.
use super::Workspace;
use crate::{icons::short_path, palette::AgentTarget, pane::agent_icon, prefs::Prefs};
use gpui::{Context, EntityId, Window};
use rakit_core::i18n::t;
use rakit_terminal::AgentStatus;

#[cfg(test)]
mod tests;

impl Workspace {
    pub(super) fn inbox_waiting(&self) -> Option<usize> {
        let mut sessions = self
            .views
            .values()
            .filter_map(|view| view.agent_session.map(|(_, status)| status))
            .chain(
                self.external_sessions
                    .iter()
                    .map(|session| session.state.status),
            )
            .peekable();
        sessions.peek()?;
        Some(
            sessions
                .filter(|status| *status == Some(AgentStatus::Blocked))
                .count(),
        )
    }

    pub(super) fn refresh_agents(&self, cx: &mut Context<Self>) {
        let waiting = self.inbox_waiting();
        for view in self.views.values() {
            if view.pane.read(cx).inbox_waiting != waiting {
                view.pane.update(cx, |pane, cx| {
                    pane.inbox_waiting = waiting;
                    cx.notify();
                });
            }
        }
        self.refresh_palette_agents(cx);
    }

    pub(super) fn refresh_palette_agents(&self, cx: &mut Context<Self>) {
        let Some((palette, _)) = &self.palette else {
            return;
        };
        let theme = Prefs::get(cx).theme;
        let mut agents = Vec::new();
        let mut add = |target, name, status, location: String| {
            let label = match status {
                None => t("Active"),
                Some(AgentStatus::Working) => t("Running"),
                _ => super::tab_card::agent_state(status, theme).0,
            };
            let entry = (
                target,
                format!("{name} · {label} · {location}"),
                agent_icon(name),
            );
            agents.push((status != Some(AgentStatus::Blocked), entry));
        };
        for (index, tab) in self.tabs.iter().enumerate() {
            for (position, id) in tab.layout.panes().into_iter().enumerate() {
                if let Some((name, status)) =
                    self.views.get(&id).and_then(|view| view.agent_session)
                {
                    let location =
                        format!("{}.{} · {}", index + 1, position + 1, self.title(tab, cx));
                    add(AgentTarget::Pane(id), name, status, location);
                }
            }
        }
        for session in &self.external_sessions {
            let source = session
                .source
                .as_deref()
                .unwrap_or_else(|| t("Outside RaKit"));
            let location = match &session.cwd {
                Some(cwd) => format!("{source} · {}", short_path(cwd)),
                None => source.to_owned(),
            };
            add(
                AgentTarget::External(session.id),
                session.name,
                session.state.status,
                location,
            );
        }
        agents.sort_by_key(|(not_waiting, _)| *not_waiting);
        palette.update(cx, |palette, cx| {
            palette.set_agents(agents.into_iter().map(|(_, entry)| entry), cx)
        });
    }

    // An agent may have exited since the palette last rendered.
    pub(super) fn focus_agent(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .views
            .get(&id)
            .is_some_and(|view| view.pane.read(cx).detected_agent().is_some())
        {
            return;
        }
        let Some(index) = self
            .tabs
            .iter()
            .position(|tab| tab.layout.panes().contains(&id))
        else {
            return;
        };
        self.close_ssh(window, cx);
        self.tabs[index].active = id;
        self.views[&id]
            .preview
            .update(cx, |preview, cx| preview.restore(cx));
        self.select_tab(index, window, cx);
    }
}
