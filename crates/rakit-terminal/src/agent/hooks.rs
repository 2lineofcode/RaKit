//! Install and remove the status hooks in the user's CLI agent configuration. Only ever on
//! request. Event names follow each agent's own hook documentation.

mod config;
mod events;
mod storage;
#[cfg(test)]
mod tests;

pub use config::remote_config;
use std::path::PathBuf;
use storage::{configured, edit};

const INVALID: &str = "The hook configuration is not valid. Nothing was changed.";
const WRITE: &str = "Unable to save the hook configuration.";
const MAX_CONFIG: usize = 1024 * 1024;
/// Every installed command carries this, which is how removal recognizes it.
const MARK: &str = "rakit-notify;agent;";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
    Gemini,
    Antigravity,
    Copilot,
    Droid,
    Amp,
}

impl Agent {
    pub const ALL: [Self; 7] = [
        Self::Claude,
        Self::Codex,
        Self::Gemini,
        Self::Antigravity,
        Self::Copilot,
        Self::Droid,
        Self::Amp,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::Antigravity => "antigravity",
            Self::Copilot => "copilot",
            Self::Droid => "droid",
            Self::Amp => "amp",
        }
    }

    /// The variable that moves the configuration directory, that directory under the home
    /// directory, and the file in it.
    fn location(self) -> (Option<&'static str>, &'static str, &'static str) {
        match self {
            Self::Claude => (Some("CLAUDE_CONFIG_DIR"), ".claude", "settings.json"),
            Self::Codex => (Some("CODEX_HOME"), ".codex", "hooks.json"),
            Self::Gemini => (None, ".gemini", "settings.json"),
            Self::Antigravity => (None, ".gemini/config", "hooks.json"),
            Self::Copilot => (Some("COPILOT_HOME"), ".copilot", "hooks/rakit.json"),
            Self::Droid => (None, ".factory", "settings.json"),
            Self::Amp => (None, ".config/amp", "plugins/rakit.ts"),
        }
    }

    /// The file holding this agent's user-level hooks.
    fn path(self) -> Option<PathBuf> {
        let (variable, directory, file) = self.location();
        let home = match variable
            .and_then(std::env::var_os)
            .filter(|value| !value.is_empty())
        {
            Some(value) => PathBuf::from(value),
            None => PathBuf::from(std::env::var_os("HOME")?).join(directory),
        };
        home.is_absolute().then(|| preferred(self, home.join(file)))
    }
}

/// Droid reads `hooks.json` over `settings.json`, so an existing one is the file to edit.
fn preferred(agent: Agent, path: PathBuf) -> PathBuf {
    let hooks = path.with_file_name("hooks.json");
    if agent == Agent::Droid && hooks.exists() {
        hooks
    } else {
        path
    }
}

/// Whether every status hook is in place. Blocking.
pub fn is_installed(agent: Agent) -> bool {
    agent
        .path()
        .is_some_and(|path| configured(agent, &path).unwrap_or(false))
}

/// Add the status hooks to the user's configuration. Blocking; only on request.
pub fn install(agent: Agent) -> Result<(), &'static str> {
    edit(agent, &agent.path().ok_or(WRITE)?, true)
}

/// Take the status hooks out again. Blocking; only on request.
pub fn remove(agent: Agent) -> Result<(), &'static str> {
    edit(agent, &agent.path().ok_or(WRITE)?, false)
}

/// Publish hook templates for scripts/dev-agent without touching the user's CLI homes.
pub(super) fn dev_templates(dir: &std::path::Path) -> std::io::Result<()> {
    use std::io::{Error, Write};
    for agent in [Agent::Claude, Agent::Codex] {
        let path = dir.join(format!("{}.json", agent.name()));
        let text = config::merge(agent, &path, "", Some(config::Scope::Development))
            .map_err(Error::other)?
            .ok_or_else(|| Error::other(INVALID))?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(text.as_bytes())?;
        file.persist(path)?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn local_command(agent: Agent, event: &str) -> String {
    config::command(agent, event, config::Scope::Local)
}
