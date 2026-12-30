//! Agent status hook setup and installation controls.

use super::*;

use rakit_terminal::agent::hooks;

/// The settings row of each agent's status hooks, in `hooks::Agent::ALL` order.
pub(super) const HOOK_ROWS: [(&str, &str); 7] = [
    (
        "Claude Code status hooks",
        "Adds hooks to ~/.claude/settings.json. A backup is kept.",
    ),
    (
        "Codex status hooks",
        "Adds hooks to ~/.codex/hooks.json. Restart Codex, then trust them in /hooks.",
    ),
    (
        "Gemini CLI status hooks",
        "Adds hooks to ~/.gemini/settings.json. Restart Gemini CLI.",
    ),
    (
        "Antigravity status hooks",
        "Adds hooks to ~/.gemini/config/hooks.json. Waiting for approval is not reported.",
    ),
    (
        "Copilot CLI status hooks",
        "Creates ~/.copilot/hooks/rakit.json. Restart Copilot CLI.",
    ),
    (
        "Droid status hooks",
        "Adds hooks to ~/.factory/settings.json, or hooks.json if it exists.",
    ),
    (
        "Amp status plugin",
        "Creates ~/.config/amp/plugins/rakit.ts. Waiting for approval is not reported.",
    ),
];

impl SettingsPanel {
    pub(super) fn setup_codex(&mut self, cx: &mut Context<Self>) {
        if self.codex != Some(false) {
            return;
        }
        // docs/data.md: a development profile never edits the user's Codex setup.
        if self.data.as_ref().is_none_or(DataDir::is_isolated) {
            self.error = Some("Codex setup is disabled in development profiles.".into());
            cx.notify();
            return;
        }
        let done = cx.background_spawn(async move { rakit_terminal::codex::setup() });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                match done {
                    Ok(()) => this.codex = Some(true),
                    Err(_) => {
                        this.error = Some("Unable to update the Codex configuration.".into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn check_hooks(cx: &mut Context<Self>) {
        let checked =
            cx.background_spawn(async move { hooks::Agent::ALL.map(hooks::is_installed) });
        cx.spawn(async move |this, cx| {
            let installed = checked.await;
            let _ = this.update(cx, |this, cx| {
                this.hooks = Some(installed);
                cx.notify();
            });
        })
        .detach();
    }

    fn change_hooks(&mut self, agent: hooks::Agent, install: bool, cx: &mut Context<Self>) {
        // docs/data.md: a development profile never edits the user's agent setup.
        if self.data.as_ref().is_none_or(DataDir::is_isolated) {
            self.error = Some(t("Hook setup is disabled in development profiles.").into());
            cx.notify();
            return;
        }
        self.error = None;
        let done = cx.background_spawn(async move {
            if install {
                hooks::install(agent)
            } else {
                hooks::remove(agent)
            }
        });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = done {
                    this.error = Some(t(error).into());
                }
                Self::check_hooks(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The install and remove buttons for one agent's status hooks.
    pub(super) fn hook_controls(
        &self,
        index: usize,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let agent = hooks::Agent::ALL[index];
        let installed = self.hooks.map(|hooks| hooks[index]);
        let label = match installed {
            None => t("Checking…"),
            Some(true) => t("Installed"),
            Some(false) => t("Install hooks"),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .when(
                self.data.as_ref().is_some_and(|d| !d.is_isolated()),
                |row| {
                    row.child(
                        button(("hooks-install", index), label, theme)
                            .enabled(installed == Some(false))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if installed == Some(false) {
                                    this.change_hooks(agent, true, cx);
                                }
                            })),
                    )
                    // Removal is offered even for a partial install.
                    .child(
                        button(("hooks-remove", index), t("Remove hooks"), theme).on_click(
                            cx.listener(move |this, _, _, cx| this.change_hooks(agent, false, cx)),
                        ),
                    )
                },
            )
            .child(
                button(("hooks-copy-ssh", index), t("Copy for SSH"), theme).on_click(
                    move |_, _, cx| {
                        if let Some((_, text)) = hooks::remote_config(agent) {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                    },
                ),
            )
            .into_any_element()
    }
}
