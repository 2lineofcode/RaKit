//! File and Git requests on the pane's existing OpenSSH connection.

mod attachments;
mod completion;
mod files;
mod git_requests;
mod search;
#[cfg(test)]
mod tests;
mod transport;

use crate::Terminal;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

fn valid_absolute_path(path: &str) -> bool {
    Path::new(path).is_absolute() && path.len() <= 8192 && !path.chars().any(char::is_control)
}

#[derive(Clone)]
pub struct RemoteTarget {
    terminal: Terminal,
    session: u64,
    revision: u64,
    /// The folder that file requests are confined to.
    cwd: String,
    /// The shell's folder; differs from `cwd` for a file opened before a `cd`.
    shell_cwd: String,
    /// The server account, so a draft is found again after reconnecting.
    host: Option<String>,
    socket: PathBuf,
}

impl PartialEq for RemoteTarget {
    fn eq(&self, other: &Self) -> bool {
        self.same_directory(other) && self.revision == other.revision
    }
}

impl RemoteTarget {
    pub(crate) fn new(terminal: Terminal) -> Option<Self> {
        let shell = terminal.shell_context();
        let cwd = shell
            .remote_cwd
            .filter(|_| shell.remote_session != 0 && !terminal.input.is_closed())?;
        // A saved connection owns its whole socket directory. A local shell reuses
        // its directory and names each manual connection after its generation.
        let socket_number = if terminal.is_ssh() {
            1
        } else {
            shell.ssh_generation
        };
        let socket = terminal
            .shared
            .remote_sockets
            .lock()
            .unwrap()
            .as_ref()?
            .join(format!("m-{socket_number}"));
        Some(Self {
            terminal,
            session: shell.remote_session,
            revision: shell.prompt_revision,
            shell_cwd: cwd.clone(),
            host: shell
                .remote_history_host
                .map(|(_, user, hostname)| format!("{user}@{hostname}")),
            cwd,
            socket,
        })
    }

    /// This connection state, confined to the folder `file` was opened from.
    pub fn rooted_at(mut self, file: &Self) -> Self {
        self.cwd.clone_from(&file.cwd);
        self
    }

    /// The shell's folder as the server resolves it inside a Git work tree.
    pub fn resolved_cwd(&self, stop: &AtomicBool) -> Result<String, String> {
        let text = self.git_read(
            None,
            &["rev-parse", "--show-toplevel", "--show-prefix"],
            stop,
        )?;
        let mut lines = text.split('\n');
        let root = lines.next().filter(|root| Path::new(root).is_absolute());
        let prefix = lines.next().unwrap_or_default().trim_end_matches('/');
        let root = root.ok_or("Working directory is unavailable.")?;
        Ok(if prefix.is_empty() {
            root.to_owned()
        } else {
            format!("{}/{prefix}", root.trim_end_matches('/'))
        })
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn same_directory(&self, other: &Self) -> bool {
        self.same_connection(other) && self.cwd == other.cwd
    }

    pub fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.terminal.shared, &other.terminal.shared) && self.session == other.session
    }

    pub fn draft_key(&self, path: &str) -> String {
        match &self.host {
            Some(host) => format!("{host}:{path}"),
            None => format!("{}:{}:{path}", self.terminal.shared.id, self.session),
        }
    }

    pub fn idle(&self) -> bool {
        self.is_current() && !self.terminal.shell_context().busy
    }

    pub fn is_current(&self) -> bool {
        let context = self.terminal.shell_context();
        !self.terminal.input.is_closed()
            && context.remote_session == self.session
            && context.prompt_revision == self.revision
            && context.remote_cwd.as_deref() == Some(&self.shell_cwd)
    }

    fn require_idle(&self) -> Result<(), String> {
        self.idle()
            .then_some(())
            .ok_or_else(|| "Wait for the SSH shell to return to its prompt.".into())
    }
}
