//! Image attachments for recognized CLI agents running in the foreground.

use super::Pane;
use crate::agent_send::Host;
use crate::icons::icon;
use crate::prefs::{Prefs, ui_text};
use crate::workspace::{ToggleExplorer, ToggleGit};
use gpui::{
    AnyElement, AnyWindowHandle, App, ClipboardEntry, ClipboardItem, Context, Image, ImageFormat,
    PathPromptOptions, Window, div, prelude::*, px, rgb,
};
use rakit_core::i18n::t;
use rakit_core::theme::Theme;
use std::{
    collections::HashMap,
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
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

const NO_UPLOAD: &str = "Files can't be uploaded from this SSH session.";

/// Dropped files of any type with their names, for an upload.
fn read_files(paths: Vec<PathBuf>) -> Result<Vec<(String, Vec<u8>)>, String> {
    const LIMITS: &str = "SSH uploads take up to 16 regular files, 16 MiB in total.";
    if paths.len() > 16 {
        return Err(LIMITS.into());
    }
    let mut files = Vec::with_capacity(paths.len());
    let mut remaining = BATCH_LIMIT;
    for path in paths {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("Unable to read an attachment.")?
            .to_owned();
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path)
            .map_err(|_| "Unable to read an attachment.")?;
        if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
            return Err(LIMITS.into());
        }
        let mut bytes = Vec::new();
        file.take(remaining as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Unable to read an attachment.")?;
        if bytes.len() > remaining {
            return Err(LIMITS.into());
        }
        remaining -= bytes.len();
        files.push((name, bytes));
    }
    Ok(files)
}

/// The agent started by a direct launch command, as RaKit recognizes it.
fn agent_name(command: &str) -> Option<&'static str> {
    if command.contains(['|', ';', '&', '<', '>', '\n']) {
        return None;
    }
    let mut words = command
        .split_whitespace()
        .skip_while(|word| word.contains('='));
    let executable = words.next()?;
    agent_named(executable, words.next())
}

pub(crate) fn is_agent_executable(name: &str) -> bool {
    !name.contains('/') && agent_named(name, None).is_some()
}

/// The agent for an executable path and its first argument. Process arguments may hold any
/// characters (prompts, JSON), so they are not checked for shell operators.
pub(super) fn agent_named(executable: &str, argument: Option<&str>) -> Option<&'static str> {
    let executable = executable.rsplit('/').next()?;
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
        "vibe" | "vibe-acp" => "Mistral Vibe",
        "grok" => "Grok Build",
        "kiro" | "kiro-cli" => "Kiro CLI",
        "muse" => "Muse Code",
        _ => return None,
    })
}

/// The logo the original RaKit shows for an agent, or the terminal icon.
pub(crate) fn agent_icon(agent: &str) -> &'static str {
    match agent {
        "Codex" => "agent-codex",
        "Claude Code" => "agent-claude",
        "OpenCode" => "agent-opencode",
        "Gemini CLI" => "agent-gemini",
        "Copilot CLI" => "agent-copilot",
        "Cursor" => "agent-cursor",
        "Antigravity" => "agent-antigravity",
        _ => "terminal",
    }
}

#[derive(Clone, Copy)]
enum PathFormat {
    FileUrl,
    Path,
}

/// The agent named by a process's arguments (`ps -o args=`), for agents launched through
/// Node, Bun, Python or Deno wrappers as well as native executables.
fn agent_from_process(args: &str) -> Option<&'static str> {
    let mut words = args.split_whitespace();
    let executable = words.next()?.rsplit('/').next()?;
    if !matches!(executable, "node" | "bun" | "deno" | "python" | "python3") {
        return agent_named(executable, words.next());
    }
    let script = words.find(|word| !word.starts_with('-'))?;
    let mut parts = script.rsplit('/');
    let mut name = parts.next()?;
    if matches!(name, "cli.js" | "index.js" | "main.js") {
        name = parts.next()?;
    }
    let name = match name.strip_suffix(".js").unwrap_or(name) {
        "claude-code" => "claude",
        other => other,
    };
    agent_named(name, words.next())
}

/// A command the user listed, run directly or as the script of a shell or interpreter.
pub(super) fn custom_agent(args: &str, commands: &str) -> Option<&'static str> {
    args.split_whitespace()
        .take(2)
        .map(|word| word.rsplit('/').next().unwrap_or(word))
        .any(|word| {
            commands
                .split([' ', ','])
                .any(|command| !command.is_empty() && command == word)
        })
        .then_some("CLI Agent")
}

/// The agent a command typed on a server starts, through its aliases and the user's list.
fn remote_agent(
    command: &str,
    aliases: &HashMap<String, String>,
    commands: &str,
) -> Option<&'static str> {
    let mut words = command
        .split_whitespace()
        .skip_while(|word| word.contains('='));
    let first = words.next()?;
    let rest: Vec<_> = words.collect();
    let expanded = match aliases.get(first) {
        Some(value) => format!("{value} {}", rest.join(" ")),
        None => command.to_owned(),
    };
    agent_name(&expanded).or_else(|| {
        let mut words = expanded
            .split_whitespace()
            .skip_while(|word| word.contains('='));
        let executable = words.next()?;
        // Only an interpreter's first argument is also a program.
        let script = matches!(
            executable.rsplit('/').next(),
            Some("sh" | "bash" | "zsh" | "node" | "bun" | "deno" | "python" | "python3")
        );
        let run = match words.next().filter(|_| script) {
            Some(argument) => format!("{executable} {argument}"),
            None => executable.to_owned(),
        };
        custom_agent(&run, commands).or_else(|| custom_agent(first, commands))
    })
}

/// How an SSH agent receives an image path, which only the remote machine can read.
fn remote_format(agent: &str) -> PathFormat {
    match agent {
        "Codex" | "OpenCode" => PathFormat::FileUrl,
        _ => PathFormat::Path,
    }
}

/// The clipboard image format for an image kind from `image_kind`.
fn clipboard_format(kind: u8) -> Option<ImageFormat> {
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
    /// The CLI agent in the foreground, from the command RaKit started or the PTY's job.
    pub fn detected_agent(&self) -> Option<&'static str> {
        let shell = self.terminal.shell_context();
        if !shell.busy || shell.remote && self.remote_tools().is_none() {
            return None;
        }
        // The PTY's job also covers aliases, scripts and commands typed outside the composer.
        // A server's jobs cannot be probed: its aliases and hooks stand in.
        self.running
            .as_ref()
            .and_then(|running| agent_name(running.command()))
            .or(self.foreground_agent)
            .or_else(|| agent_named(shell.agent.name.filter(|_| shell.remote)?, None))
    }

    /// For the tab of a pane running an agent: its logo and what its hooks report.
    pub fn tab_agent(&self) -> Option<(&'static str, Option<rakit_terminal::AgentStatus>)> {
        let name = self.detected_agent()?;
        Some((agent_icon(name), self.terminal.shell_context().agent.status))
    }

    /// Forget a status that no later hook would clear, once the user has seen it.
    pub fn acknowledge_agent(&self) {
        self.terminal.acknowledge_agent();
    }

    /// The agent that can take input now.
    fn agent(&self) -> Option<&'static str> {
        self.detected_agent()
            .filter(|_| self.terminal.bracketed_paste())
    }

    /// Where the agent that can take pasted text runs: this Mac or an SSH session. `None`
    /// when there is no such agent, so nothing is ever typed into a shell.
    pub fn agent_host(&self) -> Option<Host> {
        self.agent()?;
        if self.in_ssh() {
            self.remote_tools().map(Some)
        } else {
            Some(None)
        }
    }

    /// Send a bracketed paste from `agent_send::frame` to the agent's input.
    pub fn insert_into_agent(&mut self, frame: Vec<u8>, cx: &mut Context<Self>) -> bool {
        if self.agent().is_none() || !self.terminal.send(&frame) {
            return false;
        }
        cx.notify();
        true
    }

    /// Keep `foreground_agent` in step with the PTY's job while a local command runs,
    /// or with the typed command while a server one does.
    pub(super) fn watch_foreground(&mut self, cx: &mut Context<Self>) {
        let shell = self.terminal.shell_context();
        if !shell.busy || shell.remote {
            let agent = self
                .running
                .as_ref()
                .filter(|_| shell.busy)
                .and_then(|running| {
                    remote_agent(
                        running.command(),
                        &shell.remote_catalog.aliases,
                        &Prefs::get(cx).settings.agent_commands,
                    )
                });
            if self.foreground_agent != agent {
                self.foreground_agent = agent;
                cx.notify();
            }
            return;
        }
        if self.probing_agent {
            return;
        }
        self.probing_agent = true;
        let terminal = self.terminal.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let probe = cx
                    .background_executor()
                    .spawn({
                        let terminal = terminal.clone();
                        async move { terminal.foreground_command() }
                    })
                    .await;
                let keep = this.update(cx, |pane, cx| {
                    let commands = &Prefs::get(cx).settings.agent_commands;
                    let agent = probe.as_deref().and_then(|args| {
                        agent_from_process(args).or_else(|| custom_agent(args, commands))
                    });
                    let shell = pane.terminal.shell_context();
                    if !shell.busy || shell.remote {
                        // The next render reads a server command instead.
                        pane.foreground_agent = None;
                        pane.probing_agent = false;
                        cx.notify();
                        return false;
                    }
                    if pane.foreground_agent != agent {
                        pane.foreground_agent = agent;
                        cx.notify();
                    }
                    true
                });
                if !matches!(keep, Ok(true)) {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        })
        .detach();
    }

    /// The bar under a running CLI agent: its logo, actions and folder.
    pub(super) fn render_agent_bar(
        &self,
        place: Option<String>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let shell = self.terminal.shell_context();
        if !shell.busy || !Prefs::get(cx).settings.agent_bar {
            return None;
        }
        let name = self.detected_agent()?;
        // The same chips as the composer's context row.
        let chip = |id: &'static str, icon_name: &'static str, label: String| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .h(px(22.))
                .px(px(7.))
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(theme.control_border))
                .bg(rgb(theme.control))
                .text_color(rgb(theme.secondary))
                .whitespace_nowrap()
                .child(icon(icon_name, 12., theme.secondary))
                .child(label)
        };
        let action = |id, icon_name, label: &'static str| {
            chip(id, icon_name, label.to_owned())
                .cursor_pointer()
                .hover(move |item| item.bg(rgb(theme.raised)).text_color(rgb(theme.accent)))
        };
        // Errors and uploads belong here: the composer that usually shows them is away.
        let status = self.attachment_error.clone().or_else(|| {
            self.attachment_upload
                .is_some()
                .then(|| t("Uploading files…").to_owned())
        });
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(6.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.panel))
                .text_size(ui_text(11.))
                .child(
                    div()
                        .id("agent-logo")
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(22.))
                        .mr(px(4.))
                        .rounded(px(5.))
                        .bg(rgb(theme.accent_soft))
                        .tooltip(move |window, cx| crate::ui::tooltip(name).build(window, cx))
                        .child(icon(agent_icon(name), 13., theme.accent)),
                )
                .child(
                    action("attach-image", "attach", t("Attach image"))
                        .on_click(cx.listener(|this, _, window, cx| this.pick_image(window, cx))),
                )
                // Explorer and Git read this Mac or the SSH session, like their
                // shortcuts. The floating window has neither.
                .children((!self.floating).then(|| {
                    action("agent-explorer", "files", t("Explorer")).on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(ToggleExplorer), cx)
                    })
                }))
                .children((!self.floating).then(|| {
                    action("agent-changes", "file-diff", t("Git Changes"))
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleGit), cx))
                }))
                .children(status.map(|status| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(theme.warning))
                        .child(status)
                }))
                .children(place.map(|place| {
                    div()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .gap(px(5.))
                        .ml_auto()
                        .text_color(rgb(theme.muted))
                        .child(icon("folder", 12., theme.muted))
                        .child(div().truncate().child(place))
                }))
                .into_any_element(),
        )
    }

    pub(super) fn attach_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) -> bool {
        let Some(agent) = self.detected_agent() else {
            return false;
        };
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
        if self.in_ssh() {
            self.upload_attachment(agent, move || path_images(images), cx);
        } else {
            self.paste_local_images(agent, images, cx);
        }
        true
    }

    /// Put each image on the clipboard and press the agent's paste key, as a user would.
    /// Agents read the clipboard on Ctrl+V; the pause lets each one read before the next image.
    fn paste_local_images(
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

    fn upload_attachment(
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
        if self.attachment_upload.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.attachment_upload = Some(stop.clone());
        self.attachment_error = None;
        let target = remote.clone();
        let cancelled = stop.clone();
        let job = cx.background_spawn(async move {
            rakit_ssh::sftp::upload_terminal_images(&target, load()?, stop)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .attachment_upload
                    .as_ref()
                    .is_none_or(|upload| !Arc::ptr_eq(upload, &cancelled))
                {
                    return;
                }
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
    }

    /// The clipboard holds Finder files that this SSH pane cannot read by path.
    pub(super) fn pastes_files(&self, cx: &App) -> bool {
        self.in_ssh()
            && cx.read_from_clipboard().is_some_and(|item| {
                item.entries()
                    .iter()
                    .any(|entry| matches!(entry, ClipboardEntry::ExternalPaths(_)))
            })
    }

    /// Copy this Mac's files to the server, then insert where they landed.
    pub(super) fn upload_files(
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
        if self.attachment_upload.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.attachment_upload = Some(stop.clone());
        self.attachment_error = None;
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
                    if this
                        .attachment_upload
                        .as_ref()
                        .is_none_or(|upload| !Arc::ptr_eq(upload, &cancelled))
                    {
                        return;
                    }
                    this.attachment_upload = None;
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

    pub(super) fn pick_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worktree_agent_only_accepts_bare_known_names() {
        assert!(is_agent_executable("codex"));
        assert!(is_agent_executable("claude"));
        for name in ["./codex", "claude auth", "codex; exit", "foo", "x\ncodex"] {
            assert!(!is_agent_executable(name));
        }
    }

    #[test]
    fn names_agents_from_process_arguments() {
        assert_eq!(agent_from_process("codex --yolo"), Some("Codex"));
        assert_eq!(agent_from_process("/opt/bin/codex"), Some("Codex"));
        assert_eq!(agent_from_process("codex login"), None);
        assert_eq!(agent_from_process("/bin/zsh -l"), None);
        assert_eq!(
            agent_from_process("node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"),
            Some("Claude Code")
        );
        assert_eq!(
            agent_from_process("node --no-warnings /x/gemini.js chat"),
            Some("Gemini CLI")
        );
        assert_eq!(agent_from_process("node server.js"), None);
        // A prompt can hold shell operators; the process name still decides.
        assert_eq!(
            agent_from_process("/Users/me/.local/bin/codex fix a & b; c > out"),
            Some("Codex")
        );
    }

    #[test]
    fn server_aliases_and_listed_commands_name_agents() {
        let aliases = HashMap::from([("cc".to_owned(), "claude --resume".to_owned())]);
        let agent = |command| remote_agent(command, &aliases, "aider");
        assert_eq!(agent("cc"), Some("Claude Code"));
        assert_eq!(agent("A=1 aider --model x"), Some("CLI Agent"));
        assert_eq!(agent("bash bin/aider"), Some("CLI Agent"));
        assert_eq!(agent("man aider"), None);
        assert_eq!(agent("ls"), None);
    }

    #[test]
    fn listed_commands_count_as_agents() {
        let list = "aider, my-agent";
        assert_eq!(
            custom_agent("/opt/bin/aider --model x", list),
            Some("CLI Agent")
        );
        assert_eq!(
            custom_agent("bash /Users/me/bin/my-agent", list),
            Some("CLI Agent")
        );
        assert_eq!(custom_agent("vim aider.rs", list), None);
        assert_eq!(custom_agent("aider", ""), None);
    }

    #[test]
    fn remote_agents_get_the_path_they_can_read() {
        assert!(matches!(remote_format("Codex"), PathFormat::FileUrl));
        assert!(matches!(remote_format("OpenCode"), PathFormat::FileUrl));
        assert!(matches!(remote_format("Claude Code"), PathFormat::Path));
        assert!(matches!(remote_format("Aider"), PathFormat::Path));
    }

    #[test]
    fn clipboard_formats_follow_image_kinds() {
        assert!(matches!(clipboard_format(0), Some(ImageFormat::Png)));
        assert!(matches!(clipboard_format(1), Some(ImageFormat::Jpeg)));
        assert!(clipboard_format(6).is_none());
    }

    #[test]
    fn only_direct_agent_launches_are_recognized() {
        for (command, name) in [
            ("codex", "Codex"),
            ("FOO=1 /usr/local/bin/claude --resume", "Claude Code"),
            ("agy", "Antigravity"),
            ("cursor-agent", "Cursor"),
            ("muse", "Muse Code"),
        ] {
            assert_eq!(agent_name(command), Some(name), "{command}");
        }
        for command in [
            "codex login",
            "claude auth",
            "echo codex",
            "codex | cat",
            "codex && ls",
            "vim",
        ] {
            assert_eq!(agent_name(command), None, "{command}");
        }
    }

    #[test]
    fn image_paths_become_bracketed_pastes_without_submitting() {
        let paths: Vec<PathBuf> = ["/a b/é.png", "/a/notes.txt", "relative.png", "/a/\n.png"]
            .map(PathBuf::from)
            .into();
        assert_eq!(
            frames(&paths, PathFormat::FileUrl).unwrap(),
            "\x1b[200~file:///a%20b/%C3%A9.png\x1b[201~"
        );
        assert_eq!(
            frames(&paths, PathFormat::Path).unwrap(),
            "\x1b[200~/a b/é.png\x1b[201~"
        );
        let many: Vec<PathBuf> = (0..17)
            .map(|index| PathBuf::from(format!("/a/{index}.png")))
            .collect();
        assert!(frames(&many, PathFormat::Path).is_none());
        assert!(frames(&paths[1..], PathFormat::Path).is_none());
    }

    #[test]
    fn attachments_must_be_small_regular_image_files() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("a.png");
        std::fs::write(&image, b"png").unwrap();
        assert_eq!(
            path_images(vec![image.clone()]).unwrap(),
            vec![(0, b"png".to_vec())]
        );
        let link = dir.path().join("link.png");
        std::os::unix::fs::symlink(&image, &link).unwrap();
        let folder = dir.path().join("folder.png");
        std::fs::create_dir(&folder).unwrap();
        let big = dir.path().join("big.png");
        std::fs::File::create(&big)
            .unwrap()
            .set_len(BATCH_LIMIT as u64 + 1)
            .unwrap();
        for path in [link, folder, big, dir.path().join("a.txt")] {
            assert!(path_images(vec![path.clone()]).is_err(), "{path:?}");
        }
    }
}
