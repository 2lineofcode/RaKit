use super::*;

impl Ai {
    pub(super) fn offer(&mut self, answer: &str, previous: &str) {
        self.suggestions.clear();
        self.selected = 0;
        let Some(command) = ai::suggestion(answer, previous) else {
            return;
        };
        let command = command
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let key = match ai::command_context(&command).as_deref() {
            Some("git status") => "git status",
            Some("git diff --cached") => "git diff --cached",
            _ => &command,
        };
        if self
            .recent
            .iter()
            .any(|item| item.context == key || item.offered.as_deref() == Some(key))
        {
            return;
        }
        if let Some(latest) = self.recent.back_mut() {
            latest.offered = Some(key.to_owned());
            self.suggestions.push(command);
        }
    }
}

impl Pane {
    pub(in crate::pane) fn ai_suggestion(&self) -> Option<String> {
        let shell = self.terminal.shell_context();
        (!shell.busy && self.ai.scope == Scope::from_shell(&shell))
            .then(|| self.ai.suggestions.get(self.ai.selected).cloned())
            .flatten()
    }

    pub(in crate::pane) fn hint_position(&self) -> Option<(usize, usize)> {
        let count = self.ai.suggestions.len();
        (count > 1).then_some((self.ai.selected + 1, count))
    }

    pub(in crate::pane) fn cycle_hint(&mut self, previous: bool, cx: &mut Context<Self>) -> bool {
        if self.hint_position().is_none()
            || !self.composer.read(cx).value().is_empty()
            || self.ghost(cx).is_none()
        {
            return false;
        }
        let count = self.ai.suggestions.len();
        self.ai.selected = (self.ai.selected + if previous { count - 1 } else { 1 }) % count;
        cx.notify();
        true
    }

    pub(in crate::pane) fn queue_ai_hint(
        &mut self,
        command: &str,
        cwd: Option<&str>,
        shell: &ShellContext,
        cx: &mut Context<Self>,
    ) {
        self.cancel_ai_hint();
        let scope = Scope::from_shell(shell);
        self.reset_ai(scope);
        let Some(scope) = &self.ai.scope else { return };
        if Some(scope.cwd.as_str()) != cwd || !storable(command) {
            return;
        }
        let Some(exit) = shell.exit_status else {
            return;
        };
        if Prefs::get(cx).settings.autosuggestions {
            let remote = shell.remote;
            let catalog = if remote {
                &shell.remote_catalog
            } else {
                &shell.catalog
            }
            .clone();
            let history = self.hint_history(cx);
            let block = (exit != 0)
                .then(|| self.terminal.blocks().pop())
                .flatten()
                .filter(|b| b.remote_session == scope.remote && b.cwd.as_deref() == cwd);
            let command = command.to_owned();
            self.ai.local_hints = Some(cx.spawn(async move |pane, cx| {
                let result = cx
                    .background_spawn(async move {
                        completion::command_hints(
                            &catalog,
                            remote,
                            &command,
                            exit,
                            &history,
                            block.as_deref(),
                        )
                    })
                    .await;
                let _ = pane.update(cx, |pane, cx| {
                    pane.ai.local_hints = None;
                    if !result.is_empty() {
                        pane.ai.queued = false;
                        pane.ai.suggestions = result;
                    }
                    cx.notify();
                });
            }));
        }
        let Some(context) = ai::command_context(command) else {
            return;
        };
        if self.ai.recent.len() == 5 {
            self.ai.recent.pop_front();
        }
        self.ai.recent.push_back(RecentCommand {
            context,
            exit,
            offered: None,
        });
        self.ai.queued = Prefs::get(cx).settings.ai.enabled
            && Prefs::get(cx).settings.ai_features.suggestions
            || std::env::var("RAKIT_TERMINAL_AI_HINTS").as_deref() == Ok("1");
    }

    pub(in crate::pane) fn update_ai(
        &mut self,
        shell: &ShellContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = if self.shell_mode() || self.terminal.is_ssh() && !shell.remote {
            None
        } else {
            Scope::from_shell(shell)
        };
        self.reset_ai(scope);
        if self.ai.local_hints.is_some()
            || !std::mem::take(&mut self.ai.queued)
            || !self.composer_ready()
            || !self.composer.focus_handle(cx).is_focused(window)
            || !self.composer.read(cx).value().is_empty()
            || !Prefs::get(cx).settings.autosuggestions
            || self.ai.pending.is_some()
        {
            return;
        }
        let (Ok(provider), Some(scope), Some(latest)) =
            (provider(cx), &self.ai.scope, self.ai.recent.back())
        else {
            return;
        };
        let mut details = scope.environment().to_owned();
        for item in &self.ai.recent {
            details.push_str(&format!("{} (exit {})\n", item.context, item.exit));
            if let Some(offered) = item.offered.as_deref().and_then(ai::command_context) {
                details.push_str(&format!("Already suggested: {offered}\n"));
            }
        }
        let previous = &latest.context;
        if let Some(block) = self.history.blocks.last()
            && block.remote_session == scope.remote
            && block.cwd.as_ref() == Some(&scope.cwd)
            && block.exit_status == Some(latest.exit)
            && ai::command_context(&block.command).as_deref() == Some(previous)
        {
            for fact in ai::output_facts(block, previous, latest.exit) {
                details.push_str(fact);
                details.push('\n');
            }
        }
        let previous = previous.clone();
        self.request_ai(
            provider,
            HINT,
            details,
            80,
            Duration::from_secs(15),
            Some(previous),
            None,
            window,
            cx,
        );
    }
}
