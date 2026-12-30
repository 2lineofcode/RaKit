//! CLI agent names shared by pane detection and command history.

/// The agent for an executable path and its first argument. Process arguments may hold any
/// characters (prompts, JSON), so they are not checked for shell operators.
pub fn named(executable: &str, argument: Option<&str>) -> Option<&'static str> {
    let executable = executable.rsplit('/').next()?;
    if executable == "codex" && matches!(argument, Some("login" | "logout"))
        || executable == "claude" && argument == Some("auth")
    {
        return None;
    }
    Some(match executable {
        "codex" => "Codex",
        "claude" => "Claude Code",
        "opencode" => "OpenCode",
        "gemini" => "Gemini CLI",
        "copilot" => "Copilot CLI",
        "amp" => "Amp",
        "auggie" => "Auggie",
        "agent" | "cursor-agent" => "Cursor",
        "droid" => "Droid",
        "pi" => "Pi",
        "omp" => "Oh My Pi",
        "goose" => "Goose",
        "agy" | "antigravity" => "Antigravity",
        "hermes" => "Hermes",
        "vibe" | "vibe-acp" => "Mistral Vibe",
        "grok" => "Grok Build",
        "kiro" | "kiro-cli" => "Kiro CLI",
        "muse" => "Muse Code",
        _ => return None,
    })
}

/// Match the script of an interpreter, including package entry points such as claude-code/cli.js.
pub fn script_named(script: &str, argument: Option<&str>) -> Option<&'static str> {
    let mut parts = script.rsplit('/');
    let mut name = parts.next()?;
    if matches!(name, "cli.js" | "index.js" | "main.js") {
        name = parts.next()?;
    }
    let name = match name.strip_suffix(".js").unwrap_or(name) {
        "claude-code" => "claude",
        other => other,
    };
    named(name, argument)
}

/// Check launch positions in shell lists and common wrappers. Looking at every
/// argument would also suppress ordinary commands such as `man codex`.
pub fn invokes(command: &str, custom: &str) -> bool {
    command
        .split(['\n', ';', '|', '&', '(', ')', '`'])
        .any(|part| {
            let mut wrapped = false;
            for word in part.split_whitespace() {
                let word = word.trim_matches(['\'', '"']);
                if word.contains('=') || word.starts_with('-') {
                    continue;
                }
                let name = word.rsplit('/').next().unwrap_or(word);
                if matches!(
                    name,
                    "env"
                        | "sudo"
                        | "nohup"
                        | "exec"
                        | "command"
                        | "npx"
                        | "bunx"
                        | "node"
                        | "deno"
                        | "bun"
                        | "python"
                        | "python3"
                        | "sh"
                        | "bash"
                        | "zsh"
                        | "time"
                        | "xargs"
                        | "then"
                        | "do"
                        | "else"
                        | "!"
                        | "{"
                ) {
                    wrapped = true;
                    continue;
                }
                if named(name.trim_end_matches(".js"), None).is_some()
                    || !custom.is_empty()
                        && custom
                            .split([' ', ','])
                            .any(|agent| !agent.is_empty() && agent == name)
                {
                    return true;
                }
                if !wrapped {
                    break;
                }
            }
            false
        })
}
