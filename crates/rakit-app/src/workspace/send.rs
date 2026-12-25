//! Picking the CLI agent pane that receives context from the preview or Git Changes.

use super::Workspace;
use crate::agent_send::{self, Host};
use gpui::{App, Context, EntityId, Window};

impl Workspace {
    /// The selected pane's agent, else the only agent pane in the tab.
    fn agent_pane(&self, cx: &App) -> Option<EntityId> {
        let tab = self.tabs.get(self.active_tab)?;
        let pane = |id| self.views.get(&id).map(|view| view.pane.read(cx));
        if let Some(selected) = pane(tab.active)
            && selected.detected_agent().is_some()
        {
            return selected.agent_host().map(|_| tab.active);
        }
        let mut agents = tab
            .layout
            .panes()
            .into_iter()
            .filter(|&id| pane(id).is_some_and(|pane| pane.agent_host().is_some()));
        let only = agents.next()?;
        agents.next().is_none().then_some(only)
    }

    /// Where that agent runs; `None` when there is no agent to send to.
    pub(super) fn agent_host(&self, cx: &App) -> Option<Host> {
        self.views
            .get(&self.agent_pane(cx)?)?
            .pane
            .read(cx)
            .agent_host()
    }

    /// Insert `text` into the agent's input without submitting it, then focus that pane.
    pub(super) fn send_to_agent(
        &mut self,
        source: &Host,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        const GONE: &str = "No CLI agent is ready to receive this.";
        let id = self.agent_pane(cx).ok_or(GONE)?;
        let pane = self.views.get(&id).ok_or(GONE)?.pane.clone();
        let host = pane.read(cx).agent_host().ok_or(GONE)?;
        if !agent_send::reaches(source, &host) {
            return Err("The agent runs on a different machine than this file.");
        }
        let frame = agent_send::frame(text)?;
        if !pane.update(cx, |pane, cx| pane.insert_into_agent(frame, cx)) {
            return Err("The terminal could not take the text. Try again.");
        }
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.active = id;
        }
        // An expanded preview would cover the terminal that now has the text.
        let preview = self.views[&id].preview.clone();
        preview.update(cx, |preview, cx| preview.restore(cx));
        self.focus(id, window, cx);
        Ok(())
    }
}
