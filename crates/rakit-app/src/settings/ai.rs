//! Terminal AI provider preferences.

use super::*;
use gpui_kit::component::input::InputEvent;
use rakit_core::settings::{
    AI_ASK, AI_COMMIT, AI_INSTRUCTIONS, AI_INSTRUCTIONS_LIMIT, AI_NOTES, AI_SQL, AI_SUGGESTIONS,
    AiFeatures, AiSettings,
};

const FIELDS: [(&str, &str, usize); 3] = [
    ("Name", "/ai/name", 128),
    ("Server URL", "/ai/serverUrl", 512),
    ("Model", "/ai/model", 256),
];

/// Not a saved preference: picking one writes the name, address and model.
pub(super) const PRESET: &str = "/ai/preset";
/// Name, base address and default model of common OpenAI-compatible servers.
const PRESETS: [(&str, &str, &str); 10] = [
    (
        "AgnesAI",
        "https://apihub.agnes-ai.com/v1/chat/completions",
        "agnes-3.0-flash",
    ),
    ("OpenAI", "https://api.openai.com/v1", ""),
    ("Anthropic", "https://api.anthropic.com/v1", ""),
    (
        "Google Gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
        "",
    ),
    ("OpenRouter", "https://openrouter.ai/api/v1", ""),
    ("Groq", "https://api.groq.com/openai/v1", ""),
    ("DeepSeek", "https://api.deepseek.com/v1", ""),
    ("Mistral", "https://api.mistral.ai/v1", ""),
    ("Ollama", "http://localhost:11434/v1", ""),
    ("LM Studio", "http://localhost:1234/v1", ""),
];

/// The models last listed, and the address they came from.
#[derive(Default)]
struct Models {
    url: String,
    names: Vec<String>,
}

impl Global for Models {}

pub(super) struct Panel {
    inputs: [Entity<InputState>; 3],
    api_key: Entity<InputState>,
    instructions: Entity<InputState>,
    writing_key: bool,
    loading_models: bool,
    /// Whether a key is saved for this address; unknown until read.
    key_saved: Option<(String, bool)>,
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
        let own = Prefs::get(cx).settings.ai_features.instructions.clone();
        let instructions = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("Answer in Indonesian, keep it short…"))
                .default_value(own)
        });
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
        events.push(cx.subscribe(
            &instructions,
            move |panel, input, event: &InputEvent, cx| {
                if !done(event) {
                    return;
                }
                let text = input.read(cx).value().trim().to_owned();
                if text == Prefs::get(cx).settings.ai_features.instructions {
                    return;
                }
                if text.len() > AI_INSTRUCTIONS_LIMIT || text.chars().any(char::is_control) {
                    panel.error = Some(t("These instructions are too long.").into());
                    cx.notify();
                } else {
                    panel.write_ai(vec![(AI_INSTRUCTIONS.to_owned(), json!(text))], cx);
                }
            },
        ));
        Self {
            inputs,
            api_key,
            instructions,
            loading_models: false,
            key_saved: None,
            _events: events,
            writing_key: false,
            status: None,
            testing: false,
            abort: None,
        }
    }
}

pub(super) fn append_choices(
    choices: &mut Vec<Choice>,
    settings: &AiSettings,
    features: &AiFeatures,
    cx: &App,
) {
    let preset = PRESETS
        .iter()
        .find(|(_, url, _)| *url == settings.url)
        .map_or("", |(_, url, _)| url);
    let mut presets = choice(PRESET, preset, [(json!(""), t("Custom"))]);
    presets
        .options
        .extend(PRESETS.map(|(name, url, _)| (json!(url), name.to_owned())));
    choices.push(presets);
    if let Some(models) = cx
        .try_global::<Models>()
        .filter(|models| models.url == settings.url && !models.names.is_empty())
    {
        choices.push(Choice {
            id: "ai-model-list",
            pointer: "/ai/model",
            value: settings.model.clone().into(),
            options: models
                .names
                .iter()
                .map(|name| (json!(name), name.clone()))
                .collect(),
        });
    }
    choices.extend([
        switch(AI_SUGGESTIONS, features.suggestions),
        switch(AI_ASK, features.ask),
        switch(AI_NOTES, features.notes),
        switch(AI_SQL, features.sql),
        switch(AI_COMMIT, features.commit),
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
    /// Keep the fields in step with preferences changed by a preset or a list.
    pub(super) fn sync_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = Prefs::get(cx).settings.clone();
        let fields = [
            (&self.ai.inputs[0], settings.ai.name),
            (&self.ai.inputs[1], settings.ai.url),
            (&self.ai.inputs[2], settings.ai.model),
            (&self.ai.instructions, settings.ai_features.instructions),
        ]
        .map(|(input, text)| (input.clone(), text));
        for (input, text) in fields {
            if input.read(cx).value() != text.as_str() && !input.focus_handle(cx).is_focused(window)
            {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        self.check_key(cx);
    }

    pub(super) fn apply_preset(&mut self, url: &str, cx: &mut Context<Self>) {
        let Some((name, url, model)) = PRESETS.iter().find(|preset| preset.1 == url) else {
            return;
        };
        self.write_ai(
            vec![
                ("/ai/name".to_owned(), json!(name)),
                ("/ai/serverUrl".to_owned(), json!(url)),
                ("/ai/model".to_owned(), json!(model)),
            ],
            cx,
        );
    }

    /// Read off the main thread whether the saved address has a key.
    fn check_key(&mut self, cx: &mut Context<Self>) {
        let url = Prefs::get(cx).settings.ai.url.clone();
        if self
            .ai
            .key_saved
            .as_ref()
            .is_some_and(|(known, _)| *known == url)
        {
            return;
        }
        let Ok(account) = rakit_terminal::ai::Provider::http_account(&url) else {
            self.ai.key_saved = None;
            return;
        };
        self.ai.key_saved = Some((url.clone(), false));
        let task = cx.background_spawn(async move {
            crate::ai_key::get(&account).is_ok_and(|key| key.is_some())
        });
        cx.spawn(async move |panel, cx| {
            let saved = task.await;
            let _ = panel.update(cx, |panel, cx| {
                panel.ai.key_saved = Some((url, saved));
                cx.notify();
            });
        })
        .detach();
    }

    fn load_models(&mut self, cx: &mut Context<Self>) {
        if self.ai.loading_models || self.ai.writing_key {
            return;
        }
        let url = Prefs::get(cx).settings.ai.url.clone();
        let provider = self
            .http_draft(cx)
            .and_then(|draft| crate::pane::terminal_ai_provider(&draft, cx));
        let started = provider.and_then(|provider| {
            let runtime =
                crate::pane::terminal_ai_runtime().ok_or("Unable to start Terminal AI.")?;
            Ok(runtime.spawn(provider.models()))
        });
        let task = match started {
            Ok(task) => task,
            Err(error) => {
                self.ai.status = Some(t(error));
                cx.notify();
                return;
            }
        };
        self.ai.loading_models = true;
        self.ai.abort = Some(task.abort_handle());
        cx.spawn(async move |panel, cx| {
            let result = task.await.unwrap_or(Err("The AI request was cancelled."));
            let _ = panel.update(cx, |panel, cx| {
                panel.ai.loading_models = false;
                panel.ai.abort = None;
                match result {
                    Ok(names) => {
                        panel.ai.status = Some(t("Choose a model from the list."));
                        cx.set_global(Models { url, names });
                    }
                    Err(error) => panel.ai.status = Some(t(error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn write_ai(&mut self, changes: Vec<(String, Value)>, cx: &mut Context<Self>) {
        self.ai.status = None;
        let changes = changes
            .iter()
            .map(|(key, value)| (key.as_str(), value.clone()))
            .collect();
        self.write(changes, cx, |_, _| {});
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
        if self.ai.writing_key {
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
            crate::ai_key::update(&account, key.as_ref().map(|key| key.as_str()))
        });
        cx.spawn(async move |panel, cx| {
            let result = task.await;
            let _ = panel.update(cx, |panel, cx| {
                panel.ai.writing_key = false;
                panel.ai.key_saved = None;
                panel.check_key(cx);
                panel.ai.status = Some(t(match result {
                    Ok(()) if remove => "API key removed.",
                    Ok(()) => "API key saved.",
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
        self.check_key(cx);
        let settings = Prefs::get(cx).settings.ai.clone();
        let wide = 260.;
        let mut provider = vec![
            self.row(
                theme,
                t("Enable AI integration"),
                t("Use your AI provider in Terminal, Notes, Git, and the SQL editor."),
                self.check(choices, "/ai/enabled", theme, cx),
                cx,
            ),
            self.row(
                theme,
                t("Provider"),
                "",
                self.select(choices, "/ai/provider", wide, theme, cx),
                cx,
            ),
        ];
        if settings.codex {
            provider.extend([
                self.row(
                    theme,
                    t("Model"),
                    "",
                    self.select(choices, "/ai/codexModel", wide, theme, cx),
                    cx,
                ),
                self.row(
                    theme,
                    t("Reasoning effort"),
                    "",
                    self.select(choices, "/ai/codexReasoningEffort", wide, theme, cx),
                    cx,
                ),
            ]);
        } else {
            provider.push(self.row(
                theme,
                t("Preset"),
                t("Fills in the server address."),
                self.select(choices, PRESET, wide, theme, cx),
                cx,
            ));
            for ((label, _, _), input) in FIELDS.iter().zip(self.ai.inputs.clone()).skip(1).take(1)
            {
                let label = t(label);
                let control = field(&input, label, theme, window, cx)
                    .w(px(wide))
                    .into_any_element();
                provider.push(self.row(theme, label, "", control, cx));
            }
            let model = field(&self.ai.inputs[2], t("Model"), theme, window, cx)
                .w(px(wide))
                .into_any_element();
            provider.push(self.row(theme, t("Model"), "", model, cx));
            let list = div()
                .flex()
                .gap(px(6.))
                .children(
                    choices
                        .iter()
                        .any(|choice| choice.id == "ai-model-list")
                        .then(|| self.select(choices, "ai-model-list", wide, theme, cx)),
                )
                .child(
                    button(
                        "load-ai-models",
                        if self.ai.loading_models {
                            t("Loading…")
                        } else {
                            t("Load models")
                        },
                        theme,
                    )
                    .on_click(cx.listener(|panel, _, _, cx| panel.load_models(cx))),
                )
                .into_any_element();
            provider.push(self.row(theme, t("Available models"), "", list, cx));
            let url = self.ai.inputs[1].read(cx).value();
            let note = match &self.ai.key_saved {
                Some((saved, true)) if url.trim() == saved => t("A key is saved for this server."),
                Some((saved, false)) if url.trim() == saved => t(if cfg!(target_os = "linux") {
                    "Optional. Saved in a private file on this computer for this server."
                } else {
                    "Optional. Saved in a private file on this Mac for this server."
                }),
                _ => t("Enter a valid server URL first."),
            };
            let removable =
                matches!(&self.ai.key_saved, Some((saved, true)) if url.trim() == saved);
            let remove = removable
                .then(|| {
                    crate::ui::icon_button(
                        "remove-ai-key",
                        "trash",
                        t("Remove saved API key"),
                        theme,
                    )
                    .size(px(crate::ui::COMPACT_HEIGHT))
                    .tab_index(0)
                    .on_click(cx.listener(|panel, _, window, cx| {
                        panel.update_api_key(true, false, window, cx)
                    }))
                    .into_any_element()
                })
                .into_iter()
                .collect();
            let key = crate::ui::text_field(
                &self.ai.api_key,
                t("API key"),
                None,
                remove,
                window,
                cx,
                theme,
            )
            .w(px(wide))
            .max_w(relative(0.56))
            .into_any_element();
            provider.push(self.row(theme, t("API key"), note, key, cx));
        }
        let test = button(
            "test-ai",
            if self.ai.testing {
                t("Testing connection…")
            } else {
                t("Test connection")
            },
            theme,
        )
        .on_click(cx.listener(|panel, _, window, cx| panel.test_ai(window, cx)))
        .into_any_element();
        provider.push(self.row(
            theme,
            t("Test connection"),
            self.ai.status.unwrap_or(""),
            test,
            cx,
        ));
        let features = [
            (
                AI_SUGGESTIONS,
                "Command suggestions",
                "Suggest the next command in the terminal.",
            ),
            (
                AI_ASK,
                "Ask AI and Explain error",
                "Questions about the terminal and its output.",
            ),
            (
                AI_COMMIT,
                "AI commit messages",
                "Draft a commit message from staged changes in Git.",
            ),
            (AI_NOTES, "AI in Notes", "Write and rewrite note text."),
            (AI_SQL, "AI in the SQL editor", "Write and explain queries."),
        ]
        .into_iter()
        .map(|(path, label, note)| {
            let toggle = self.check(choices, path, theme, cx);
            let toggle = disabled(toggle, !settings.enabled);
            let note = if path == AI_SUGGESTIONS && !Prefs::get(cx).settings.autosuggestions {
                "Turn on Autosuggestions in Terminal › Input."
            } else {
                note
            };
            self.row(theme, t(label), t(note), toggle, cx)
        })
        .collect();
        let own = field(
            &self.ai.instructions,
            t("Custom instructions"),
            theme,
            window,
            cx,
        )
        .w(px(wide))
        .into_any_element();
        let answers = vec![self.row(
            theme,
            t("Custom instructions"),
            t("Added to questions, Notes and SQL requests."),
            own,
            cx,
        )];
        vec![
            section(theme, "lightbulb", t("AI Integration"), provider),
            section(theme, "list", t("Features"), features),
            section(theme, "pencil", t("Answers"), answers),
        ]
    }
}
