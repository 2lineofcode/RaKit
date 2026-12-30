//! Shell state shared by the PTY worker and terminal views.

mod decoder;
mod frames;
mod preview;
mod startup;
#[cfg(test)]
mod tests;

use crate::{agent::AgentState, completion::ShellCatalog};
pub use preview::preview_prompt;
pub(crate) use startup::Integration;
use std::{path::Path, sync::Arc, time::Instant};

const MAX_PATH: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SshStage {
    PreparingTerminal,
    CheckingConfig,
    OpeningConnection,
    StartingRemoteShell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SshStartup {
    pub stage: SshStage,
    pub started: Instant,
    /// True once PTY output has moved the cursor or advanced a line.
    pub has_output: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SshAuth {
    pub pid: u32,
    /// The port OpenSSH resolved from its options and config.
    pub port: u16,
    /// Names the reply file the wrapper waits for.
    pub request: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum KubeContext {
    Loading,
    Ready(String),
    Unavailable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellContext {
    pub cwd: Option<String>,
    /// The last local folder, kept while an SSH connection hides `cwd`.
    pub local_cwd: Option<String>,
    /// Remote paths are display-only. Local I/O uses `cwd`.
    pub remote_cwd: Option<String>,
    pub remote: bool,
    /// The active SSH connection. Zero denotes the local shell.
    pub remote_session: u64,
    /// The typed `ssh` destination, when a saved host could reproduce it.
    pub ssh_target: Option<rakit_core::ssh::Target>,
    /// The `ssh` process about to start, waiting to hear about a password.
    pub(crate) ssh_auth: Option<SshAuth>,
    /// Remote shell, user and hostname from the integrated shell.
    pub remote_history_host: Option<(String, String, String)>,
    /// Counts this shell's manual connections; `manual-ssh.zsh` names sockets by it.
    pub(crate) ssh_generation: u64,
    pub ssh_startup: Option<SshStartup>,
    pub busy: bool,
    pub prompt_revision: u64,
    pub(crate) kube_commands: Arc<str>,
    pub(crate) kube_requested: Option<Instant>,
    pub(crate) kube_label: Option<String>,
    pub(crate) input_ready: Option<u64>,
    pub(crate) input_received: Option<u64>,
    pub(crate) input_done: Option<u64>,
    pub ssh_submission: Option<(u64, bool)>,
    /// The shell reported that a command started; `busy` is already set on submit.
    pub executing: bool,
    pub exit_status: Option<u8>,
    pub command_duration: Option<std::time::Duration>,
    /// Names known to the shell, for completion.
    pub catalog: Arc<ShellCatalog>,
    pub remote_catalog: Arc<ShellCatalog>,
    /// Whether the server's history file is zsh's, and its path.
    pub(crate) remote_history: Option<(bool, String)>,
    /// Unreported until the first local prompt. An empty path disables import.
    local_history_file: Option<String>,
    local_history_default: bool,
    pub agent: AgentState,
}

impl ShellContext {
    pub fn local_history(&self) -> Vec<String> {
        if self.remote {
            return Vec::new();
        }
        let paths = if let Some(path) = self.local_history_file.as_deref() {
            if path.is_empty() {
                return Vec::new();
            }
            if Path::new(path).is_absolute() {
                vec![path.into()]
            } else if let Some(cwd) = &self.cwd {
                vec![Path::new(cwd).join(path)]
            } else {
                return Vec::new();
            }
        } else if self.local_history_default && !self.catalog.home.is_empty() {
            [".zsh_history", ".zhistory"]
                .map(|name| Path::new(&self.catalog.home).join(name))
                .into()
        } else {
            return Vec::new();
        };
        paths
            .iter()
            .find_map(|path| crate::remote_history::read_local(path).ok())
            .unwrap_or_default()
    }

    pub(crate) fn ssh_stage(&mut self, stage: SshStage) {
        let progress = self.ssh_startup.get_or_insert_with(|| SshStartup {
            stage,
            started: Instant::now(),
            has_output: false,
        });
        progress.stage = stage;
    }
}

/// Identifies one SSH connection across all panes.
pub(crate) fn next_ssh_session() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Terminal output, split at the shell's command boundaries.
pub(crate) enum Chunk<'a> {
    Output(&'a [u8]),
    Busy,
    SshStart,
    SshEnter(u64),
    Ready,
}

/// Quote one literal argument for a POSIX shell.
pub(crate) fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}
