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

    pub(super) fn refresh_agents(&self, cx: &mut Context<Self>) {
        let Some((palette, _)) = &self.palette else {
            return;
        };
        let mut agents = Vec::new();
        for (index, tab) in self.tabs.iter().enumerate() {
            for (position, id) in tab.layout.panes().into_iter().enumerate() {
                let Some(view) = self.views.get(&id) else {
                    continue;
                };
                let pane = view.pane.read(cx);
                if let (Some(name), Some((glyph, status))) =
                    (pane.detected_agent(), pane.tab_agent())
                {
                    let state =
                        super::tab_card::agent_state(status, crate::prefs::Prefs::get(cx).theme).0;
                    let label = format!(
                        "{name} · {state} · {}.{} · {}",
                        index + 1,
                        position + 1,
                        self.title(tab, cx)
                    );
                    agents.push((id, label, glyph));
                }
            }
        }
        palette.update(cx, |palette, cx| palette.set_agents(agents, cx));
    }
}

#[derive(PartialEq)]
struct Broadcast {
    source: EntityId,
    command: String,
    targets: Vec<(EntityId, (u64, u64, String))>,
}

// One submission only. Never forward raw keystrokes, interactive replies or SSH escapes.
pub(super) fn broadcast_command(command: &str) -> bool {
    !command.trim().is_empty()
        && command.len() <= 1023
        && !command.starts_with('~')
        && !command.starts_with("?? ")
        && !command.chars().any(char::is_control)
}

impl Workspace {
    fn broadcast_plan(&self, cx: &App) -> Option<Broadcast> {
        let tab = self.tabs.get(self.active_tab)?;
        if self.ssh_page.is_some()
            || self.network_visible
            || self.notes_visible
            || self.database_visible
            || self.dashboard.is_some()
            || self.monitor_visible
            || self.docker_visible
            || tab.maximized
        {
            return None;
        }
        let command = self
            .views
            .get(&tab.active)?
            .pane
            .read(cx)
            .composer_draft(cx)?;
        if !broadcast_command(&command) {
            return None;
        }
        let mut targets = Vec::new();
        for id in tab.layout.panes() {
            let view = self.views.get(&id)?;
            let pane = view.pane.read(cx);
            if view.preview.read(cx).covers_terminal(cx)
                || (id != tab.active && !pane.composer_empty(cx))
            {
                return None;
            }
            targets.push((id, pane.broadcast_target()?));
        }
        (targets.len() > 1).then_some(Broadcast {
            source: tab.active,
            command,
            targets,
        })
    }

    pub(super) fn broadcast(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use rakit_core::i18n::{t, tf};
        let Some(plan) = self.broadcast_plan(cx) else {
            self.error = Some(
                "Broadcast needs one short command and at least two visible, idle shell prompts. Clear other drafts first.",
            );
            cx.notify();
            return;
        };
        let labels = plan
            .targets
            .iter()
            .map(|(_, (_, _, label))| label.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let title = tf(
            "Run this draft once in all {0} panes?",
            &[&plan.targets.len().to_string()],
        );
        let answer = window.prompt(
            gpui::PromptLevel::Warning,
            &title,
            Some(&format!("{}\n\n{labels}", plan.command)),
            &[t("Cancel"), t("Broadcast once")],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(1) {
                return;
            }
            let _ = this.update_in(cx, |workspace, window, cx| {
                if workspace.broadcast_plan(cx).as_ref() != Some(&plan) {
                    workspace.error = Some("Broadcast cancelled because a pane or prompt changed.");
                    cx.notify();
                    return;
                }
                workspace.error = None;
                for (id, target) in plan.targets {
                    let pane = workspace.views[&id].pane.clone();
                    if !pane.update(cx, |pane, cx| {
                        pane.broadcast_once(&plan.command, target, id == plan.source, window, cx)
                    }) {
                        workspace.error =
                            Some("Broadcast stopped. Check each pane before retrying.");
                        break;
                    }
                }
                workspace.focus(plan.source, window, cx);
            });
        })
        .detach();
    }
}

#[test]
fn broadcast_only_accepts_single_shell_lines() {
    assert!(broadcast_command("git status"));
    for draft in [
        "",
        " ",
        "?? help",
        "~.",
        "ls\nwhoami",
        "ls\r",
        "a\tb",
        &"x".repeat(1024),
    ] {
        assert!(!broadcast_command(draft));
    }
}
