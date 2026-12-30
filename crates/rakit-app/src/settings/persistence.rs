//! Validate pending edits, save them in the background and apply preferences.

use super::*;

impl SettingsPanel {
    pub(super) fn set(&mut self, pointer: &str, value: Value, cx: &mut Context<Self>) {
        if pointer == ai::PRESET {
            return self.apply_preset(value.as_str().unwrap_or_default(), cx);
        }
        let settings = &Prefs::get(cx).settings;
        let hotkey = match pointer {
            HOTKEY => value.as_str().map(str::to_owned),
            "/terminal/quake/enabled" if value == json!(true) => {
                Some(settings.quake_shortcut.clone())
            }
            _ => None,
        };
        if let Some(hotkey) = hotkey
            && !crate::quake::available(&hotkey, cx)
        {
            self.error =
                Some(t("Quake hotkey is unavailable. Choose a different shortcut.").into());
            // Put the control back on the value that stays in effect.
            cx.update_global::<Prefs, _>(|_, _| {});
            cx.notify();
            return;
        }
        if pointer.starts_with("/ai/") {
            self.write_ai(vec![(pointer.to_owned(), value)], cx);
        } else {
            self.write(vec![(pointer, value)], cx, |_, _| {});
        }
    }

    /// Save changes off the main thread, then apply them. `saved` runs on success.
    pub(super) fn write(
        &mut self,
        changes: Vec<(&str, Value)>,
        cx: &mut Context<Self>,
        saved: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let changes: Vec<_> = changes
            .into_iter()
            .map(|(pointer, value)| (pointer.to_owned(), value))
            .collect();
        self.commit(
            move |data| {
                settings::update_many(
                    data,
                    changes
                        .iter()
                        .map(|(pointer, value)| (pointer.as_str(), value.clone()))
                        .collect(),
                )
            },
            cx,
            saved,
        );
    }

    fn commit(
        &mut self,
        write: impl FnOnce(&DataDir) -> Result<Settings, &'static str> + Send + 'static,
        cx: &mut Context<Self>,
        saved: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let Some(data) = self.data.clone().filter(DataDir::is_writable) else {
            self.error = Some(READ_ONLY.into());
            // Put controls back on the value that stays in effect.
            cx.update_global::<Prefs, _>(|_, _| {});
            cx.notify();
            return;
        };
        let panel = cx.entity();
        crate::prefs::write_settings(data, write, cx, move |result, settings, cx| {
            panel.update(cx, |this, cx| {
                this.applied(result, settings, cx);
                if result.is_ok() {
                    saved(this, cx);
                }
            });
        });
    }

    fn applied(
        &mut self,
        result: Result<(), &'static str>,
        settings: Option<Settings>,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        self.error = result.err().map(Into::into);
        if let Some(updated) = settings {
            let language_changed = Prefs::get(cx).settings.language != updated.language;
            i18n::set_language(i18n::Language::from_code(&updated.language));
            cx.global_mut::<Prefs>().settings = updated;
            if language_changed {
                cx.refresh_windows();
            }
            cx.emit(Event::Changed);
        }
    }

    pub(super) fn restore(&mut self, cx: &mut Context<Self>) {
        self.confirm_restore = false;
        let photo = Prefs::get(cx).settings.background_image.clone();
        self.commit(settings::restore, cx, move |_, cx| {
            if let Some(photo) = photo {
                crate::background::discard(photo, cx);
            }
        });
    }

    pub(super) fn clear_trace_history(&mut self, cx: &mut Context<Self>) {
        self.confirm_clear_trace = false;
        cx.notify();
        let Some(data) = self.data.clone() else {
            self.error = Some(READ_ONLY.into());
            return;
        };
        let done =
            cx.background_spawn(
                async move { rakit_network::traceroute::remove_history(&data, None) },
            );
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                match done {
                    Ok(()) => cx.emit(Event::Changed),
                    Err(error) => this.error = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn save_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let changes = self.typed_changes(window, cx);
        if !changes.is_empty() {
            self.write(changes, cx, |_, _| {});
        }
    }

    /// Fields edited but not yet left. An invalid value is put back, as on blur.
    pub(super) fn typed_changes(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(&'static str, Value)> {
        let settings = Prefs::get(cx).settings.clone();
        let mut changes = Vec::new();
        for (field, input) in NUMBERS.iter().zip(&self.numbers) {
            let text = input.read(cx).value().to_string();
            let current = field.text(&settings);
            if text == current {
                continue;
            }
            match field.parse(&text) {
                Some(value) => changes.push((field.pointer, value)),
                None => input.update(cx, |input, cx| input.set_value(current, window, cx)),
            }
        }
        let words = self.words.read(cx).value().to_string();
        if words != settings.word_chars
            && words.len() <= 256
            && !words.chars().any(|c| c.is_control() && !c.is_whitespace())
        {
            changes.push(("/terminal/wordCharAllowlist", words.into()));
        }
        let agents = self.agents.read(cx).value().to_string();
        if agents != settings.agent_commands
            && agents.len() <= 256
            && !agents.chars().any(char::is_control)
        {
            changes.push(("/terminal/agentCommands", agents.into()));
        }
        changes
    }
}
