//! Status of the CLI agent in a pane, as reported by its hooks.
//!
//! The transitions are adapted from Warp (`app/src/terminal/cli_agent_sessions/mod.rs`),
//! licensed under AGPL-3.0. Copyright (C) 2020-2026 Denver Technologies, Inc.
//! Only event kinds cross the PTY: never prompts or responses.

pub mod external;
pub mod hooks;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentStatus {
    Working,
    Blocked,
    Done,
    Failed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    /// A session started or ended.
    Reset,
    Prompt,
    /// A tool finished or a permission was answered.
    Resume,
    Blocked,
    Done,
    Failed,
    Cancelled,
}

impl Event {
    pub(crate) const ALL: [(&'static str, Self); 8] = [
        ("start", Self::Reset),
        ("end", Self::Reset),
        ("prompt", Self::Prompt),
        ("resume", Self::Resume),
        ("blocked", Self::Blocked),
        ("done", Self::Done),
        ("failed", Self::Failed),
        ("cancelled", Self::Cancelled),
    ];
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentState {
    pub status: Option<AgentStatus>,
    /// The agent's lifecycle hooks have reported since the last shell prompt. The older Codex
    /// relay reports only approvals and finished turns.
    pub tracked: bool,
    /// The command name the last hook frame reported.
    pub name: Option<&'static str>,
    /// How often the agent started waiting, finished and failed, for notifications.
    pub blocked: u64,
    pub done: u64,
    pub failed: u64,
    /// The interrupt still waiting to be confirmed.
    interrupt: Option<u64>,
    interrupts: u64,
}

impl AgentState {
    pub(crate) fn apply(&mut self, event: Event) {
        self.tracked = true;
        self.transition(event);
    }

    /// A frame of the older Codex relay. Without lifecycle hooks nothing moves the status
    /// back to working, so every frame counts.
    pub(crate) fn relay(&mut self, event: Event) {
        if !self.tracked {
            self.status = None;
        }
        self.transition(event);
    }

    fn transition(&mut self, event: Event) {
        use AgentStatus::*;
        // A tool that ends because of the interrupt still reports, so `Resume` keeps it armed.
        if event != Event::Resume {
            self.interrupt = None;
        }
        let next = match event {
            Event::Reset => None,
            Event::Prompt => Some(Working),
            // Background tools may report after the turn ended.
            Event::Resume if matches!(self.status, Some(Done | Failed)) => return,
            Event::Resume => Some(Working),
            Event::Blocked => Some(Blocked),
            Event::Done => Some(Done),
            Event::Failed => Some(Failed),
            Event::Cancelled => Some(Cancelled),
        };
        if next != self.status {
            match next {
                Some(Blocked) => self.blocked += 1,
                Some(Done) => self.done += 1,
                Some(Failed) => self.failed += 1,
                _ => {}
            }
        }
        self.status = next;
    }

    /// The agent's command has ended.
    pub(crate) fn clear(&mut self) {
        self.status = None;
        self.tracked = false;
        self.name = None;
        self.interrupt = None;
    }

    /// Ctrl+C reached a working agent: the token to confirm with after `CANCEL_WINDOW`.
    pub(crate) fn interrupt(&mut self) -> Option<u64> {
        (self.status == Some(AgentStatus::Working)).then(|| {
            self.interrupts += 1;
            self.interrupt = Some(self.interrupts);
            self.interrupts
        })
    }

    /// No event followed that interrupt: the turn was cancelled.
    pub(crate) fn settle(&mut self, token: u64) -> bool {
        let settled = self.interrupt == Some(token);
        if settled {
            self.interrupt = None;
            self.status = Some(AgentStatus::Cancelled);
        }
        settled
    }
}

/// How long hooks have to report after Ctrl+C before the turn counts as cancelled.
pub const CANCEL_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_a_turn_and_counts_each_transition_once() {
        let mut state = AgentState::default();
        state.apply(Event::Prompt);
        state.apply(Event::Blocked);
        state.apply(Event::Blocked);
        state.apply(Event::Resume);
        assert_eq!(state.status, Some(AgentStatus::Working));
        state.apply(Event::Done);
        state.relay(Event::Done);
        state.apply(Event::Resume);
        assert_eq!(state.status, Some(AgentStatus::Done));
        assert_eq!((state.blocked, state.done, state.failed), (1, 1, 0));
    }

    #[test]
    fn the_relay_alone_counts_every_frame() {
        let mut state = AgentState::default();
        state.relay(Event::Done);
        state.relay(Event::Done);
        assert_eq!(state.done, 2);
    }

    #[test]
    fn an_interrupt_cancels_only_when_nothing_follows() {
        let mut state = AgentState::default();
        assert_eq!(state.interrupt(), None);
        state.apply(Event::Prompt);
        let token = state.interrupt().unwrap();
        state.apply(Event::Done);
        assert!(!state.settle(token));
        state.apply(Event::Prompt);
        let token = state.interrupt().unwrap();
        state.apply(Event::Resume);
        assert!(state.settle(token));
        assert_eq!(state.status, Some(AgentStatus::Cancelled));
        state.apply(Event::Resume);
        assert_eq!(state.status, Some(AgentStatus::Working));
    }
}
