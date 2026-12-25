//! Terminal AI provider preferences.

use super::*;
use gpui_kit::component::input::InputEvent;
use rakit_core::settings::AiSettings;

const FIELDS: [(&str, &str, usize); 3] = [
    ("Name", "/ai/name", 128),
    ("Server URL", "/ai/serverUrl", 512),
    ("Model", "/ai/model", 256),
];

pub(super) struct Panel {
    inputs: [Entity<InputState>; 3],
    api_key: Entity<InputState>,
    writing_key: bool,
    status: Option<&'static str>,
    testing: bool,
    abort: Option<tokio::task::AbortHandle>,
    _events: Vec<Subscription>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(abort) = self.abort.take() {
            abort.abort();
        }
    }
}

impl Panel {
    pub(super) fn new(
        settings: &AiSettings,
        window: &mut Window,
        cx: &mut Context<SettingsPanel>,
    ) -> Self {
        let inputs = [&settings.name, &settings.url, &settings.model]
            .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value.clone())));
        let api_key = cx.new(|cx| InputState::new(window, cx).masked(true));
        // As in RaKit, a field saves when Enter is pressed or focus leaves it.
        let done =
            |event: &InputEvent| matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. });
        let mut events: Vec<Subscription> = inputs
            .iter()
            .map(|input| {
                cx.subscribe(input, move |panel, _, event: &InputEvent, cx| {
                    if done(event) {
                        panel.save_http(cx);
                    }
                })
            })
            .collect();
        events.push(cx.subscribe_in(
            &api_key,
            window,
            move |panel, _, event: &InputEvent, window, cx| {
                if done(event) && !panel.ai.api_key.read(cx).value().trim().is_empty() {
                    panel.update_api_key(false, false, window, cx);
                }
            },
        ));
        Self {
            inputs,
            api_key,
            _events: events,
            writing_key: false,
            status: None,
            testing: false,
            abort: None,
        }
    }
}

pub(super) fn append_choices(choices: &mut Vec<Choice>, settings: &AiSettings) {
    choices.extend([
        switch("/ai/enabled", settings.enabled),
        choice(
            "/ai/provider",
            if settings.codex {
                "codexCli"
            } else {
                "openAiCompatible"
            },
            [
                (json!("openAiCompatible"), t("OpenAI-compatible API")),
                (json!("codexCli"), t("Codex CLI (local)")),
            ],
        ),
        choice(
            "/ai/codexReasoningEffort",
            settings.effort.clone(),
            [
                (json!("low"), t("Low")),
                (json!("medium"), t("Medium")),
                (json!("high"), t("High")),
                (json!("xhigh"), t("Extra high")),
                (json!("max"), t("Maximum")),
            ],
        ),
    ]);
    let mut models = choice(
        "/ai/codexModel",
        settings.codex_model.clone(),
        [
            (json!(""), t("Default")),
            (json!("gpt-6-luna"), "GPT-6 Luna"),
            (json!("gpt-6.1-terra"), "GPT-6.1 Terra"),
            (json!("gpt-6.2-sol"), "GPT-6.2 Sol"),
            (json!("gpt-6.3-astra"), "GPT-6.3 Astra"),
        ],
    );
    if !models
        .options
        .iter()
        .any(|(value, _)| *value == models.value)
    {
        models
            .options
            .push((models.value.clone(), settings.codex_model.clone()));
    }
    choices.push(models);
}

impl SettingsPanel {
    pub(super) fn write_ai(&mut self, changes: Vec<(String, Value)>, cx: &mut Context<Self>) {
        if Prefs::get(cx).saving_settings {
            return;
        }
        let Some(data) = self.data.clone().filter(DataDir::is_isolated) else {
            self.error = Some(t(READ_ONLY).into());
            cx.notify();
            return;
        };
        self.ai.status = None;
        cx.global_mut::<Prefs>().saving_settings = true;
        let task = cx.background_spawn(async move {
            settings::update_many(
                &data,
                changes
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.clone()))
                    .collect(),
            )
        });
        let panel = cx.entity();
        cx.spawn(async move |_, cx| {
            let updated = task.await;
            cx.update(|cx| {
                cx.global_mut::<Prefs>().saving_settings = false;
                panel.update(cx, |panel, cx| {
                    panel.applied(updated, cx);
                });
            });
        })
        .detach();
    }

    fn http_draft(&self, cx: &App) -> Result<AiSettings, &'static str> {
        let [name, url, model] = self
            .ai
            .inputs
            .each_ref()
            .map(|field| field.read(cx).value().trim().to_owned());
        if [&name, &url, &model]
            .into_iter()
            .zip(FIELDS)
            .any(|(text, (_, _, max))| text.len() > max || text.chars().any(char::is_control))
        {
            return Err("Invalid Terminal AI settings.");
        }
        let mut settings = Prefs::get(cx).settings.ai.clone();
        settings.name = name;
        settings.url = url;
        settings.model = model;
        Ok(settings)
    }

    fn save_http(&mut self, cx: &mut Context<Self>) {
        match self.http_draft(cx) {
            Ok(settings) => {
                let saved = &Prefs::get(cx).settings.ai;
                if settings.name == saved.name
                    && settings.url == saved.url
                    && settings.model == saved.model
                {
                    return;
                }
                if !settings.url.is_empty()
                    && let Err(error) = crate::pane::terminal_ai_provider(&settings, cx)
                {
                    self.error = Some(t(error).into());
                    cx.notify();
                    return;
                }
                self.write_ai(
                    FIELDS
                        .into_iter()
                        .zip([settings.name, settings.url, settings.model])
                        .map(|((_, key, _), value)| (key.to_owned(), json!(value)))
                        .collect(),
                    cx,
                );
            }
            Err(error) => {
                self.error = Some(t(error).into());
                cx.notify();
            }
        }
    }

    fn update_api_key(
        &mut self,
        remove: bool,
        then_test: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ai.writing_key || Prefs::get(cx).saving_settings {
            return;
        }
        let url = self.ai.inputs[1].read(cx).value();
        let saved = &Prefs::get(cx).settings.ai.url;
        let account = rakit_terminal::ai::Provider::http_account(saved);
        if url.trim() != saved || account.is_err() {
            self.ai.status = Some(t("Save a valid server URL first."));
            cx.notify();
            return;
        }
        let Ok(account) = account else {
            return;
        };
        let key = (!remove)
            .then(|| zeroize::Zeroizing::new(self.ai.api_key.read(cx).value().trim().to_owned()));
        if key.as_ref().is_some_and(|key| key.is_empty()) {
            return;
        }
        self.ai.writing_key = true;
        self.ai.status = None;
        self.ai
            .api_key
            .update(cx, |input, cx| input.set_value("", window, cx));
        let task = cx.background_spawn(async move {
            crate::ai_keychain::update(&account, key.as_ref().map(|key| key.as_str()))
        });
        cx.spawn(async move |panel, cx| {
            let result = task.await;
            let _ = panel.update(cx, |panel, cx| {
                panel.ai.writing_key = false;
                panel.ai.status = Some(t(match result {
                    Ok(()) if remove => "API key removed from macOS Keychain.",
                    Ok(()) => "API key saved in macOS Keychain.",
                    Err(error) => error,
                }));
                if then_test && result.is_ok() {
                    panel.run_test(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A key still in its field is saved before the test uses it.
    fn test_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = !self.ai.api_key.read(cx).value().trim().is_empty();
        if typed && !Prefs::get(cx).settings.ai.codex {
            self.update_api_key(false, true, window, cx);
        } else {
            self.run_test(cx);
        }
    }

    fn run_test(&mut self, cx: &mut Context<Self>) {
        if self.ai.testing || self.ai.writing_key {
            return;
        }
        let settings = Prefs::get(cx).settings.ai.clone();
        let provider = if settings.codex {
            crate::pane::terminal_ai_provider(&settings, cx)
        } else {
            self.http_draft(cx)
                .and_then(|draft| crate::pane::terminal_ai_provider(&draft, cx))
        };
        let provider = match provider {
            Ok(provider) => provider,
            Err(error) => {
                self.ai.status = Some(t(error));
                cx.notify();
                return;
            }
        };
        let Some(runtime) = crate::pane::terminal_ai_runtime() else {
            self.ai.status = Some(t("Unable to start Terminal AI."));
            cx.notify();
            return;
        };
        let success = if settings.codex {
            "Codex CLI is signed in."
        } else if self.ai.inputs[2].read(cx).value().trim().is_empty() {
            "AI server is reachable."
        } else {
            "AI server is reachable and the model is available."
        };
        self.ai.testing = true;
        let task = runtime.spawn(provider.test_connection());
        self.ai.abort = Some(task.abort_handle());
        cx.spawn(async move |panel, cx| {
            let result = task.await.unwrap_or(Err("The AI request was cancelled."));
            let _ = panel.update(cx, |panel, cx| {
                panel.ai.testing = false;
                panel.ai.abort = None;
                panel.ai.status = Some(t(result.err().unwrap_or(success)));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn ai_page(
        &mut self,
        choices: &[Choice],
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let mut rows = vec![
            self.row(
                theme,
                t("Enable AI integration"),
                t("Use your AI provider in Terminal, Notes, and the SQL editor."),
                self.check(choices, "/ai/enabled", theme, cx),
                cx,
            ),
            self.row(
                theme,
                t("Provider"),
                "",
                self.select(choices, "/ai/provider", 210., theme, cx),
                cx,
            ),
        ];
        if Prefs::get(cx).settings.ai.codex {
            rows.extend([
                self.row(
                    theme,
                    t("Model"),
                    "",
                    self.select(choices, "/ai/codexModel", 180., theme, cx),
                    cx,
                ),
                self.row(
                    theme,
                    t("Reasoning effort"),
                    "",
                    self.select(choices, "/ai/codexReasoningEffort", 140., theme, cx),
                    cx,
                ),
            ]);
        } else {
            let url = self.ai.inputs[1].read(cx).value();
            let saved = &Prefs::get(cx).settings.ai.url;
            let key_note = if !saved.is_empty() && url.trim() == saved {
                t("Optional. Saved in macOS Keychain for this server.")
            } else {
                t("Enter a valid server URL first.")
            };
            rows.extend(
                FIELDS
                    .iter()
                    .zip(self.ai.inputs.clone())
                    .map(|((label, _, _), input)| {
                        let label = t(label);
                        self.row(
                            theme,
                            label,
                            "",
                            field(&input, label, theme, window, cx)
                                .w(px(210.))
                                .into_any_element(),
                            cx,
                        )
                    }),
            );
            rows.push(
                self.row(
                    theme,
                    t("API key"),
                    key_note,
                    field(&self.ai.api_key, t("API key"), theme, window, cx)
                        .w(px(210.))
                        .into_any_element(),
                    cx,
                ),
            );
        }
        let settings = &Prefs::get(cx).settings.ai;
        let removable = !settings.codex && !settings.url.is_empty();
        rows.push(
            self.row(
                theme,
                t("Test connection"),
                self.ai.status.unwrap_or(""),
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        button(
                            "test-ai",
                            if self.ai.testing {
                                t("Testing connection…")
                            } else {
                                t("Test connection")
                            },
                            theme,
                        )
                        .on_click(cx.listener(|panel, _, window, cx| panel.test_ai(window, cx))),
                    )
                    .when(removable, |actions| {
                        actions.child(
                            button("remove-ai-key", t("Remove saved API key"), theme).on_click(
                                cx.listener(|panel, _, window, cx| {
                                    panel.update_api_key(true, false, window, cx)
                                }),
                            ),
                        )
                    })
                    .into_any_element(),
                cx,
            ),
        );
        vec![section(theme, "lightbulb", t("AI Integration"), rows)]
    }
}
