use super::*;

impl Pane {
    /// Intercept the exact composer prefix even when configuration is missing.
    pub(in crate::pane) fn ask_ai(
        &mut self,
        draft: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(question) = draft.strip_prefix("?? ") else {
            return false;
        };
        if !ai::valid_question(question) {
            self.composer_error = Some("Enter a question up to 4 KiB.");
            return true;
        }
        if !self.composer_ready() || self.ai.scope.is_none() {
            self.composer_error = Some("Ask AI requires an integrated shell prompt.");
            return true;
        }
        if let Err(error) = ask_provider(cx) {
            self.composer_error = Some(error);
            return true;
        }
        if self.asking() {
            self.composer_error = Some("An AI question is already pending in this pane.");
            return true;
        }
        self.cancel_ai_hint();
        let request = Manual {
            question: question.trim().to_owned(),
            excerpt: String::new(),
            exit: None,
            explain: false,
            project: self
                .ai
                .scope
                .as_ref()
                .filter(|scope| self.ai.context && self.ai.share_project && scope.remote == 0)
                .map(|scope| scope.cwd.clone()),
            remote: self
                .ai
                .scope
                .as_ref()
                .is_some_and(|scope| scope.remote != 0),
        };
        let scope = self.ai.scope.as_ref();
        let block = self
            .ai
            .context
            .then(|| self.history.blocks.last())
            .flatten()
            .filter(|block| {
                scope.is_some_and(|scope| {
                    block.remote_session == scope.remote && block.cwd.as_ref() == Some(&scope.cwd)
                }) && block.exit_status.is_some()
                    && storable(&block.command)
            })
            .cloned();
        self.set_draft("", window, cx);
        if let Some(block) = block {
            self.review_ai(request, &block, None, window, cx);
        } else {
            self.send_manual_ai(request, None, window, cx);
        }
        true
    }

    pub(in crate::pane) fn explain_ai(
        &mut self,
        block: &Block,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = ask_provider(cx) {
            self.composer_error = Some(error);
            cx.notify();
            return;
        }
        let request = Manual {
            question: "Explain this error.".into(),
            excerpt: String::new(),
            exit: block.exit_status,
            explain: true,
            project: None,
            remote: block.remote_session != 0,
        };
        let selected = self.selected_text();
        self.review_ai(request, block, selected, window, cx);
    }

    fn review_ai(
        &mut self,
        mut request: Manual,
        block: &Block,
        selection: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let output = selection.unwrap_or_else(|| block.output());
        let command = bounded(&block.command, 1024);
        let end = output.ceil_char_boundary(output.len().saturating_sub(4095 - command.len()));
        let excerpt = format!("{command}\n{}", &output[end..]).replace(
            |ch: char| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'),
            "",
        );
        request.exit = block.exit_status;
        self.cancel_question();
        self.ai.pending = None;
        let editor = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx).auto_grow(2, 5);
            input.set_value(excerpt, window, cx);
            input
        });
        self.ai.review = Some((request, editor.clone()));
        editor.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn send_manual_ai(
        &mut self,
        request: Manual,
        retry: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.asking() {
            return;
        }
        let Ok(provider) = ask_provider(cx) else {
            return;
        };
        let mut details = if request.remote {
            "Remote SSH terminal; host OS is unknown.\n".to_owned()
        } else {
            LOCAL_TERMINAL.to_owned()
        };
        if request.project.is_some() {
            for item in self.ai.recent.iter().rev().take(4) {
                details.push_str(&format!(
                    "Recent command: {} (exit {})\n",
                    item.context, item.exit
                ));
            }
        }
        if self.ai.context && !request.explain {
            for (question, answer) in &self.ai.exchanges {
                details.push_str(&format!(
                    "Earlier question: {question}\nEarlier answer: {answer}\n"
                ));
            }
        }
        if !request.excerpt.is_empty() {
            details.push_str(&format!(
                "Exit code: {:?}\nReviewed transcript:\n{}\n",
                request.exit, request.excerpt
            ));
        }
        details.push_str(&format!("Question: {}", request.question));
        let tokens = if request.explain {
            768
        } else if retry.is_some() {
            4096
        } else {
            2048
        };
        let instructions = if request.explain { EXPLAIN } else { ASK };
        self.ai.review = None;
        let entry = match retry {
            Some(id) => {
                let Some(ask) = self.history.asks.iter_mut().find(|ask| ask.id == id) else {
                    return;
                };
                // A cut-off answer stays on screen until its retry arrives.
                if matches!(ask.result, Some(Err(_))) {
                    ask.result = None;
                }
                id
            }
            None => {
                self.ai.last_entry += 1;
                self.history.asks.push(Entry {
                    id: self.ai.last_entry,
                    after: self.history.blocks.last().map(|block| block.id),
                    height: px(0.),
                    scope: self.ai.scope.clone(),
                    request: request.clone(),
                    result: None,
                    sources: Vec::new(),
                    show_sources: false,
                });
                self.ai.last_entry
            }
        };
        self.history.rebuild();
        self.history.jump_to_bottom();
        self.request_ai(
            provider,
            instructions,
            details,
            tokens,
            Duration::from_secs(25),
            None,
            Some((entry, request)),
            window,
            cx,
        );
    }
}
