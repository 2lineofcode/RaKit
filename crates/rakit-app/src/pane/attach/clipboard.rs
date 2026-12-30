use super::*;

/// The clipboard image format for an image kind from `image_kind`.
pub(super) fn clipboard_format(kind: u8) -> Option<ImageFormat> {
    Some(match kind {
        0 => ImageFormat::Png,
        1 => ImageFormat::Jpeg,
        2 => ImageFormat::Gif,
        3 => ImageFormat::Webp,
        4 => ImageFormat::Tiff,
        5 => ImageFormat::Bmp,
        _ => return None,
    })
}

impl Pane {
    /// Put each image on the clipboard and press the agent's paste key, as a user would.
    /// Agents read the clipboard on Ctrl+V; the pause lets each one read before the next image.
    pub(super) fn paste_local_images(
        &mut self,
        agent: &'static str,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let job = cx.background_spawn(async move { path_images(paths) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let images = result.and_then(|images| {
                    images
                        .into_iter()
                        .map(|(kind, bytes)| {
                            clipboard_format(kind)
                                .map(|format| (format, bytes))
                                .ok_or_else(|| "Unsupported attachment format.".to_owned())
                        })
                        .collect::<Result<Vec<_>, _>>()
                });
                match images {
                    Ok(images) => this.paste_images(agent, images, cx),
                    Err(error) => {
                        this.attachment_error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn paste_images(
        &mut self,
        agent: &'static str,
        images: Vec<(ImageFormat, Vec<u8>)>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            for (format, bytes) in images {
                let pasted = this.update(cx, |this, cx| {
                    if this.in_ssh() || this.detected_agent() != Some(agent) {
                        return false;
                    }
                    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                        format, bytes,
                    )));
                    this.input(&[0x16], cx);
                    true
                });
                if !matches!(pasted, Ok(true)) {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
            }
        })
        .detach();
    }

    /// The clipboard holds Finder files that this SSH pane cannot read by path.
    pub(in crate::pane) fn pastes_files(&self, cx: &App) -> bool {
        self.in_ssh()
            && cx.read_from_clipboard().is_some_and(|item| {
                item.entries()
                    .iter()
                    .any(|entry| matches!(entry, ClipboardEntry::ExternalPaths(_)))
            })
    }

    pub(in crate::pane) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        for entry in item.entries() {
            match entry {
                ClipboardEntry::ExternalPaths(paths) => {
                    if self.attach_paths(paths.paths(), cx) {
                        return;
                    }
                    if self.in_ssh() {
                        match cx.active_window() {
                            Some(window) => self.upload_files(paths.paths(), window, cx),
                            None => self.attachment_error = Some(t(NO_UPLOAD).into()),
                        }
                        cx.notify();
                        return;
                    }
                }
                // These agents read the image from the clipboard on Ctrl+V.
                ClipboardEntry::Image(image) => {
                    let agent = self.detected_agent();
                    if self.in_ssh()
                        && let Some(agent) = agent
                    {
                        let image = image.clone();
                        self.upload_attachment(
                            agent,
                            move || {
                                let kind = image_kind(image.format().extension())
                                    .ok_or("Unsupported clipboard image format.")?;
                                if image.bytes().len() > BATCH_LIMIT {
                                    return Err(
                                        "SSH image attachments are limited to 16 MiB per batch."
                                            .into(),
                                    );
                                }
                                Ok(vec![(kind, image.bytes().to_vec())])
                            },
                            cx,
                        );
                        return;
                    }
                    if self.in_ssh() {
                        continue;
                    }
                    if agent.is_some() {
                        self.input(&[0x16], cx);
                        return;
                    }
                }
                ClipboardEntry::String(_) => {}
            }
        }
        if let Some(text) = item.text() {
            self.delete_agent_selection(cx);
            self.typed(cx);
            self.input_busy = !self.terminal.paste(&text);
            cx.notify();
        }
    }

    pub(in crate::pane) fn pick_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t("Attach image").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.attach_paths(&paths, cx);
                window.focus(&this.focus, cx);
            });
        })
        .detach();
    }
}
