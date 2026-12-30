use super::*;

impl SettingsPanel {
    /// Put an imported theme in its mode's custom slot and select it.
    pub(super) fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.picker.as_ref().map(|picker| picker.query.entity_id()) else {
            return;
        };
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t("Import theme").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.pop() else {
                return;
            };
            let read = cx
                .background_spawn(async move {
                    // A FIFO or a large file is refused before reading.
                    let small = std::fs::metadata(&path)
                        .is_ok_and(|file| file.is_file() && file.len() <= 8192);
                    let text = small.then(|| std::fs::read_to_string(path).ok()).flatten();
                    theme::parse_file(&text.ok_or(t("Unable to read theme file."))?)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.picker.as_ref().map(|picker| picker.query.entity_id()) != Some(query) {
                    return;
                }
                match read {
                    Ok((value, dark)) => {
                        this.error = None;
                        let settings = &mut cx.global_mut::<Prefs>().settings;
                        if dark {
                            settings.custom_dark = Some(value);
                            settings.appearance_dark = "custom".into();
                        } else {
                            settings.custom_light = Some(value);
                            settings.appearance_light = "custom".into();
                        }
                        let mode = if settings.theme == "system" && system_dark(window) == dark {
                            "system"
                        } else if dark {
                            "dark"
                        } else {
                            "light"
                        };
                        this.set_mode(mode, window, cx);
                    }
                    Err(error) => {
                        this.error = Some(error.into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn export_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prefs = Prefs::get(cx);
        let value = theme::export(&prefs.settings, system_dark(window));
        let home = std::env::var_os("HOME").map_or_else(|| "/".into(), std::path::PathBuf::from);
        let picked = cx.prompt_for_new_path(&home, Some("rakit-theme.json"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let written = cx
                .background_spawn(async move {
                    let text = serde_json::to_string_pretty(&value).ok()?;
                    std::fs::write(path, text).ok()
                })
                .await;
            if written.is_none() {
                let _ = this.update(cx, |this, cx| {
                    this.error = Some("Unable to export the theme.".into());
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
