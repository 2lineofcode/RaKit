use super::*;

#[derive(Clone, Copy)]
pub(super) enum PathFormat {
    FileUrl,
    Path,
}

/// How an SSH agent receives an image path, which only the remote machine can read.
pub(super) fn remote_format(agent: &str) -> PathFormat {
    match agent {
        "Codex" | "OpenCode" => PathFormat::FileUrl,
        _ => PathFormat::Path,
    }
}

/// One bracketed paste per image, or nothing when the set is invalid.
pub(super) fn frames(paths: &[PathBuf], format: PathFormat) -> Option<String> {
    let images: Vec<_> = paths.iter().filter(|path| is_image(path)).collect();
    if images.is_empty() || images.len() > 16 {
        return None;
    }
    let mut frames = String::new();
    for path in images {
        let text = path.to_str()?;
        frames.push_str("\x1b[200~");
        match format {
            PathFormat::Path => frames.push_str(text),
            PathFormat::FileUrl => {
                frames.push_str("file://");
                for byte in text.bytes() {
                    if byte.is_ascii_alphanumeric() || b"/-_.!~*'()".contains(&byte) {
                        frames.push(byte as char);
                    } else {
                        frames.push_str(&format!("%{byte:02X}"));
                    }
                }
            }
        }
        frames.push_str("\x1b[201~");
    }
    (frames.len() <= 64 * 1024).then_some(frames)
}

impl Pane {
    fn begin_upload(&mut self) -> Option<Arc<AtomicBool>> {
        if self.attachment_upload.is_some() {
            return None;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.attachment_upload = Some(stop.clone());
        self.attachment_error = None;
        Some(stop)
    }

    // A completion from the previous terminal must not clear a newer upload.
    fn finish_upload(&mut self, stop: &Arc<AtomicBool>) -> bool {
        self.attachment_upload
            .take_if(|active| Arc::ptr_eq(active, stop))
            .is_some()
    }

    pub(super) fn upload_attachment(
        &mut self,
        agent: &'static str,
        load: impl FnOnce() -> Result<Vec<(u8, Vec<u8>)>, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(remote) = self.remote_tools().filter(|_| self.agent() == Some(agent)) else {
            self.attachment_error = Some(
                t("SSH image attachments require an integrated agent with bracketed paste.").into(),
            );
            cx.notify();
            return;
        };
        let format = remote_format(agent);
        let Some(stop) = self.begin_upload() else {
            return;
        };
        let target = remote.clone();
        let cancelled = stop.clone();
        let job = cx.background_spawn(async move {
            rakit_ssh::sftp::upload_terminal_images(&target, load()?, stop)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if !this.finish_upload(&cancelled) {
                    return;
                }
                this.attachment_error = result
                    .and_then(|paths| {
                        let text =
                            frames(&paths, format).ok_or("Invalid remote attachment path.")?;
                        if this.agent() != Some(agent) || !remote.send_attachment(text.as_bytes()) {
                            return Err(
                                "The SSH agent changed before the attachment could be delivered."
                                    .into(),
                            );
                        }
                        Ok(())
                    })
                    .err();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Copy this Mac's files to the server, then insert where they landed.
    pub(in crate::pane) fn upload_files(
        &mut self,
        paths: &[PathBuf],
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let Some(remote) = self.remote_tools() else {
            self.attachment_error = Some(t(NO_UPLOAD).into());
            cx.notify();
            return;
        };
        let Some(stop) = self.begin_upload() else {
            return;
        };
        let target = remote.clone();
        let cancelled = stop.clone();
        let paths = paths.to_vec();
        let job = cx.background_spawn(async move {
            rakit_ssh::sftp::upload_terminal_files(&target, read_files(paths)?, stop)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = window.update(cx, |_, window, cx| {
                this.update(cx, |this, cx| {
                    if !this.finish_upload(&cancelled) {
                        return;
                    }
                    let same = this
                        .remote_tools()
                        .is_some_and(|now| now.same_connection(&remote));
                    match result {
                        Ok(paths) if same => this.drop_paths(&paths, window, cx),
                        Ok(_) => {
                            this.attachment_error =
                                Some("The SSH session changed during the upload.".into());
                        }
                        Err(error) => this.attachment_error = Some(error),
                    }
                    cx.notify();
                })
            });
        })
        .detach();
        cx.notify();
    }
}
