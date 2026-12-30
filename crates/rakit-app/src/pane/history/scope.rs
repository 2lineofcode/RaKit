//! Keep command history tied to its local shell or SSH host and session.

use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Scope {
    Local,
    Remote(u64),
}

impl Scope {
    pub(super) fn at(shell: &ShellContext, dedicated_ssh: bool) -> Option<Self> {
        if shell.remote {
            return (shell.remote_session != 0 && shell.remote_cwd.is_some())
                .then_some(Self::Remote(shell.remote_session));
        }
        (!dedicated_ssh).then_some(Self::Local)
    }
}

/// Remote commands run in this app, shared live by every pane on the same host.
#[derive(Default)]
pub(super) struct HostHistory(VecDeque<(HistoryHost, EntityId, Entry)>);

impl Global for HostHistory {}

impl HostHistory {
    pub(super) fn push(&mut self, host: HistoryHost, pane: EntityId, entry: Entry) {
        if self.0.len() == LIMIT {
            self.0.pop_front();
        }
        self.0.push_back((host, pane, entry));
    }

    pub(super) fn newest<'a>(
        &'a self,
        host: &'a HistoryHost,
        pane: Option<EntityId>,
    ) -> impl Iterator<Item = &'a Entry> {
        self.0
            .iter()
            .rev()
            .filter(move |(found, owner, _)| found == host && pane.is_none_or(|id| id == *owner))
            .map(|(.., entry)| entry)
    }

    /// Commands this pane ran, which search ranks above other sessions'.
    pub(super) fn session_commands(&self, host: &HistoryHost, pane: EntityId) -> HashSet<String> {
        self.newest(host, Some(pane))
            .map(|entry| entry.command.clone())
            .collect()
    }

    pub(super) fn remove(&mut self, host: &HistoryHost, command: &str) {
        self.0
            .retain(|(found, _, entry)| found != host || entry.command != command);
    }
}

/// A prompt that turned a local command into a remote shell: a hand-typed `ssh`.
pub(super) fn entered_ssh(run: Option<Scope>, now: Option<Scope>) -> bool {
    run == Some(Scope::Local) && matches!(now, Some(Scope::Remote(_)))
}

pub(super) fn history_host(shell: &ShellContext) -> Option<HistoryHost> {
    let (shell, user, hostname) = shell.remote_history_host.clone()?;
    Some(HistoryHost {
        shell,
        user,
        hostname,
    })
}

/// Whether a command recorded on `found` belongs to the computer the pane is on.
/// A server whose name is not known yet is not this one.
pub(super) fn runs_on(
    scope: Scope,
    found: &Option<HistoryHost>,
    current: &Option<HistoryHost>,
) -> bool {
    found == current && (matches!(scope, Scope::Local) || current.is_some())
}

impl Pane {
    pub(super) fn history_scope(&self) -> Option<Scope> {
        Scope::at(&self.terminal.shell_context(), self.terminal.is_ssh())
    }

    pub(super) fn sync_history_scope(&mut self, scope: Option<Scope>) {
        if self.command_history.sync(scope)
            && let Some(nav) = &mut self.nav
        {
            nav.scope = None;
        }
    }
}
