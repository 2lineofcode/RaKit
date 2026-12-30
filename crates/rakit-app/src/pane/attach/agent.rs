use super::*;
pub(in crate::pane) use rakit_core::agent::named as agent_named;

/// The agent started by a direct launch command, as RaKit recognizes it.
pub(super) fn agent_name(command: &str) -> Option<&'static str> {
    if command.contains(['|', ';', '&', '<', '>', '\n']) {
        return None;
    }
    let mut words = command
        .split_whitespace()
        .skip_while(|word| word.contains('='));
    let executable = words.next()?;
    agent_named(executable, words.next())
}

pub(crate) fn is_agent_executable(name: &str) -> bool {
    !name.contains('/') && agent_named(name, None).is_some()
}

/// The logo the original RaKit shows for an agent, or the terminal icon.
pub(crate) fn agent_icon(agent: &str) -> &'static str {
    match agent {
        "Codex" => "agent-codex",
        "Claude Code" => "agent-claude",
        "OpenCode" => "agent-opencode",
        "Gemini CLI" => "agent-gemini",
        "Copilot CLI" => "agent-copilot",
        "Cursor" => "agent-cursor",
        "Antigravity" => "agent-antigravity",
        _ => "terminal",
    }
}

/// The agent named by a process's arguments (`ps -o args=`), for agents launched through
/// Node, Bun, Python or Deno wrappers as well as native executables.
pub(super) fn agent_from_process(args: &str) -> Option<&'static str> {
    let mut words = args.split_whitespace();
    let executable = words.next()?.rsplit('/').next()?;
    if !matches!(executable, "node" | "bun" | "deno" | "python" | "python3") {
        return agent_named(executable, words.next());
    }
    let script = words.find(|word| !word.starts_with('-'))?;
    let mut parts = script.rsplit('/');
    let mut name = parts.next()?;
    if matches!(name, "cli.js" | "index.js" | "main.js") {
        name = parts.next()?;
    }
    let name = match name.strip_suffix(".js").unwrap_or(name) {
        "claude-code" => "claude",
        other => other,
    };
    agent_named(name, words.next())
}

/// A command the user listed, run directly or as the script of a shell or interpreter.
pub(in crate::pane) fn custom_agent(args: &str, commands: &str) -> Option<&'static str> {
    args.split_whitespace()
        .take(2)
        .map(|word| word.rsplit('/').next().unwrap_or(word))
        .any(|word| {
            commands
                .split([' ', ','])
                .any(|command| !command.is_empty() && command == word)
        })
        .then_some("CLI Agent")
}

/// The agent a command typed on a server starts, through its aliases and the user's list.
pub(super) fn remote_agent(
    command: &str,
    aliases: &HashMap<String, String>,
    commands: &str,
) -> Option<&'static str> {
    let mut words = command
        .split_whitespace()
        .skip_while(|word| word.contains('='));
    let first = words.next()?;
    let rest: Vec<_> = words.collect();
    let expanded = match aliases.get(first) {
        Some(value) => format!("{value} {}", rest.join(" ")),
        None => command.to_owned(),
    };
    agent_name(&expanded).or_else(|| {
        let mut words = expanded
            .split_whitespace()
            .skip_while(|word| word.contains('='));
        let executable = words.next()?;
        // Only an interpreter's first argument is also a program.
        let script = matches!(
            executable.rsplit('/').next(),
            Some("sh" | "bash" | "zsh" | "node" | "bun" | "deno" | "python" | "python3")
        );
        let run = match words.next().filter(|_| script) {
            Some(argument) => format!("{executable} {argument}"),
            None => executable.to_owned(),
        };
        custom_agent(&run, commands).or_else(|| custom_agent(first, commands))
    })
}

impl Pane {
    /// The CLI agent in the foreground, from the command RaKit started or the PTY's job.
    pub fn detected_agent(&self) -> Option<&'static str> {
        let shell = self.terminal.shell_context();
        if !shell.busy || shell.remote && self.remote_tools().is_none() {
            return None;
        }
        // The PTY's job also covers aliases, scripts and commands typed outside the composer.
        // A server's jobs cannot be probed: its aliases and hooks stand in.
        self.running
            .as_ref()
            .and_then(|running| agent_name(running.command()))
            .or(self.foreground_agent)
            .or_else(|| agent_named(shell.agent.name.filter(|_| shell.remote)?, None))
    }

    /// For the tab of a pane running an agent: its logo and what its hooks report.
    pub fn tab_agent(&self) -> Option<(&'static str, Option<rakit_terminal::AgentStatus>)> {
        let name = self.detected_agent()?;
        Some((agent_icon(name), self.terminal.shell_context().agent.status))
    }

    /// Forget a status that no later hook would clear, once the user has seen it.
    pub fn acknowledge_agent(&self) {
        self.terminal.acknowledge_agent();
    }

    /// The agent that can take input now.
    pub(super) fn agent(&self) -> Option<&'static str> {
        self.detected_agent()
            .filter(|_| self.terminal.bracketed_paste())
    }

    /// Where the agent that can take pasted text runs: this Mac or an SSH session. `None`
    /// when there is no such agent, so nothing is ever typed into a shell.
    pub fn agent_host(&self) -> Option<Host> {
        self.agent()?;
        if self.in_ssh() {
            self.remote_tools().map(Some)
        } else {
            Some(None)
        }
    }

    /// Send a bracketed paste from `agent_send::frame` to the agent's input.
    pub fn insert_into_agent(&mut self, frame: Vec<u8>, cx: &mut Context<Self>) -> bool {
        if self.agent().is_none() || !self.terminal.send(&frame) {
            return false;
        }
        cx.notify();
        true
    }

    /// Keep `foreground_agent` in step with the PTY's job while a local command runs,
    /// or with the typed command while a server one does.
    pub(in crate::pane) fn watch_foreground(&mut self, cx: &mut Context<Self>) {
        let shell = self.terminal.shell_context();
        if !shell.busy || shell.remote {
            let agent = self
                .running
                .as_ref()
                .filter(|_| shell.busy)
                .and_then(|running| {
                    remote_agent(
                        running.command(),
                        &shell.remote_catalog.aliases,
                        &Prefs::get(cx).settings.agent_commands,
                    )
                });
            if self.foreground_agent != agent {
                self.foreground_agent = agent;
                cx.notify();
            }
            return;
        }
        if self.probing_agent {
            return;
        }
        self.probing_agent = true;
        let terminal = self.terminal.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let probe = cx
                    .background_executor()
                    .spawn({
                        let terminal = terminal.clone();
                        async move { terminal.foreground_command() }
                    })
                    .await;
                let keep = this.update(cx, |pane, cx| {
                    let commands = &Prefs::get(cx).settings.agent_commands;
                    let agent = probe.as_deref().and_then(|args| {
                        agent_from_process(args).or_else(|| custom_agent(args, commands))
                    });
                    let shell = pane.terminal.shell_context();
                    if !shell.busy || shell.remote {
                        // The next render reads a server command instead.
                        pane.foreground_agent = None;
                        pane.probing_agent = false;
                        cx.notify();
                        return false;
                    }
                    if pane.foreground_agent != agent {
                        pane.foreground_agent = agent;
                        cx.notify();
                    }
                    true
                });
                if !matches!(keep, Ok(true)) {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
    }
}
