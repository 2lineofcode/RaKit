//! Image attachments for recognized CLI agents running in the foreground.

use super::Pane;
use crate::icons::{icon, icon_button, short_path};
use gpui::{
    AnyElement, ClipboardEntry, Context, PathPromptOptions, Window, div, prelude::*, px, rgb,
};
use rakit_core::theme::Theme;
use std::path::{Path, PathBuf};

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

fn path_format(agent: &str) -> Option<PathFormat> {
    match agent {
        "Antigravity" => Some(PathFormat::Path),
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
            .is_some_and(|ext| {
                [
                    "png", "jpg", "jpeg", "gif", "webp", "tif", "tiff", "bmp", "ico",
                ]
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
            })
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
        (self.terminal.shell_context().busy && self.terminal.bracketed_paste())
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
        if !self.terminal.shell_context().busy {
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
        let attach = path_format(name).map(|_| {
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
                .text_size(px(11.))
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
        let Some(frames) = self
            .agent()
            .and_then(path_format)
            .and_then(|format| frames(paths, format))
        else {
            return false;
        };
        self.input(frames.as_bytes(), cx);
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
                ClipboardEntry::Image(_) => {
                    let agent = self.agent();
                    if agent
                        .is_some_and(|name| name == "Claude Code" || path_format(name).is_some())
                    {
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
