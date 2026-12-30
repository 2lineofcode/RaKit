use super::*;

fn prepare_file(path: PathBuf) -> Result<(PathBuf, String), &'static str> {
    let path = path
        .canonicalize()
        .ok()
        .filter(|path| path.is_file())
        .ok_or("Database file is unavailable. Locate it again.")?;
    if !path.to_str().is_some_and(|path| path.len() <= 4096) {
        return Err("Unsupported database file path.");
    }
    let name = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|name| {
            !name.trim().is_empty() && name.len() <= 255 && !name.chars().any(char::is_control)
        })
        .unwrap_or(DRIVER)
        .to_owned();
    Ok((path, name))
}

impl DatabaseView {
    pub(super) fn wizard_choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || !matches!(&self.dialog, Some(Dialog::Wizard(wizard)) if wizard.step == Step::Setup)
        {
            return;
        }
        self.busy = true;
        self.dialog_error = None;
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t("Choose SQLite file").into()),
        });
        cx.spawn_in(window, async move |view, cx| {
            let prepared = match picked.await {
                Ok(Ok(Some(paths))) => {
                    cx.background_spawn(async move {
                        paths.into_iter().next().map(prepare_file).transpose()
                    })
                    .await
                }
                _ => Ok(None),
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                view.dialog_error = prepared.as_ref().err().copied();
                let Some(wizard) = view.wizard() else { return };
                if let Ok(Some((path, stem))) = prepared {
                    let current = wizard.name.read(cx).value();
                    if current.is_empty() || current.as_ref() == wizard.suggested {
                        wizard
                            .name
                            .update(cx, |name, cx| name.set_value(stem.clone(), window, cx));
                    }
                    wizard.file_display.update(cx, |field, cx| {
                        field.set_value(path.to_string_lossy().into_owned(), window, cx);
                    });
                    wizard.suggested = stem;
                    wizard.path = Some(path);
                    wizard.tested = false;
                }
                wizard.file_focus.focus(window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn wizard_test(&mut self, cx: &mut Context<Self>) {
        self.dialog_error = None;
        let Some(wizard) = self.wizard() else { return };
        wizard.tested = false;
        let Some(path) = wizard.path.clone() else {
            self.dialog_error = Some("Choose a SQLite file first.");
            cx.notify();
            return;
        };
        self.busy = true;
        cx.spawn(async move |view, cx| {
            let tested = cx
                .background_spawn({
                    let path = path.clone();
                    async move { sqlite::catalog(&path).map(drop) }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                view.dialog_error = tested.err();
                if let Some(wizard) = view.wizard()
                    && wizard.path.as_ref() == Some(&path)
                {
                    wizard.tested = tested.is_ok();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn wizard_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Wizard(wizard)) = &self.dialog else {
            return;
        };
        let (Some(path), label) = (wizard.path.clone(), wizard.label(cx)) else {
            return;
        };
        let data = self.data.clone();
        self.busy = true;
        self.dialog_error = None;
        cx.spawn_in(window, async move |view, cx| {
            let saved = cx
                .background_spawn(
                    async move { database::save_sqlite(&data, None, &path, Some(&label)) },
                )
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                match saved {
                    Ok(saved) => {
                        view.error = None;
                        view.close_dialog(window, cx);
                        view.load_profiles(Some(saved), cx);
                    }
                    Err(error) => view.dialog_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
