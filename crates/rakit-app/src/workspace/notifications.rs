use super::*;

/// Tell the user about a long command that finished while RaKit was in the background.
pub(super) fn notify_finished(duration: Duration, exit: u8, cx: &App) {
    let settings = &Prefs::get(cx).settings;
    if let Some(title) = finished_title(
        settings.notify_long_commands,
        settings.long_command_seconds,
        duration,
        exit,
    ) {
        notify("long-command", t(title), cx);
    }
}

/// The command text is left out: it may hold secrets.
fn finished_title(
    enabled: bool,
    threshold: u64,
    duration: Duration,
    exit: u8,
) -> Option<&'static str> {
    (enabled && duration >= Duration::from_secs(threshold)).then_some(if exit == 0 {
        "Command completed"
    } else {
        "Command failed"
    })
}

fn notify(tag: &'static str, title: &'static str, cx: &App) {
    cx.show_system_notification(SystemNotification {
        tag: tag.into(),
        title: title.into(),
        body: "RaKit Terminal".into(),
        actions: Vec::new(),
    });
}

/// Announce what an agent asked for since the last look, at most once a second each.
pub(super) fn notify_agent(
    seen: &mut AgentSeen,
    shell: &rakit_terminal::ShellContext,
    agent: Option<&str>,
    hidden_tab: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let counts = [shell.agent.blocked, shell.agent.done, shell.agent.failed];
    let tags = ["agent-blocked", "agent-done", "agent-failed"];
    for (index, tag) in tags.into_iter().enumerate() {
        let previous = std::mem::replace(&mut seen.counts[index], counts[index]);
        if counts[index] <= previous || !Prefs::get(cx).settings.notify_codex {
            continue;
        }
        if seen.at[index].is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            continue;
        }
        seen.at[index] = Some(Instant::now());
        let title = agent_title(agent, index);
        if hidden_tab && window.is_window_active() {
            ui::Toast::info(title).show(window, cx);
        }
        if !window.is_window_active() {
            notify(tag, title, cx);
        }
    }
}

/// The notification for a waiting (0), finished (1) or failed (2) agent.
fn agent_title(agent: Option<&str>, kind: usize) -> &'static str {
    match (agent, kind) {
        (Some("Claude Code"), 0) => t("Claude Code needs your input"),
        (Some("Claude Code"), 1) => t("Claude Code finished"),
        (Some("Claude Code"), _) => t("Claude Code stopped with an error"),
        (Some("Codex"), 0) => t("Codex approval needed"),
        (Some("Codex"), 1) => t("Codex turn completed"),
        (_, 0) => t("Agent needs your input"),
        (_, 1) => t("Agent finished"),
        _ => t("Agent stopped with an error"),
    }
}

#[derive(Default)]
pub(super) struct AgentSeen {
    counts: [u64; 3],
    pub(super) at_prompt: [u64; 3],
    at: [Option<Instant>; 3],
}

#[cfg(test)]
mod tests {
    use super::finished_title;
    use std::time::Duration;

    #[test]
    fn long_command_notices_require_the_setting_and_duration() {
        let long = Duration::from_secs(30);
        let short = Duration::from_millis(29_999);
        assert_eq!(finished_title(false, 30, long, 0), None);
        assert_eq!(finished_title(true, 30, short, 1), None);
        assert_eq!(finished_title(true, 30, long, 0), Some("Command completed"));
        assert_eq!(finished_title(true, 30, long, 1), Some("Command failed"));
    }
}
