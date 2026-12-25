//! Image attachments for recognized CLI agents running in the foreground.

use super::Pane;
use crate::icons::{icon, icon_button, short_path};
use crate::prefs::ui_text;
use gpui::{
    AnyElement, ClipboardEntry, Context, PathPromptOptions, Window, div, prelude::*, px, rgb,
};
use rakit_core::theme::Theme;
use std::{
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

const BATCH_LIMIT: usize = 16 * 1024 * 1024;

fn image_kind(extension: &str) -> Option<u8> {
    Some(match extension.to_ascii_lowercase().as_str() {
        "png" => 0,
        "jpg" | "jpeg" => 1,
        "gif" => 2,
        "webp" => 3,
        "tif" | "tiff" => 4,
        "bmp" => 5,
        "ico" => 6,
        _ => return None,
    })
}

fn path_images(paths: Vec<PathBuf>) -> Result<Vec<(u8, Vec<u8>)>, String> {
    let mut images = Vec::with_capacity(paths.len());
    let mut remaining = BATCH_LIMIT;
    for path in paths {
        let kind = image_kind(
            path.extension()
                .and_then(|extension| extension.to_str())
                .unwrap_or(""),
        )
        .ok_or("Unsupported attachment format.")?;
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| "Unable to read an attachment.")?;
        let metadata = file
            .metadata()
            .map_err(|_| "Unable to read an attachment.")?;
        if !metadata.is_file() || metadata.len() > remaining as u64 {
            return Err(
                "SSH attachments must be regular image files and total at most 16 MiB.".into(),
            );
        }
        let mut bytes = Vec::new();
        file.take(remaining as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Unable to read an attachment.")?;
        if bytes.len() > remaining {
            return Err("SSH image attachments are limited to 16 MiB per batch.".into());
        }
        remaining -= bytes.len();
        images.push((kind, bytes));
    }
    Ok(images)
}

/// The agent started by a direct launch command, as RaKit recognizes it.
fn agent_name(command: &str) -> Option<&'static str> {
    if command.contains(['|', ';', '&', '<', '>', '\n']) {
        return None;
    }
    let mut words = command
        .split_whitespace()
        .skip_while(|word| word.contains('='));
    let executable = words.next()?.rsplit('/').next()?;
    let argument = words.next();
    if executable == "codex" && matches!(argument, Some("login" | "logout"))
        || executable == "claude" && argument == Some("auth")
    {
        return None;
    }
    Some(match executable {
        "codex" => "Codex",
        "claude" => "Claude Code",
        "opencode" => "OpenCode",
        "gemini" => "Gemini CLI",
        "copilot" => "Copilot CLI",
        "amp" => "Amp",
        "auggie" => "Auggie",
        "agent" | "cursor-agent" => "Cursor",
        "droid" => "Droid",
        "pi" => "Pi",
        "omp" => "Oh My Pi",
        "goose" => "Goose",
        "agy" | "antigravity" => "Antigravity",
        "hermes" => "Hermes",
        "vibe" => "Mistral Vibe",
        "grok" => "Grok Build",
        "kiro" | "kiro-cli" => "Kiro CLI",
        "muse" => "Muse Code",
        _ => return None,
    })
}

#[derive(Clone, Copy)]
enum PathFormat {
    FileUrl,
    Path,
}

fn path_format(agent: &str, remote: bool) -> Option<PathFormat> {
    match agent {
        "Antigravity" => Some(PathFormat::Path),
        "Claude Code" if remote => Some(PathFormat::Path),
        "Codex" | "OpenCode" => Some(PathFormat::FileUrl),
        _ => None,
    }
}

fn is_image(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    path.is_absolute()
        && text.len() <= 4096
        && !text.chars().any(char::is_control)
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .and_then(image_kind)
            .is_some()
}

/// One bracketed paste per image, or nothing when the set is invalid.
fn frames(paths: &[PathBuf], format: PathFormat) -> Option<String> {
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
    /// The agent currently running, if it can take input.
    fn agent(&self) -> Option<&'static str> {
        let running = self.running.as_ref()?;
        let shell = self.terminal.shell_context();
        (shell.busy
            && (!shell.remote || self.remote_tools().is_some())
            && self.terminal.bracketed_paste())
        .then(|| agent_name(running.command()))
        .flatten()
    }

    /// RaKit's bar under a running CLI agent: its name, attach and folder.
    pub(super) fn render_agent_bar(
        &self,
        cwd: Option<&str>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let running = self.running.as_ref()?;
        let shell = self.terminal.shell_context();
        if !shell.busy {
            return None;
        }
        let name = agent_name(running.command())?;
        let item = |icon_name, color: u32, label: String| {
            div()
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(5.))
                .px(px(4.))
                .text_color(rgb(color))
                .child(icon(icon_name, 14., color))
                .child(div().truncate().child(label))
        };
        let attach = path_format(name, shell.remote).map(|_| {
            icon_button("attach-image", "attach", "Attach image", theme)
                .size(px(26.))
                .border_1()
                .border_color(rgb(theme.control_border))
                .on_click(cx.listener(|this, _, window, cx| this.pick_image(window, cx)))
        });
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .px(px(8.))
                .py(px(4.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.panel))
                .text_size(ui_text(11.))
                .child(item("terminal", theme.accent, name.to_owned()))
                .children(attach.map(|attach| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(div().w(px(1.)).h(px(16.)).bg(rgb(theme.line)))
                        .child(attach)
                }))
                .children(cwd.map(|cwd| item("folder", theme.muted, short_path(cwd)).ml_auto()))
                .into_any_element(),
        )
    }

    pub(super) fn attach_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) -> bool {
        let Some(agent) = self.agent() else {
            return false;
        };
        if let Some(remote) = self.remote_tools() {
            let images: Vec<_> = paths
                .iter()
                .filter(|path| is_image(path))
                .cloned()
                .collect();
            if images.is_empty() {
                return false;
            }
            if images.len() > 16 {
                self.attachment_error = Some("Select up to 16 supported images.".into());
                cx.notify();
                return true;
            }
            return self.upload_attachment(remote, agent, move || path_images(images), cx);
        }
        let Some(frames) = path_format(agent, false).and_then(|format| frames(paths, format))
        else {
            return false;
        };
        self.input(frames.as_bytes(), cx);
        true
    }

    fn upload_attachment(
        &mut self,
        remote: rakit_terminal::RemoteTarget,
        agent: &'static str,
        load: impl FnOnce() -> Result<Vec<(u8, Vec<u8>)>, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(format) = path_format(agent, true) else {
            return false;
        };
        if self.attachment_upload.is_some() {
            return true;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.attachment_upload = Some(stop.clone());
        self.attachment_error = None;
        let target = remote.clone();
        let job = cx.background_spawn(async move { target.upload_images(load()?, &stop) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.attachment_upload = None;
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
        true
    }

    pub(super) fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        for entry in item.entries() {
            match entry {
                ClipboardEntry::ExternalPaths(paths) => {
                    if self.attach_paths(paths.paths(), cx) {
                        return;
                    }
                }
                // These agents read the image from the clipboard on Ctrl+V.
                ClipboardEntry::Image(image) => {
                    let agent = self.agent();
                    if let (Some(remote), Some(agent)) = (self.remote_tools(), agent) {
                        let image = image.clone();
                        if self.upload_attachment(
                            remote,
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
                        ) {
                            return;
                        }
                    }
                    if self.in_ssh() {
                        continue;
                    }
                    if agent.is_some_and(|name| {
                        name == "Claude Code" || path_format(name, false).is_some()
                    }) {
                        self.input(&[0x16], cx);
                        return;
                    }
                }
                ClipboardEntry::String(_) => {}
            }
        }
        if let Some(text) = item.text() {
            self.typed(cx);
            self.input_busy = !self.terminal.paste(&text);
            cx.notify();
        }
    }

    pub(super) fn pick_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach image".into()),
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
