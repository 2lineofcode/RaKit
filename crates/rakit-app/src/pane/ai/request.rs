use super::*;

impl Pane {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn request_ai(
        &mut self,
        provider: ai::Provider,
        instructions: &'static str,
        details: String,
        tokens: u16,
        timeout: Duration,
        previous: Option<String>,
        manual: Option<(u64, Manual)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(runtime) = crate::runtime::get() else {
            self.composer_error = Some("Unable to start Terminal AI.");
            return;
        };
        let entry = manual.as_ref().map(|(id, _)| *id);
        let project = manual.as_ref().and_then(|(_, request)| {
            request
                .project
                .clone()
                .map(|cwd| (cwd, request.question.clone()))
        });
        // Suggestions keep their strict format; only questions take the user's text.
        let instructions = match &manual {
            Some(_) => crate::ai::with_instructions(instructions, cx),
            None => instructions.to_owned(),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let reader_stop = stop.clone();
        let worker = runtime.spawn(async move {
            let (project_details, sources) = if let Some((cwd, question)) = project {
                tokio::task::spawn_blocking(move || {
                    ai::project_context(&cwd, &question, &reader_stop)
                })
                .await
                .unwrap_or_default()
            } else {
                Default::default()
            };
            let result = provider
                .complete(
                    &instructions,
                    &(project_details + &details),
                    tokens,
                    timeout,
                )
                .await;
            (result, sources)
        });
        let abort = worker.abort_handle();
        let hint = previous.is_some();
        let validation = previous.as_ref().map(|_| {
            let shell = self.terminal.shell_context();
            if shell.remote {
                (shell.remote_catalog, true)
            } else {
                (shell.catalog, false)
            }
        });
        let ui = cx.spawn_in(window, async move |pane, cx| {
            let (result, sources) = worker
                .await
                .unwrap_or((Err("The AI request was cancelled."), Vec::new()));
            let valid = if let (Some((catalog, remote)), Some(previous), Ok(answer)) =
                (validation, previous.as_deref(), &result)
                && let Some(command) = ai::suggestion(&answer.text, previous)
            {
                let command = command.to_owned();
                cx.background_spawn(
                    async move { completion::valid_ai_hint(&catalog, remote, &command) },
                )
                .await
            } else {
                false
            };
            let _ = pane.update_in(cx, |pane, window, cx| {
                pane.ai.pending = None;
                if let Some(previous) = previous {
                    if valid
                        && pane.composer.focus_handle(cx).is_focused(window)
                        && pane.composer.read(cx).value().is_empty()
                        && let Ok(answer) = result
                        && !answer.truncated
                    {
                        pane.ai.offer(&answer.text, &previous);
                    }
                } else if let Some((id, request)) = manual {
                    pane.answer_ai(id, request, result, sources, window, cx);
                }
                cx.notify();
            });
        });
        self.ai.pending = Some(Pending {
            abort,
            stop,
            _ui: ui,
            hint,
            entry,
        });
        cx.notify();
    }

    fn answer_ai(
        &mut self,
        id: u64,
        request: Manual,
        result: Result<ai::Answer, &'static str>,
        sources: Vec<ai::Source>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !request.explain
            && let Ok(answer) = &result
            && !answer.truncated
        {
            if self.ai.exchanges.len() == 3 {
                self.ai.exchanges.pop_front();
            }
            self.ai.exchanges.push_back((
                request.question.clone(),
                bounded(&answer.text, 4096).to_owned(),
            ));
        }
        let Some(ask) = self.history.asks.iter_mut().find(|ask| ask.id == id) else {
            return;
        };
        match result {
            Err(error) if matches!(ask.result, Some(Ok(_))) => self.composer_error = Some(error),
            result => {
                let failed = result.is_err();
                ask.result = Some(result);
                ask.sources = sources;
                // Hand a failed question back, unless something else was typed since.
                if failed && !request.explain && self.composer.read(cx).value().is_empty() {
                    let draft = format!("?? {}", request.question);
                    self.set_draft(&draft, window, cx);
                }
            }
        }
        self.history.rebuild();
        self.history.follow();
    }
}
