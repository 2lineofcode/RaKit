pub mod agent;
pub mod ai;

mod attachment_image;
mod blocks;
mod child;
pub mod codex;
pub mod completion;
pub mod explorer;
pub mod git;
mod mouse;
mod predict;
mod process_wait;
mod remote_history;
mod remote_tools;
mod shell;
pub mod ssh;
pub use agent::{AgentStatus, CANCEL_WINDOW};
pub use blocks::{Block, OutputLine, Span};
pub use child::{ChildGuard, kill_session};
pub use mouse::Mouse;
pub use remote_tools::RemoteTarget;
pub use shell::{ShellContext, SshStage, SshStartup, preview_prompt};

use alacritty_terminal::{
    event::{Event, EventListener},
    grid::{Dimensions, GridCell, Scroll},
    index::{Boundary, Column, Direction, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{
        Config, Term, TermMode,
        cell::Flags,
        search::{Match, RegexIter, RegexSearch},
    },
    vte::ansi::{Color, CursorShape, CursorStyle, NamedColor, Processor, Rgb},
};
use async_channel::{Receiver, Sender};
use polling::{Events, PollMode, Poller};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::{
    io::{self, Read, Write},
    os::fd::BorrowedFd,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const CHUNK: usize = 8192;
/// Colors used to resolve cells and to answer OSC color queries.
#[derive(Clone, Copy)]
pub struct Colors {
    pub foreground: u32,
    pub background: u32,
    pub selection: u32,
    pub selection_text: Option<u32>,
    pub highlight: u32,
    pub ansi: [u32; 16],
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            foreground: 0xdce2ea,
            background: 0x171b23,
            selection: 0x334d70,
            selection_text: None,
            highlight: 0x72562e,
            ansi: [
                0x151921, 0xeb7886, 0x9bc38d, 0xe7c384, 0x87abe8, 0xc99dde, 0x81c9ce, 0xd9dfe7,
                0x666f80, 0xff9aa3, 0xb6dfa8, 0xffda9c, 0xa4c6ff, 0xe6b8f9, 0x9ee5e9, 0xf7f9fc,
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

impl Size {
    fn pty(self) -> Result<PtySize, String> {
        if !(2..=500).contains(&self.cols) || !(2..=300).contains(&self.rows) {
            return Err("Terminal size is out of bounds (2–500 columns, 2–300 rows).".into());
        }
        Ok(PtySize {
            cols: self.cols,
            rows: self.rows,
            pixel_width: 0,
            pixel_height: 0,
        })
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
    fn screen_lines(&self) -> usize {
        usize::from(self.rows)
    }
    fn columns(&self) -> usize {
        usize::from(self.cols)
    }
}

/// Terminal events that need an answer, and the latest text a program asked to copy (OSC 52).
/// Programs may write the clipboard, never read it.
struct Replies(
    Arc<Mutex<Vec<u8>>>,
    Arc<Mutex<Colors>>,
    Arc<Mutex<Option<String>>>,
);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        let text = match event {
            Event::PtyWrite(text) => text,
            Event::ClipboardStore(_, text) => {
                if text.len() <= 1024 * 1024 {
                    *self.2.lock().unwrap() = Some(text);
                }
                return;
            }
            Event::ColorRequest(index, format) => {
                let colors = *self.1.lock().unwrap();
                let color = match index {
                    256 | 258 => colors.foreground,
                    257 => colors.background,
                    _ => indexed_color(index as u8, &colors),
                };
                format(Rgb {
                    r: (color >> 16) as u8,
                    g: (color >> 8) as u8,
                    b: color as u8,
                })
            }
            _ => return,
        };
        self.0.lock().unwrap().extend_from_slice(text.as_bytes());
    }
}

struct SshSubmission {
    id: u64,
    session: u64,
    prompt: u64,
    deadline: Instant,
    payload: Option<Vec<u8>>,
    received: bool,
}

struct Shared {
    prompts: Arc<ssh::askpass::Prompts>,
    shell_mode: AtomicBool,
    /// The PTY master descriptor while the I/O thread owns it; -1 otherwise.
    pty_fd: AtomicI32,
    grid: Mutex<Term<Replies>>,
    size: Mutex<Option<Size>>,
    poller: Poller,
    replies: Arc<Mutex<Vec<u8>>>,
    clipboard: Arc<Mutex<Option<String>>>,
    status: Mutex<Option<&'static str>>,
    shell_context: Mutex<ShellContext>,
    id: uuid::Uuid,
    remote_sockets: Mutex<Option<PathBuf>>,
    remote_git_write: Mutex<()>,
    search: Mutex<Option<(String, Match)>>,
    colors: Arc<Mutex<Colors>>,
    blocks: Mutex<blocks::Blocks>,
    /// Draft submitted from the composer that has not finished yet.
    command: Mutex<Option<String>>,
    ssh_submission: Mutex<Option<SshSubmission>>,
    /// Lock after `grid`.
    predictor: Mutex<predict::Predictor>,
}

#[derive(Clone)]
pub struct Terminal {
    shared: Arc<Shared>,
    input: Sender<Vec<u8>>,
    ssh: bool,
    program: bool,
}

pub struct Worker {
    thread: Option<thread::JoinHandle<()>>,
    terminal: Terminal,
}

impl Worker {
    pub fn stop(&self) {
        self.terminal.stop();
    }

    pub fn join(mut self) {
        self.terminal.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.terminal.stop();
    }
}

#[derive(Clone, Copy)]
pub enum Caret {
    Block,
    Underline,
    Beam,
}

pub struct GlyphRun {
    pub row: usize,
    pub col: usize,
    pub width: usize,
    pub text: String,
    pub fg: u32,
    pub bg: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikeout: bool,
}

pub struct Frame {
    pub runs: Vec<GlyphRun>,
    pub cursor: Option<(usize, usize, Caret)>,
    /// The cursor's cell, shown or not; input methods compose there.
    pub caret_cell: (usize, usize),
}

enum SshLaunch {
    /// One program in the PTY, without zsh or shell integration.
    Program(std::path::PathBuf, Vec<String>),
    Saved(ssh::Target),
    Disconnected,
    #[cfg(test)]
    Raw(CommandBuilder),
}

impl Terminal {
    pub fn start(
        size: Size,
        cwd: Option<PathBuf>,
        prepare: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) -> io::Result<(Self, Receiver<()>, Worker)> {
        Self::start_process(size, cwd, None, blocks::Blocks::default(), false, prepare)
    }

    /// Runs an executable with its argv, such as `docker exec -it`. No shell parses it.
    pub fn start_program(
        size: Size,
        program: PathBuf,
        args: Vec<String>,
    ) -> io::Result<(Self, Receiver<()>, Worker)> {
        if !program.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Self::start_process(
            size,
            None,
            Some(SshLaunch::Program(program, args)),
            blocks::Blocks::default(),
            false,
            || Ok(()),
        )
    }

    /// The session is one program, so input goes straight to it.
    pub fn is_program(&self) -> bool {
        self.program
    }

    pub fn start_ssh(size: Size, target: ssh::Target) -> io::Result<(Self, Receiver<()>, Worker)> {
        Self::start_process(
            size,
            None,
            Some(SshLaunch::Saved(target)),
            blocks::Blocks::default(),
            false,
            || Ok(()),
        )
    }

    /// Status of a restored SSH pane before its first connection attempt.
    pub const SSH_DISCONNECTED: &str = "SSH disconnected.";

    pub fn disconnected_ssh(size: Size) -> io::Result<(Self, Receiver<()>, Worker)> {
        Self::start_process(
            size,
            None,
            Some(SshLaunch::Disconnected),
            Default::default(),
            false,
            || Ok(()),
        )
    }

    pub fn restart_local(
        &self,
        size: Size,
        prepare: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) -> io::Result<(Self, Receiver<()>, Worker)> {
        let cwd = self.shell_context().cwd.map(PathBuf::from);
        let blocks = self.shared.blocks.lock().unwrap().clone();
        Self::start_process(size, cwd, None, blocks, true, prepare)
    }

    pub fn local_restart_needed(&self) -> bool {
        !self.ssh
            && self.status() == Some("Shell exited.")
            && self.shell_context().prompt_revision > 0
    }

    pub fn restart_ssh(
        &self,
        size: Size,
        target: ssh::Target,
    ) -> io::Result<(Self, Receiver<()>, Worker)> {
        let blocks = self.shared.blocks.lock().unwrap().clone();
        Self::start_process(
            size,
            None,
            Some(SshLaunch::Saved(target)),
            blocks,
            false,
            || Ok(()),
        )
    }

    /// The question OpenSSH is waiting on the user for.
    pub fn ssh_prompt(&self) -> Option<ssh::askpass::SshPrompt> {
        self.shared.prompts.current()
    }

    /// Answer question `id`; `None` cancels the login.
    pub fn answer_ssh_prompt(&self, id: u64, answer: Option<zeroize::Zeroizing<String>>) {
        self.shared.prompts.answer(id, answer);
    }

    /// The password typed into the dialog, handed over once.
    pub fn take_ssh_password(&self) -> Option<zeroize::Zeroizing<String>> {
        self.shared.prompts.take_password()
    }

    pub fn is_ssh(&self) -> bool {
        self.ssh
    }

    fn start_process(
        size: Size,
        cwd: Option<PathBuf>,
        remote: Option<SshLaunch>,
        blocks: blocks::Blocks,
        fallback_cwd: bool,
        prepare: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) -> io::Result<(Self, Receiver<()>, Worker)> {
        let program = matches!(&remote, Some(SshLaunch::Program(..)));
        let ssh = remote.is_some() && !program;
        let (input, commands) = async_channel::bounded(64);
        let (changed, changes) = async_channel::bounded(1);
        let replies = Arc::new(Mutex::new(Vec::new()));
        let colors = Arc::new(Mutex::new(Colors::default()));
        let mut context = ShellContext::default();
        let disconnected = matches!(&remote, Some(SshLaunch::Disconnected));
        context.busy = program;
        if ssh && !disconnected {
            context.busy = true;
            context.ssh_stage(SshStage::PreparingTerminal);
        }
        let clipboard = Arc::default();
        let shared = Arc::new(Shared {
            prompts: Arc::new(ssh::askpass::Prompts::new(changed.clone())),
            shell_mode: AtomicBool::new(ssh),
            pty_fd: AtomicI32::new(-1),
            grid: Mutex::new(Term::new(
                Config {
                    scrolling_history: 20_000,
                    ..Config::default()
                },
                &size,
                Replies(replies.clone(), colors.clone(), Arc::clone(&clipboard)),
            )),
            size: Mutex::new(None),
            poller: Poller::new()?,
            replies,
            clipboard,
            status: Mutex::new(disconnected.then_some(Self::SSH_DISCONNECTED)),
            shell_context: Mutex::new(context),
            id: uuid::Uuid::new_v4(),
            remote_sockets: Mutex::new(None),
            remote_git_write: Mutex::new(()),
            search: Mutex::new(None),
            colors,
            blocks: Mutex::new(blocks),
            command: Mutex::new(None),
            ssh_submission: Mutex::new(None),
            predictor: Mutex::default(),
        });
        let terminal = Self {
            shared: shared.clone(),
            input,
            ssh,
            program,
        };
        if disconnected {
            commands.close();
            return Ok((
                terminal.clone(),
                changes,
                Worker {
                    thread: None,
                    terminal,
                },
            ));
        }
        let thread = thread::Builder::new()
            .name("rakit-pty".into())
            .spawn(move || {
                let result = if commands.is_closed() {
                    Ok(())
                } else if prepare().is_err() {
                    Err("The development data path is invalid.")
                } else {
                    let cwd = cwd.as_deref().filter(|path| !fallback_cwd || path.is_dir());
                    run_shell(&shared, size, cwd, remote, &commands, &changed)
                };
                let exited = if ssh {
                    "SSH connection closed."
                } else {
                    if program {
                        "Process exited."
                    } else {
                        "Shell exited."
                    }
                };
                {
                    let mut context = shared.shell_context.lock().unwrap();
                    context.ssh_startup = None;
                    // An ended program leaves nothing running behind the close prompt.
                    context.busy &= !program;
                }
                *shared.status.lock().unwrap() = Some(result.err().unwrap_or(exited));
                commands.close();
                let _ = changed.try_send(());
            })?;
        Ok((
            terminal.clone(),
            changes,
            Worker {
                thread: Some(thread),
                terminal,
            },
        ))
    }

    /// Apply user appearance and history preferences.
    pub fn configure(&self, colors: Colors, scrollback: usize, cursor: Caret, word_chars: &str) {
        // Semantic selection stops at these, except for characters the user counts as part of a word.
        let separators = ",│`|:\"' ()[]{}<>\t=;&!@#$%^*+?-./\\~"
            .chars()
            .filter(|c| !word_chars.contains(*c))
            .collect();
        *self.shared.colors.lock().unwrap() = colors;
        let shape = match cursor {
            Caret::Block => CursorShape::Block,
            Caret::Underline => CursorShape::Underline,
            Caret::Beam => CursorShape::Beam,
        };
        self.shared.grid.lock().unwrap().set_options(Config {
            scrolling_history: scrollback.clamp(100, 20_000),
            default_cursor_style: CursorStyle {
                shape,
                blinking: false,
            },
            semantic_escape_chars: separators,
            ..Config::default()
        });
    }

    /// Changes whenever a block is added or removed.
    pub fn blocks_revision(&self) -> u64 {
        self.shared.blocks.lock().unwrap().revision
    }

    pub fn next_block_id(&self) -> u64 {
        self.shared.blocks.lock().unwrap().next_id()
    }

    pub fn blocks(&self) -> Vec<Arc<Block>> {
        self.shared.blocks.lock().unwrap().snapshot()
    }

    pub fn alternate_screen(&self) -> bool {
        self.shared
            .grid
            .lock()
            .unwrap()
            .mode()
            .contains(TermMode::ALT_SCREEN)
    }

    pub fn screen_is_blank(&self) -> bool {
        let term = self.shared.grid.lock().unwrap();
        let grid = term.grid();
        grid.display_offset() == 0 && grid.display_iter().all(|cell| cell.is_empty())
    }

    /// Drop screen and scrollback, keeping the cursor line and terminal modes.
    pub fn clear(&self) -> bool {
        let mut term = self.shared.grid.lock().unwrap();
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return false;
        }
        self.shared.search.lock().unwrap().take();
        self.shared.blocks.lock().unwrap().clear();
        let buffer = term.grid_mut();
        let current = buffer[buffer.cursor.point.line].clone();
        buffer.reset_region(..);
        buffer.clear_history();
        buffer[Line(0)] = current;
        buffer.cursor.point.line = Line(0);
        term.selection = None;
        true
    }

    pub fn stop(&self) {
        self.input.close();
        let _ = self.shared.poller.notify();
    }

    pub fn shell_context(&self) -> ShellContext {
        self.shared.shell_context.lock().unwrap().clone()
    }

    /// The program that owns the PTY's foreground job, as `ps` reports its arguments.
    /// Blocking (spawns `ps`); call it from a background task only.
    pub fn foreground_command(&self) -> Option<String> {
        let fd = self.shared.pty_fd.load(Ordering::Acquire);
        if fd < 0 {
            return None;
        }
        let group = unsafe { libc::tcgetpgrp(fd) };
        if group <= 0 {
            return None;
        }
        let output = std::process::Command::new("/bin/ps")
            .args(["-o", "args=", "-p"])
            .arg(group.to_string())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }

    pub fn cancel_ssh_startup(&self, started: Instant) -> bool {
        let context = self.shared.shell_context.lock().unwrap();
        if context
            .ssh_startup
            .is_none_or(|progress| progress.started != started)
        {
            return false;
        }
        let cancelled = if self.ssh {
            self.input.close()
        } else {
            self.input.try_send(vec![0x03]).is_ok()
        };
        drop(context);
        let _ = self.shared.poller.notify();
        cancelled
    }

    pub fn remote_target(&self) -> Option<RemoteTarget> {
        RemoteTarget::new(self.clone())
    }

    /// Text a program copied since the last call.
    pub fn take_clipboard(&self) -> Option<String> {
        self.shared.clipboard.lock().unwrap().take()
    }

    pub fn status(&self) -> Option<&'static str> {
        *self.shared.status.lock().unwrap()
    }

    pub fn send(&self, text: &[u8]) -> bool {
        if text.is_empty() {
            return true;
        }
        if text == b"\x03" {
            let mut context = self.shared.shell_context.lock().unwrap();
            if let Some(pending) = self.shared.ssh_submission.lock().unwrap().take() {
                context.ssh_submission = Some((pending.id, false));
            }
        }
        if text.len() > 64 * 1024 || self.input.try_send(text.to_vec()).is_err() {
            return false;
        }
        self.predict(text);
        self.scroll(Scroll::Bottom);
        let _ = self.shared.poller.notify();
        true
    }

    /// Remember typing, so a slow echo can be drawn before it arrives. A local
    /// shell answers too quickly for that to happen, so SSH needs no detection.
    fn predict(&self, text: &[u8]) {
        let term = self.shared.grid.lock().unwrap();
        let mut predictor = self.shared.predictor.lock().unwrap();
        // Full-screen programs do not echo where the cursor is.
        if term.mode().contains(TermMode::ALT_SCREEN) {
            predictor.reset();
            return;
        }
        predictor.typed(text, cursor_at(&term), term.columns(), Instant::now());
    }

    /// Note a Ctrl+C sent to a working agent; confirm it after `CANCEL_WINDOW`.
    pub fn interrupt_agent(&self) -> Option<u64> {
        self.shared.shell_context.lock().unwrap().agent.interrupt()
    }

    /// Whether that interrupt cancelled the turn.
    pub fn settle_agent_interrupt(&self, token: u64) -> bool {
        self.shared
            .shell_context
            .lock()
            .unwrap()
            .agent
            .settle(token)
    }

    /// Forget a status that no later hook would clear.
    pub fn acknowledge_agent(&self) {
        let mut context = self.shared.shell_context.lock().unwrap();
        if !context.agent.tracked {
            context.agent.status = None;
        }
    }

    pub fn submit(&self, draft: &str) -> Result<(), &'static str> {
        self.submit_with_receipt(draft).map(|_| ())
    }

    pub fn submit_with_receipt(&self, draft: &str) -> Result<Option<u64>, &'static str> {
        let draft = draft.trim_end_matches('\r');
        if draft.is_empty() {
            return Ok(None);
        }
        if draft.len() >= 64 * 1024
            || draft
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err("The command contains unsupported characters or exceeds the size limit.");
        }
        let bracketed = {
            let term = self.shared.grid.lock().unwrap();
            if term.mode().contains(TermMode::ALT_SCREEN) {
                return Err("Use terminal input while a full-screen program is running.");
            }
            term.mode().contains(TermMode::BRACKETED_PASTE)
        };
        let mut context = self.shared.shell_context.lock().unwrap();
        // OpenSSH reads `~` after a line break as its own escape.
        let complex = draft.contains(['\n', '\t'])
            || draft.len() > 1023
            || context.remote && bracketed && draft.starts_with('~');
        if context.cwd.is_none() && context.remote_cwd.is_none() || context.busy {
            return Err("Wait for the shell prompt before submitting.");
        }
        let remote_shell = context
            .remote_history_host
            .as_ref()
            .map(|(shell, _, _)| shell.as_str());
        if (remote_shell == Some("bash")
            || context.remote_history.as_ref().is_some_and(|(zsh, _)| !zsh))
            && draft.lines().any(|line| line.len() > 1023)
        {
            return Err("SSH Bash commands are limited to 1,023 bytes per line.");
        }
        let (bytes, receipt) = if complex && remote_shell == Some("zsh") {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            // Keep literal line breaks out of OpenSSH's escape-character handling.
            let escaped = draft
                .replace('\\', "\\\\")
                .replace('\n', "\\n")
                .replace('\t', "\\t");
            *self.shared.ssh_submission.lock().unwrap() = Some(SshSubmission {
                id,
                session: context.remote_session,
                prompt: context.prompt_revision,
                deadline: Instant::now() + Duration::from_secs(5),
                payload: Some(format!("{escaped}\x1b[201~").into_bytes()),
                received: false,
            });
            (format!("\x1b[777~{id}:{};", draft.len()), Some(id))
        } else if complex {
            if !bracketed {
                return Err("The shell must support bracketed paste for this command.");
            }
            let pasted = if context.remote {
                guard_ssh_escapes(draft)
            } else {
                draft.into()
            };
            (format!("\x1b[200~{pasted}\x1b[201~\r"), None)
        } else {
            (format!("{draft}\r"), None)
        };
        if bytes.len() > 64 * 1024 {
            return Err("The command exceeds the size limit.");
        }
        context.busy = true;
        drop(context);
        if !self.shared.shell_mode.load(Ordering::Acquire) {
            *self.shared.command.lock().unwrap() = Some(draft.to_owned());
        }
        if self.send(bytes.as_bytes()) {
            Ok(receipt)
        } else {
            self.shared.shell_context.lock().unwrap().busy = false;
            self.shared.ssh_submission.lock().unwrap().take();
            self.shared.command.lock().unwrap().take();
            Err("Unable to submit the command.")
        }
    }

    pub fn resize(&self, size: Size) {
        if size.pty().is_ok() {
            self.shared.predictor.lock().unwrap().reset();
            *self.shared.size.lock().unwrap() = Some(size);
            let _ = self.shared.poller.notify();
        }
    }

    /// Editing a local draft should follow the prompt just like typing into the PTY.
    pub fn follow_prompt(&self) {
        let mut term = self.shared.grid.lock().unwrap();
        term.selection = None;
        term.scroll_display(Scroll::Bottom);
    }

    pub fn is_scrolled(&self) -> bool {
        self.shared.grid.lock().unwrap().grid().display_offset() != 0
    }

    pub fn scroll_lines(&self, lines: i32) {
        self.scroll(Scroll::Delta(lines));
    }

    fn scroll(&self, scroll: Scroll) {
        self.shared.grid.lock().unwrap().scroll_display(scroll);
    }

    /// Report a pointer event to a program that asked for it. Returns false when the
    /// event belongs to RaKit (no tracking, or Shift held to select locally).
    pub fn mouse(&self, row: usize, col: usize, event: Mouse, alt: bool, control: bool) -> bool {
        let mode = *self.shared.grid.lock().unwrap().mode();
        if !mode.intersects(TermMode::MOUSE_MODE) {
            return false;
        }
        // A full queue drops the report rather than delaying later input.
        if let Some(report) = mouse::report(mode, row, col, event, alt, control)
            && self.input.try_send(report).is_ok()
        {
            let _ = self.shared.poller.notify();
        }
        true
    }

    /// Whether the program asked for mouse reports, and so owns the wheel.
    pub fn mouse_tracking(&self) -> bool {
        self.shared
            .grid
            .lock()
            .unwrap()
            .mode()
            .intersects(TermMode::MOUSE_MODE)
    }

    /// Whether the program wants pointer movement without a held button.
    pub fn mouse_motion(&self) -> bool {
        self.shared
            .grid
            .lock()
            .unwrap()
            .mode()
            .contains(TermMode::MOUSE_MOTION)
    }

    /// Whether scrolling up would reveal scrollback.
    pub fn has_history(&self) -> bool {
        self.shared.grid.lock().unwrap().grid().history_size() > 0
    }

    /// Scroll by wheel: to the program when it tracks the mouse or owns the
    /// alternate screen, otherwise through the scrollback.
    pub fn wheel(&self, row: usize, col: usize, lines: i32, local: bool) {
        let mode = *self.shared.grid.lock().unwrap().mode();
        let count = lines.unsigned_abs().min(10);
        if !local && mode.intersects(TermMode::MOUSE_MODE) {
            for _ in 0..count {
                self.mouse(row, col, Mouse::Wheel { up: lines > 0 }, false, false);
            }
        } else if !local && mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let arrow: &[u8] = match (mode.contains(TermMode::APP_CURSOR), lines > 0) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1bOB",
                (false, true) => b"\x1b[A",
                (false, false) => b"\x1b[B",
            };
            self.send(&arrow.repeat(count as usize));
        } else {
            self.scroll_lines(lines);
        }
    }

    /// In Shell input mode the prompt and command output stay in the live grid.
    pub fn set_shell_mode(&self, enabled: bool) {
        self.shared.shell_mode.store(enabled, Ordering::Release);
    }

    pub fn application_cursor(&self) -> bool {
        self.shared
            .grid
            .lock()
            .unwrap()
            .mode()
            .contains(TermMode::APP_CURSOR)
    }

    pub fn bracketed_paste(&self) -> bool {
        self.shared
            .grid
            .lock()
            .unwrap()
            .mode()
            .contains(TermMode::BRACKETED_PASTE)
    }

    pub fn paste(&self, text: &str) -> bool {
        if text.len() > 64 * 1024 {
            return false;
        }
        let bracketed = self
            .shared
            .grid
            .lock()
            .unwrap()
            .mode()
            .contains(TermMode::BRACKETED_PASTE);
        self.send(&paste_bytes(text, bracketed))
    }

    pub fn select(&self, row: usize, col: usize, right: bool, extend: bool) {
        let mut term = self.shared.grid.lock().unwrap();
        let row = row.min(term.screen_lines() - 1) as i32;
        let col = col.min(term.columns() - 1);
        let point = Point::new(Line(row - term.grid().display_offset() as i32), Column(col));
        let side = if right { Side::Right } else { Side::Left };
        if extend {
            if let Some(selection) = &mut term.selection {
                selection.update(point, side);
            }
        } else {
            term.selection = Some(Selection::new(SelectionType::Simple, point, side));
        }
    }

    /// Select the word, or the whole logical line, under a visible cell.
    pub fn select_unit(&self, row: usize, col: usize, line: bool) {
        let mut term = self.shared.grid.lock().unwrap();
        let point = visible_point(&term, row, col);
        let kind = if line {
            SelectionType::Lines
        } else {
            SelectionType::Semantic
        };
        term.selection = Some(Selection::new(kind, point, Side::Left));
    }

    /// The `http` or `https` URL under a visible cell, following soft wraps.
    pub fn url_at(&self, row: usize, col: usize) -> Option<String> {
        const LIMIT: usize = 2048;
        let term = self.shared.grid.lock().unwrap();
        let point = visible_point(&term, row, col);
        if let Some(link) = term.grid()[point.line][point.column].hyperlink() {
            let uri = link.uri();
            return (uri.len() <= LIMIT
                && !uri.chars().any(|c| c.is_whitespace() || c.is_control())
                && reqwest::Url::parse(uri)
                    .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host()))
            .then(|| uri.to_owned());
        }
        let start = term.line_search_left(point);
        let end = term.line_search_right(point);
        let columns = term.columns();
        let mut chars = Vec::new();
        let mut clicked = None;
        let mut line = start.line;
        while line <= end.line && chars.len() < columns * 32 {
            for column in 0..columns {
                let cell = &term.grid()[line][Column(column)];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                if line == point.line && column == point.column.0 {
                    clicked = Some(chars.len());
                }
                chars.push(cell.c);
            }
            line += 1;
        }
        let clicked = clicked?;
        let boundary = |c: &char| c.is_whitespace() || c.is_control() || "\"'<>`".contains(*c);
        if chars.get(clicked).is_none_or(boundary) {
            return None;
        }
        let from = chars[..clicked]
            .iter()
            .rposition(boundary)
            .map_or(0, |i| i + 1);
        let to = chars[clicked..]
            .iter()
            .position(boundary)
            .map_or(chars.len(), |i| clicked + i);
        let word: String = chars[from..to].iter().collect();
        let at = word.find("https://").or_else(|| word.find("http://"))?;
        let url = word[at..].trim_end_matches(['.', ',', ';', ':', ')', ']', '}']);
        (url.len() <= LIMIT && !url.ends_with("//")).then(|| url.to_owned())
    }

    pub fn clear_search(&self) {
        self.shared.search.lock().unwrap().take();
    }

    /// Count grid matches and optionally move the active match.
    pub fn find(
        &self,
        needle: &str,
        navigate: Option<bool>,
        regex: bool,
        sensitive: bool,
        limit: usize,
    ) -> Option<(usize, Option<usize>)> {
        if needle.is_empty() || needle.len() > 256 || needle.chars().any(char::is_control) {
            return None;
        }
        // The inline flag overrides alacritty's smart case.
        let mut pattern = String::from(if sensitive { "(?-i)" } else { "(?i)" });
        for character in needle.chars() {
            if !regex && "\\.[]{}()*+?$^|".contains(character) {
                pattern.push('\\');
            }
            pattern.push(character);
        }
        let mut regex = RegexSearch::new(&pattern).ok()?;
        let mut term = self.shared.grid.lock().unwrap();
        let mut search = self.shared.search.lock().unwrap();
        let top = term.topmost_line();
        let bottom = term.bottommost_line();
        let first = Point::new(top, Column(0));
        let last = Point::new(bottom, term.last_column());
        let previous = search.as_ref().filter(|(query, _)| *query == pattern);
        let active = if let Some(backwards) = navigate {
            let direction = if backwards {
                Direction::Left
            } else {
                Direction::Right
            };
            let origin = match previous {
                Some((_, range)) if backwards => range.start().sub(&*term, Boundary::None, 1),
                Some((_, range)) => range.end().add(&*term, Boundary::None, 1),
                None if backwards => last,
                None => first,
            };
            term.search_next(&mut regex, origin, direction, direction.opposite(), None)
        } else {
            previous.map(|(_, range)| range.clone())
        };
        let mut count = 0;
        let mut current = None;
        for matched in
            RegexIter::new(last, first, Direction::Left, &*term, &mut regex).take(limit + 1)
        {
            count += 1;
            if active.as_ref() == Some(&matched) && count <= limit {
                current = Some(count);
            }
        }
        term.grid_mut().release_cached_rows(top.0, bottom.0 + 1);
        if navigate.is_some() {
            if let Some(range) = &active {
                let delta = -range.start().line.0 - term.grid().display_offset() as i32;
                term.scroll_display(Scroll::Delta(delta));
            }
            *search = active.map(|range| (pattern, range));
        }
        Some((count, current))
    }

    /// Take a selection that lies on one visible `row`, as its first column and length without
    /// the trailing blanks.
    pub fn take_row_selection(&self, row: usize) -> Option<(usize, usize)> {
        let mut term = self.shared.grid.lock().unwrap();
        let range = term.selection.as_ref()?.to_range(&term)?;
        let line = Line(row as i32 - term.grid().display_offset() as i32);
        if range.start.line != line || range.end.line != line {
            return None;
        }
        let length = term.selection_to_string()?.chars().count();
        term.selection = None;
        (length > 0).then_some((range.start.column.0, length))
    }

    pub fn copy(&self) -> Option<String> {
        let mut term = self.shared.grid.lock().unwrap();
        let range = term.renderable_content().selection;
        let text = term.selection_to_string();
        if let Some(range) = range {
            term.grid_mut()
                .release_cached_rows(range.start.line.0, range.end.line.0 + 1);
        }
        text
    }

    /// Screen rows in use from the top, for a running command drawn above the composer.
    pub fn content_rows(&self) -> usize {
        let term = self.shared.grid.lock().unwrap();
        let rows = term.screen_lines();
        if term.grid().display_offset() > 0 {
            return rows;
        }
        let used = |line: usize| {
            (0..term.columns()).any(|column| {
                let cell = &term.grid()[Line(line as i32)][Column(column)];
                cell.c != ' '
                    || cell.bg != Color::Named(NamedColor::Background)
                    || cell.flags.contains(Flags::INVERSE)
            })
        };
        let cursor = term.grid().cursor.point.line.0.max(0) as usize;
        let last = (cursor + 1..rows).rev().find(|&line| used(line));
        (last.unwrap_or(cursor) + 1).min(rows)
    }

    pub fn frame(&self) -> Frame {
        let mut term = self.shared.grid.lock().unwrap();
        let palette = *self.shared.colors.lock().unwrap();
        let visible = term.renderable_content();
        let highlight = self.shared.search.lock().unwrap();
        let highlight = highlight.as_ref().map(|(_, range)| range);
        let offset = visible.display_offset as i32;
        let point = visible.cursor.point;
        let caret = match visible.cursor.shape {
            CursorShape::Hidden => None,
            CursorShape::Beam => Some(Caret::Beam),
            CursorShape::Underline => Some(Caret::Underline),
            _ => Some(Caret::Block),
        };
        // Typing the server has not echoed yet, drawn underlined after the cursor.
        let predicted = self
            .shared
            .predictor
            .lock()
            .unwrap()
            .visible(Instant::now())
            .filter(|_| !visible.mode.contains(TermMode::ALT_SCREEN));
        let mut point = point;
        if let Some((line, col, typed)) = &predicted
            && point.line.0 == *line
        {
            point.column = Column(col + typed.len());
        }
        let row = point.line.0 + offset;
        let cursor = caret
            .filter(|_| (0..term.screen_lines() as i32).contains(&row))
            .map(|caret| (row as usize, point.column.0, caret));
        let mut runs: Vec<GlyphRun> = Vec::new();
        for cell in visible.display_iter {
            let row = (cell.point.line.0 + offset) as usize;
            let col = cell.point.column.0;
            let flags = cell.flags;
            if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let mut fg = color(cell.fg, visible.colors, &palette);
            let mut bg = color(cell.bg, visible.colors, &palette);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if flags.contains(Flags::DIM) {
                fg = dimmed(fg, bg);
            }
            if visible
                .selection
                .is_some_and(|range| range.contains(cell.point))
            {
                bg = palette.selection;
                fg = palette.selection_text.unwrap_or(fg);
            } else if highlight.is_some_and(|range| range.contains(&cell.point)) {
                bg = palette.highlight;
            }
            let width = if flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            let guess = predicted.as_ref().and_then(|(line, start, typed)| {
                let at = col.checked_sub(*start)?;
                (cell.point.line.0 == *line)
                    .then(|| typed.get(at).copied())
                    .flatten()
            });
            let c = if flags.contains(Flags::HIDDEN) {
                ' '
            } else {
                guess.unwrap_or(cell.c)
            };
            // A suggestion's grey must not color what was typed.
            if guess.is_some() {
                fg = palette.foreground;
            }
            let underline = guess.is_some() || flags.intersects(Flags::ALL_UNDERLINES);
            let strikeout = flags.contains(Flags::STRIKEOUT);
            if c == ' ' && bg == palette.background && !underline && !strikeout {
                continue;
            }
            let bold = flags.contains(Flags::BOLD);
            let italic = flags.contains(Flags::ITALIC);
            let combined = if c == ' ' { None } else { cell.zerowidth() };
            // Wide and combining glyphs use their own shaping run to preserve the next cell's column.
            if width == 1
                && combined.is_none()
                && let Some(last) = runs.last_mut()
                && last.text.is_ascii()
                && c.is_ascii()
                && last.row == row
                && last.col + last.width == col
                && last.fg == fg
                && last.bg == bg
                && last.bold == bold
                && last.italic == italic
                && last.underline == underline
                && last.strikeout == strikeout
            {
                last.text.push(c);
                last.width += 1;
            } else {
                let mut text = c.to_string();
                if let Some(chars) = combined {
                    text.extend(chars);
                }
                runs.push(GlyphRun {
                    row,
                    col,
                    width,
                    text,
                    fg,
                    bg,
                    bold,
                    italic,
                    underline,
                    strikeout,
                });
            }
        }
        let until = term.screen_lines() as i32 - offset;
        term.grid_mut().release_cached_rows(-offset, until);
        let caret_cell = (
            row.clamp(0, term.screen_lines() as i32 - 1) as usize,
            point.column.0,
        );
        Frame {
            runs,
            cursor,
            caret_cell,
        }
    }
}

/// The cursor as screen line and column.
fn cursor_at<T>(term: &Term<T>) -> (i32, usize) {
    let point = term.grid().cursor.point;
    (point.line.0, point.column.0)
}

fn reconcile(shared: &Shared, term: &Term<Replies>) {
    shared.predictor.lock().unwrap().output(
        cursor_at(term),
        |line, col| term.grid()[Line(line)][Column(col)].c,
        Instant::now(),
    );
}

fn visible_point<T>(term: &Term<T>, row: usize, col: usize) -> Point {
    let row = row.min(term.screen_lines() - 1) as i32;
    Point::new(
        Line(row - term.grid().display_offset() as i32),
        Column(col.min(term.columns() - 1)),
    )
}

/// Text to the PTY as a paste. Line ends become the return key, and a bracketed paste
/// cannot smuggle its own end marker or other escape sequences.
fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if !bracketed {
        return text.into_bytes();
    }
    let clean = text.replace(['\x1b', '\u{009b}'], "");
    format!("\x1b[200~{clean}\x1b[201~").into_bytes()
}

/// Keep a `~` from following a line break on the wire, where OpenSSH would take
/// it as its escape character: the paste is closed and reopened in between. This
/// holds for saved and hand-typed connections, whatever `EscapeChar` is set to.
fn guard_ssh_escapes(draft: &str) -> std::borrow::Cow<'_, str> {
    if draft.contains("\n~") {
        draft.replace("\n~", "\n\x1b[201~\x1b[200~~").into()
    } else {
        draft.into()
    }
}

/// SGR 2: two thirds of the way from the background to the text color.
fn dimmed(fg: u32, bg: u32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |color, shift| {
        let channel = (((fg >> shift) & 0xff) * 2 + ((bg >> shift) & 0xff)) / 3;
        color | channel << shift
    })
}

fn indexed_color(index: u8, palette: &Colors) -> u32 {
    match index {
        0..=15 => palette.ansi[index as usize],
        16..=231 => {
            let item = index as u32 - 16;
            let shade = |n| if n == 0 { 0 } else { 55 + n * 40 };
            (shade(item / 36) << 16) | (shade(item / 6 % 6) << 8) | shade(item % 6)
        }
        _ => (8 + 10 * (index as u32 - 232)) * 0x010101,
    }
}

fn color(
    color: Color,
    overrides: &alacritty_terminal::term::color::Colors,
    palette: &Colors,
) -> u32 {
    let rgb = match color {
        Color::Spec(rgb) => Some(rgb),
        Color::Indexed(index) => overrides[index as usize],
        Color::Named(name) => overrides[name],
    };
    if let Some(rgb) = rgb {
        return u32::from(rgb.r) << 16 | u32::from(rgb.g) << 8 | u32::from(rgb.b);
    }
    match color {
        Color::Indexed(index) => indexed_color(index, palette),
        Color::Named(NamedColor::Background) => palette.background,
        Color::Named(name) if (name as usize) < palette.ansi.len() => palette.ansi[name as usize],
        _ => palette.foreground,
    }
}

fn run_shell(
    shared: &Shared,
    size: Size,
    cwd: Option<&Path>,
    remote: Option<SshLaunch>,
    commands: &Receiver<Vec<u8>>,
    changed: &Sender<()>,
) -> Result<(), &'static str> {
    let failed = "The terminal session failed.";
    let pair = native_pty_system()
        .openpty(size.pty().map_err(|_| failed)?)
        .map_err(|_| failed)?;
    let mut read = pair.master.try_clone_reader().map_err(|_| failed)?;
    let mut write = pair.master.take_writer().map_err(|_| failed)?;
    let fd = pair.master.as_raw_fd().ok_or(failed)?;
    shared.pty_fd.store(fd, Ordering::Release);
    // The cloned PTY descriptors share the open-file status flags.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(failed);
    }

    let home = std::env::var_os("HOME").ok_or(failed)?;
    let cwd = cwd.unwrap_or_else(|| Path::new(&home));
    if !cwd.is_absolute()
        || !cwd.is_dir()
        || !cwd
            .to_str()
            .is_some_and(|path| path.len() <= 4096 && !path.chars().any(char::is_control))
    {
        return Err("The shell working directory is invalid.");
    }
    let program = matches!(&remote, Some(SshLaunch::Program(..)));
    let ssh = remote.is_some() && !program;
    let (mut shell, mut integration) = match remote {
        Some(SshLaunch::Program(program, args)) => {
            let mut command = CommandBuilder::new(program);
            command.args(args);
            (command, None)
        }
        Some(SshLaunch::Disconnected) => unreachable!("disconnected sessions have no worker"),
        Some(SshLaunch::Saved(target)) => {
            let (shell, integration) = shell::Integration::for_ssh(target, shared.prompts.clone())
                .map_err(|_| "Failed to prepare SSH integration.")?;
            let mut context = shared.shell_context.lock().unwrap();
            context.remote = true;
            context.remote_session = shell::next_ssh_session();
            (shell, Some(integration))
        }
        #[cfg(test)]
        Some(SshLaunch::Raw(command)) => (command, None),
        None => {
            let mut shell = CommandBuilder::new("/bin/zsh");
            shell.args(["-l", "-i"]);
            shell.env("SHELL", "/bin/zsh");
            // Instant Prompt buffers and scans our large OSC catalog before delivering ready.
            #[cfg(target_os = "linux")]
            shell.env("POWERLEVEL9K_INSTANT_PROMPT", "off");
            #[cfg(test)]
            {
                shell.env_remove("HISTFILE");
                shell.env("RAKIT_NATIVE_ISOLATED_HISTORY", "1");
            }
            #[cfg(test)]
            let test_dotdir = tempfile::tempdir().map_err(|_| failed)?;
            // A test that needs its own startup files marks its folder.
            #[cfg(test)]
            let user_dotdir = Some(
                if cwd.join(".rakit-test-zdotdir").is_file() {
                    cwd
                } else {
                    test_dotdir.path()
                }
                .as_os_str()
                .to_owned(),
            );
            #[cfg(not(test))]
            let user_dotdir = std::env::var_os("ZDOTDIR");
            let integration = shell::Integration::install(&mut shell, user_dotdir.as_deref())
                .map_err(|_| "Failed to prepare zsh integration.")?;
            (shell, Some(integration))
        }
    };
    shell.cwd(cwd);
    shell.env("TERM", "xterm-256color");
    shell.env("COLORTERM", "truecolor");
    shell.env("TERM_PROGRAM", "RaKit");
    if let Some(sockets) = integration
        .as_ref()
        .and_then(|integration| integration.sockets.as_ref())
    {
        *shared.remote_sockets.lock().unwrap() = Some(sockets.path().to_owned());
    }
    if commands.is_closed() {
        return Ok(());
    }
    let mut process = pair.slave.spawn_command(shell).map_err(|_| {
        if program {
            "Failed to start the process."
        } else if ssh {
            "Failed to start OpenSSH."
        } else {
            "Failed to start zsh."
        }
    })?;
    if ssh {
        shared
            .shell_context
            .lock()
            .unwrap()
            .ssh_stage(SshStage::OpeningConnection);
        let _ = changed.try_send(());
    }
    let Some(pid) = process.process_id() else {
        let _ = process.kill();
        let _ = process.wait();
        return Err(failed);
    };
    let mut child = child::ChildGuard::new(process, pid);
    if let Some(broker) = integration
        .as_ref()
        .and_then(|integration| integration.askpass.as_ref())
    {
        let _ = broker.set_client(pid);
    }
    drop(pair.slave);

    let fd = unsafe { BorrowedFd::borrow_raw(fd) };
    // The master remains alive until after the registration is removed.
    unsafe {
        shared
            .poller
            .add_with_mode(&fd, polling::Event::readable(1), PollMode::Level)
    }
    .map_err(|_| failed)?;
    let result = (|| {
        let mut parser: Processor = Processor::new();
        let mut bytes = [0; CHUNK];
        let mut input = Vec::new();
        let mut input_offset = 0;
        let mut replies = Vec::new();
        let mut reply_offset = 0;
        let mut events = Events::new();
        let mut exit_observed = false;
        // Start time of the running command; the first prompt also flushes startup output.
        let mut running: Option<Instant> = None;
        let mut first_prompt = true;
        // The next block holds the hand-typed `ssh` command, which ran here.
        let mut entering_ssh = false;
        let mut cwd: Option<String> = None;
        let mut remote_session = shared.shell_context.lock().unwrap().remote_session;
        while !commands.is_closed() {
            let submission_pending = {
                let mut context = shared.shell_context.lock().unwrap();
                let mut submission = shared.ssh_submission.lock().unwrap();
                if submission
                    .as_ref()
                    .is_some_and(|pending| Instant::now() >= pending.deadline)
                {
                    let pending = submission.take().unwrap();
                    context.ssh_submission = Some((pending.id, false));
                    if pending.payload.is_some()
                        && !context.executing
                        && context.remote_session == pending.session
                        && context.prompt_revision == pending.prompt
                    {
                        context.busy = false;
                        shared.command.lock().unwrap().take();
                    }
                    let _ = changed.try_send(());
                }
                submission.is_some()
            };
            if let Some(size) = shared.size.lock().unwrap().take() {
                pair.master
                    .resize(size.pty().map_err(|_| failed)?)
                    .map_err(|_| failed)?;
                shared.grid.lock().unwrap().resize(size);
                shared.search.lock().unwrap().take();
                let _ = changed.try_send(());
            }
            if input_offset == input.len() {
                write_pending(&mut write, &replies, &mut reply_offset).map_err(|_| failed)?;
                if reply_offset == replies.len() {
                    input = commands.try_recv().unwrap_or_default();
                    input_offset = 0;
                }
            }
            write_pending(&mut write, &input, &mut input_offset).map_err(|_| failed)?;
            // PTY activity, input, resize and stop wake the poller directly. Keep
            // the shorter fallback for SSH receipts and check for orphaned PTYs otherwise.
            let idle_poll = Duration::from_millis(if submission_pending { 100 } else { 500 });
            let sync_wait = parser
                .sync_timeout()
                .sync_timeout()
                .map(|deadline| deadline.saturating_duration_since(Instant::now()));
            if reply_offset == replies.len() {
                replies.clear();
                reply_offset = 0;
                if sync_wait == Some(Duration::ZERO) {
                    parser.stop_sync(&mut *shared.grid.lock().unwrap());
                    replies = std::mem::take(&mut *shared.replies.lock().unwrap());
                    let _ = changed.try_send(());
                    continue;
                }
                match read.read(&mut bytes) {
                    Ok(0) => break,
                    Ok(count) => {
                        let mut grid = shared.grid.lock().unwrap();
                        let Some(integration) = &mut integration else {
                            shared.search.lock().unwrap().take();
                            let cursor = grid.grid().cursor.point;
                            parser.advance(&mut *grid, &bytes[..count]);
                            reconcile(shared, &grid);
                            if grid.grid().cursor.point != cursor || bytes[..count].contains(&b'\n')
                            {
                                // Without prompt hooks, only the first PTY output is observable.
                                shared.shell_context.lock().unwrap().ssh_startup = None;
                            }
                            replies = std::mem::take(&mut *shared.replies.lock().unwrap());
                            drop(grid);
                            if parser.sync_bytes_count() < count {
                                let _ = changed.try_send(());
                            }
                            continue;
                        };
                        let mut current = shared.shell_context.lock().unwrap();
                        let mut context = current.clone();
                        let mut observing_startup = context
                            .ssh_startup
                            .is_some_and(|progress| !progress.has_output);
                        let mut startup_output = false;
                        let mut boundaries = Vec::new();
                        let mut duration = None;
                        integration.decoder.feed(
                            &bytes[..count],
                            |chunk| match chunk {
                                shell::Chunk::Output([]) => {}
                                shell::Chunk::Output(output) => {
                                    shared.search.lock().unwrap().take();
                                    let cursor = grid.grid().cursor.point;
                                    parser.advance(&mut *grid, output);
                                    startup_output |= observing_startup
                                        && (grid.grid().cursor.point != cursor
                                            || output.contains(&b'\n'));
                                }
                                shell::Chunk::SshStart => observing_startup = true,
                                shell::Chunk::SshEnter(session) => {
                                    remote_session = session;
                                    observing_startup = true;
                                    entering_ssh = true;
                                }
                                shell::Chunk::Busy => {
                                    running = Some(Instant::now());
                                    if shared.shell_mode.load(Ordering::Acquire) {
                                        return;
                                    }
                                    boundaries.push(false);
                                    // The prompt and echoed draft are shown by the block header.
                                    if shared.command.lock().unwrap().is_some() {
                                        blocks::reset(&mut grid);
                                    }
                                }
                                shell::Chunk::Ready => {
                                    let started = running.take();
                                    let elapsed = started.map(|at| at.elapsed());
                                    duration = Some(elapsed);
                                    if shared.shell_mode.load(Ordering::Acquire) {
                                        return;
                                    }
                                    if started.is_none() && !first_prompt {
                                        return;
                                    }
                                    first_prompt = false;
                                    let session = if std::mem::take(&mut entering_ssh) {
                                        0
                                    } else {
                                        remote_session
                                    };
                                    boundaries.push(true);
                                    if parser.sync_bytes_count() != 0 {
                                        parser.stop_sync(&mut *grid);
                                    }
                                    let palette = *shared.colors.lock().unwrap();
                                    let command = shared.command.lock().unwrap().take();
                                    let lines = blocks::capture(&mut grid, &palette);
                                    let mut list = shared.blocks.lock().unwrap();
                                    if command.as_deref().is_some_and(|c| c.trim() == "clear") {
                                        list.clear();
                                    } else if command.is_some() || !lines.is_empty() {
                                        list.push(blocks::Block {
                                            id: 0,
                                            command: command.unwrap_or_default(),
                                            cwd: cwd.clone(),
                                            remote_session: session,
                                            exit_status: None,
                                            seconds: elapsed.map(|duration| duration.as_secs_f64()),
                                            lines,
                                        });
                                    }
                                    blocks::reset(&mut grid);
                                }
                            },
                            &mut context,
                        );
                        let auth = context
                            .ssh_auth
                            .take()
                            .map(|auth| (auth, context.ssh_target.clone()));
                        // The password channel of a typed `ssh` ends with it.
                        if current.remote && !context.remote {
                            integration.askpass = None;
                            shared.prompts.forget_password();
                        }
                        reconcile(shared, &grid);
                        if startup_output
                            && !context.remote
                            && context
                                .ssh_startup
                                .is_some_and(|state| state.stage == SshStage::OpeningConnection)
                        {
                            // A raw fallback has no remote prompt hook.
                            context.ssh_startup = None;
                        } else if let Some(progress) = &mut context.ssh_startup {
                            progress.has_output |= startup_output;
                        }
                        if boundaries.last() == Some(&true) {
                            shared.blocks.lock().unwrap().finish(context.exit_status);
                        }
                        if boundaries.last() == Some(&true) {
                            cwd = context.remote_cwd.clone().or_else(|| context.cwd.clone());
                            remote_session = context.remote_session;
                        }
                        if let Some(duration) = duration {
                            context.command_duration = duration;
                        }
                        let ready = context.input_ready.take();
                        let received = context.input_received.take();
                        let done = context.input_done.take();
                        let mut submission = shared.ssh_submission.lock().unwrap();
                        if let Some(pending) = submission.as_mut() {
                            let same_session = context.remote_session == pending.session;
                            pending.received |= same_session
                                && received == Some(pending.id)
                                && pending.payload.is_none();
                            if same_session && pending.received && done == Some(pending.id) {
                                context.ssh_submission = Some((pending.id, true));
                                submission.take();
                            } else if !same_session || context.prompt_revision != pending.prompt {
                                context.ssh_submission = Some((pending.id, false));
                                submission.take();
                            } else if ready == Some(pending.id)
                                && Instant::now() < pending.deadline
                                && let Some(payload) = pending.payload.take()
                            {
                                shared.replies.lock().unwrap().extend(payload);
                                pending.deadline = Instant::now() + Duration::from_secs(8);
                            }
                        }
                        drop(submission);
                        *current = context;
                        drop(current);
                        replies = std::mem::take(&mut *shared.replies.lock().unwrap());
                        drop(grid);
                        // Reads the vault, so only once the UI can take the locks again.
                        if let Some((auth, target)) = auth {
                            let prompts = shared.prompts.clone();
                            integration.answer_ssh(auth, target.as_ref(), pid, prompts);
                        }
                        if parser.sync_bytes_count() < count {
                            let _ = changed.try_send(());
                        }
                        continue;
                    }
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(err) if err.raw_os_error() == Some(libc::EIO) => break,
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {}
                    Err(_) => return Err(failed),
                }
            }
            if exit_observed {
                break;
            }
            if child.exited().map_err(|_| failed)? {
                exit_observed = true;
                continue;
            }
            let writable = input_offset < input.len() || reply_offset < replies.len();
            if !writable && !commands.is_empty() {
                continue;
            }
            shared
                .poller
                .modify_with_mode(
                    fd,
                    polling::Event::new(1, replies.is_empty(), writable),
                    PollMode::Level,
                )
                .map_err(|_| failed)?;
            events.clear();
            let timeout = sync_wait
                .filter(|_| replies.is_empty())
                .map_or(idle_poll, |wait| wait.min(idle_poll));
            shared
                .poller
                .wait(&mut events, Some(timeout))
                .map_err(|_| failed)?;
        }
        let mut grid = shared.grid.lock().unwrap();
        if let Some(integration) = &mut integration {
            parser.advance(&mut *grid, &integration.decoder.finish());
        }
        if parser.sync_bytes_count() != 0 {
            parser.stop_sync(&mut *grid);
        }
        if !commands.is_closed()
            && let Some(started) = running
            && let Some(command) = shared.command.lock().unwrap().take()
        {
            let palette = *shared.colors.lock().unwrap();
            let lines = blocks::capture(&mut grid, &palette);
            shared.blocks.lock().unwrap().push(blocks::Block {
                id: 0,
                command,
                cwd,
                remote_session,
                exit_status: None,
                seconds: Some(started.elapsed().as_secs_f64()),
                lines,
            });
        }
        Ok(())
    })();
    shared.pty_fd.store(-1, Ordering::Release);
    let _ = shared.poller.delete(fd);
    // A child exiting with unread output can wait for the PTY to close.
    drop(read);
    drop(write);
    drop(pair.master);
    let cleanup = child
        .finish()
        .map_err(|_| "Unable to clean up the terminal session.");
    result.and(cleanup)
}

fn write_pending(write: &mut impl Write, bytes: &[u8], offset: &mut usize) -> io::Result<()> {
    while *offset < bytes.len() {
        match write.write(&bytes[*offset..]) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(count) => *offset += count,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
            Err(err) => return Err(err),
        }
    }
    Ok(())
}

#[cfg(test)]
mod behavior_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::PermissionsExt, time::Instant};

    #[test]
    fn shell_input_reports_command_duration_without_command_blocks() {
        let (terminal, _, worker) =
            Terminal::start(Size { cols: 80, rows: 24 }, None, || Ok(())).unwrap();
        terminal.set_shell_mode(true);
        let deadline = Instant::now() + Duration::from_secs(5);
        while terminal.shell_context().prompt_revision == 0 {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        assert!(terminal.send(b"sleep 0.05\r"));
        loop {
            let shell = terminal.shell_context();
            if let Some(duration) = shell.command_duration {
                assert!(duration >= Duration::from_millis(30));
                assert_eq!(shell.exit_status, Some(0));
                assert!(terminal.blocks().is_empty());
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        worker.join();
    }

    #[test]
    fn replaces_an_exited_local_shell_and_keeps_its_blocks() {
        let size = Size { cols: 80, rows: 24 };
        let (terminal, changes, worker) = Terminal::start(size, None, || Ok(())).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let wait_for = |test: &dyn Fn() -> bool| {
            while !test() {
                assert!(Instant::now() < deadline);
                let _ = changes.try_recv();
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait_for(&|| terminal.shell_context().prompt_revision > 0);
        terminal.submit("printf 'before exit'; exit").unwrap();
        wait_for(&|| terminal.local_restart_needed());
        worker.join();
        let (replacement, _, worker) = terminal.restart_local(size, || Ok(())).unwrap();
        assert!(!replacement.local_restart_needed());
        assert!(replacement.blocks().iter().any(|block| {
            block.exit_status.is_none() && block.command == "printf 'before exit'; exit"
        }));
        worker.join();
    }

    #[test]
    fn resolves_http_osc8_labels_only() {
        let (terminal, _, worker) = Terminal::disconnected_ssh(Size { cols: 50, rows: 5 }).unwrap();
        {
            let mut grid = terminal.shared.grid.lock().unwrap();
            let mut parser: Processor = Processor::new();
            parser.advance(
                &mut *grid,
                b"\x1b]8;;https://example.com\x07label\x1b]8;;\x07 \x1b]8;;file:///tmp/x\x07local\x1b]8;;\x07",
            );
        }
        assert_eq!(
            terminal.url_at(0, 2).as_deref(),
            Some("https://example.com")
        );
        assert_eq!(terminal.url_at(0, 7), None);
        worker.join();
    }

    #[test]
    fn a_typed_ssh_reads_the_saved_password_of_its_own_target() {
        ssh::use_saved_passwords(|target, port| {
            (target.name() == "ops@vault-fixture" && port == 22)
                .then(|| zeroize::Zeroizing::new(b"fixture-secret".to_vec()))
        });
        let fixture = tempfile::tempdir().unwrap();
        let client = fixture.path().join("ssh");
        // Stands in for OpenSSH: its askpass helper is this test binary.
        std::fs::write(
            &client,
            r#"#!/bin/sh
[ "$1" = -G ] && { printf 'sessiontype default\nrequesttty auto\nport 22\n'; exit; }
[ -n "$SSH_ASKPASS" ] || { printf 'NO-ASKPASS\n'; exit 0; }
case "$*" in
  *root@*) answers=typed-root,- ;;
  *) answers=fixture-secret,typed-again ;;
esac
if RAKIT_TEST_AUTH_ANSWERS=$answers RAKIT_TEST_AUTH_MODE=peer RAKIT_TEST_AUTH_PATH="$RAKIT_NATIVE_SSH_ASKPASS_SOCKET" \
  "$SSH_ASKPASS" --exact ssh::askpass::tests::socket_peer_fixture --test-threads=1 >/dev/null 2>&1
then printf "SERVED[$answers]\n"; else printf 'REFUSED\n'; fi
"#,
        )
        .unwrap();
        std::fs::set_permissions(client, std::fs::Permissions::from_mode(0o700)).unwrap();
        let (terminal, _, _worker) = Terminal::start(
            Size {
                cols: 100,
                rows: 24,
            },
            None,
            || Ok(()),
        )
        .unwrap();
        // What the dialog would do, one entry per question; `None` cancels.
        let answers = std::cell::RefCell::new(std::collections::VecDeque::from([
            Some("typed-again"),
            Some("typed-root"),
            None,
        ]));
        let rejected = std::cell::RefCell::new(Vec::new());
        let wait = |after: u64| {
            let deadline = Instant::now() + Duration::from_secs(7);
            loop {
                let context = terminal.shell_context();
                if !context.busy && context.prompt_revision > after {
                    break context.prompt_revision;
                }
                if let Some(prompt) = terminal.ssh_prompt() {
                    assert_eq!(prompt.kind, ssh::askpass::PromptKind::Password);
                    rejected.borrow_mut().push(prompt.rejected);
                    let answer = answers
                        .borrow_mut()
                        .pop_front()
                        .expect("unexpected question");
                    terminal.answer_ssh_prompt(
                        prompt.id,
                        answer.map(|text| zeroize::Zeroizing::new(text.to_owned())),
                    );
                }
                assert!(Instant::now() < deadline, "the shell did not return");
                thread::sleep(Duration::from_millis(10));
            }
        };
        let printed = |marker: &str| {
            terminal
                .blocks()
                .iter()
                .any(|block| block.output().contains(marker))
        };
        let ready = wait(0);
        terminal
            .submit(&format!(
                "export PATH='{}':\"$PATH\"",
                fixture.path().display()
            ))
            .unwrap();
        let ready = wait(ready);
        terminal.submit("ssh ops@vault-fixture").unwrap();
        let ready = wait(ready);
        assert!(printed("SERVED[fixture-secret,typed-again]"));
        // The connection ended, so what was typed into it is gone.
        assert!(terminal.take_ssh_password().is_none());
        // Another user: nothing saved, so the dialog is asked, then cancelled.
        terminal.submit("ssh root@vault-fixture").unwrap();
        let ready = wait(ready);
        assert!(printed("SERVED[typed-root,-]"));
        assert_eq!(*rejected.borrow(), [true, false, true]);
        assert!(terminal.ssh_prompt().is_none());
        terminal
            .submit("print -r -- \"LEFT[${SSH_ASKPASS-}]\"")
            .unwrap();
        wait(ready);
        assert!(printed("LEFT[]"));
    }

    #[test]
    fn manual_ssh_restores_the_local_prompt_after_remote_commands() {
        let fixture = tempfile::tempdir().unwrap();
        let client = fixture.path().join("ssh");
        std::fs::write(
            &client,
            r#"#!/bin/sh
case "$1" in
  -G) printf 'sessiontype default\nrequesttty auto\n'; exit ;;
  -tt) ;;
  *) printf 'RAW-SSH-FIXTURE\n'; exit ;;
esac
for arg do
  if [ "$arg" = rejected ]; then
    printf 'FAILED-SSH-FIXTURE\n'
    exit 255
  fi
  remote=$arg
done
export HOME=$RAKIT_FIXTURE_HOME ZDOTDIR=$RAKIT_FIXTURE_HOME SHELL=/bin/zsh
cd "$HOME" || exit
stty -echo
printf 'AUTH-FIXTURE\n'
IFS= read -r auth || exit
stty echo
[ "$auth" = PTY-INPUT-FIXTURE ] || exit 255
printf 'REMOTE-LOGIN-FIXTURE\n'
exec /bin/sh -c "$remote"
"#,
        )
        .unwrap();
        std::fs::set_permissions(client, std::fs::Permissions::from_mode(0o700)).unwrap();
        let remote_home = fixture.path().join("remote");
        std::fs::create_dir(&remote_home).unwrap();
        std::fs::write(remote_home.join(".zshrc"), "PROMPT='fixture> '\n").unwrap();
        let (terminal, _, worker) = Terminal::start(
            Size {
                cols: 100,
                rows: 24,
            },
            None,
            || Ok(()),
        )
        .unwrap();
        let wait = |predicate: &dyn Fn(&ShellContext) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(7);
            loop {
                let context = terminal.shell_context();
                if predicate(&context) {
                    break context;
                }
                assert!(terminal.status().is_none(), "PTY terminated unexpectedly");
                assert!(
                    Instant::now() < deadline,
                    "SSH fixture did not reach its next prompt"
                );
                thread::sleep(Duration::from_millis(10));
            }
        };
        let local = wait(&|shell| shell.cwd.is_some());
        terminal
            .submit(&format!(
                "export RAKIT_FIXTURE_HOME='{}' PATH='{}':\"$PATH\"",
                remote_home.display(),
                fixture.path().display(),
            ))
            .unwrap();
        wait(&|shell| !shell.busy && shell.prompt_revision > local.prompt_revision);
        terminal.submit("ssh -p 2222 fixture").unwrap();
        let authenticating = wait(&|shell| {
            shell.remote
                && shell.busy
                && shell.ssh_startup.is_some_and(|startup| startup.has_output)
                && terminal
                    .frame()
                    .runs
                    .iter()
                    .any(|run| run.text.contains("AUTH-FIXTURE"))
        });
        assert_eq!(authenticating.remote_cwd, None);
        let progress = authenticating.ssh_startup.unwrap();
        assert_eq!(progress.stage, SshStage::OpeningConnection);
        assert!(
            progress.has_output,
            "authentication output must reveal the PTY"
        );
        assert!(terminal.submit("unexpected composer input").is_err());
        assert!(terminal.send(b"PTY-INPUT-FIXTURE\r"));
        let connected = wait(&|shell| shell.remote && !shell.busy);
        assert!(connected.ssh_startup.is_none());
        assert!(!terminal.cancel_ssh_startup(progress.started));
        assert_eq!(connected.remote_cwd.as_deref(), remote_home.to_str());
        assert_eq!(connected.cwd, None);
        let (shell, user, hostname) = connected.remote_history_host.as_ref().unwrap();
        assert_eq!(shell, "zsh");
        assert!(!user.is_empty() && !hostname.is_empty());
        assert_eq!(connected.exit_status, None);
        assert_eq!(
            connected.ssh_target.as_ref().map(|target| target.name()),
            Some("fixture:2222".to_owned())
        );
        assert!(
            terminal
                .blocks()
                .iter()
                .any(|block| block.command == "ssh -p 2222 fixture" && block.remote_session == 0)
        );

        terminal
            .submit("printf 'REMOTE-COMMAND-FIXTURE\\n'")
            .unwrap();
        let remote_prompt =
            wait(&|shell| !shell.busy && shell.prompt_revision > connected.prompt_revision);
        assert!(remote_prompt.remote);
        assert_eq!(remote_prompt.exit_status, Some(0));
        let payload = format!("é{}\tend\n~.\\nsecond line", "x".repeat(2048));
        let draft = format!("printf '%s' '{payload}' > receipt-fixture");
        let id = terminal.submit_with_receipt(&draft).unwrap().unwrap();
        wait(&|shell| shell.ssh_submission == Some((id, true)) && !shell.busy);
        assert_eq!(
            std::fs::read_to_string(remote_home.join("receipt-fixture")).unwrap(),
            payload
        );
        let accepted = terminal.shell_context().prompt_revision;
        terminal.submit("zle -D _rakit_ssh_submit").unwrap();
        wait(&|shell| !shell.busy && shell.prompt_revision > accepted);
        let id = terminal
            .submit_with_receipt("touch rejected-fixture\n:")
            .unwrap()
            .unwrap();
        wait(&|shell| shell.ssh_submission == Some((id, false)));
        assert!(!remote_home.join("rejected-fixture").exists());
        let rejected = terminal.shell_context().prompt_revision;
        assert!(terminal.send(b"\x03"));
        wait(&|shell| !shell.busy && shell.prompt_revision > rejected);
        terminal.submit("exit").unwrap();
        let restored = wait(&|shell| {
            !shell.busy && !shell.remote && shell.prompt_revision > remote_prompt.prompt_revision
        });
        assert_eq!(restored.cwd, local.cwd);
        assert_eq!(restored.remote_cwd, None);
        assert_eq!(restored.remote_history_host, None);
        assert_eq!(restored.ssh_target, None);

        terminal.submit("ssh fixture uptime").unwrap();
        let raw = wait(&|shell| !shell.busy && shell.prompt_revision > restored.prompt_revision);
        assert!(!raw.remote);
        terminal.submit("ssh rejected").unwrap();
        let failed = wait(&|shell| !shell.busy && shell.prompt_revision > raw.prompt_revision);
        assert!(!failed.remote);
        assert_eq!(failed.cwd, local.cwd);
        assert_eq!(failed.exit_status, Some(255));
        let blocks = terminal.blocks();
        assert!(
            blocks
                .iter()
                .any(|block| block.command == "ssh -p 2222 fixture")
        );
        for marker in [
            "REMOTE-LOGIN-FIXTURE",
            "REMOTE-COMMAND-FIXTURE",
            "RAW-SSH-FIXTURE",
            "FAILED-SSH-FIXTURE",
        ] {
            assert!(
                blocks
                    .iter()
                    .flat_map(|block| &block.lines)
                    .any(|line| line.text.contains(marker)),
                "missing {marker}"
            );
        }
        assert!(
            blocks
                .iter()
                .flat_map(|block| &block.lines)
                .all(|line| !line.text.contains("PTY-INPUT-FIXTURE"))
        );
        terminal.submit("ssh fixture").unwrap();
        let retry = wait(&|shell| {
            shell.remote && shell.ssh_startup.is_some_and(|startup| startup.has_output)
        });
        assert!(terminal.cancel_ssh_startup(retry.ssh_startup.unwrap().started));
        let cancelled = wait(&|shell| {
            !shell.busy && !shell.remote && shell.prompt_revision > failed.prompt_revision
        });
        assert!(cancelled.ssh_startup.is_none());
        worker.join();
    }

    #[test]
    fn a_tilde_never_follows_a_line_break_over_ssh() {
        assert_eq!(
            guard_ssh_escapes("cat <<E\n~.\n~\nE"),
            "cat <<E\n\x1b[201~\x1b[200~~.\n\x1b[201~\x1b[200~~\nE"
        );
        assert_eq!(guard_ssh_escapes("ls ~\nls"), "ls ~\nls");
    }

    #[test]
    fn remote_bash_refuses_an_oversized_line_before_enqueuing_it() {
        let (terminal, _, _worker) =
            Terminal::disconnected_ssh(Size { cols: 80, rows: 24 }).unwrap();
        {
            let mut context = terminal.shared.shell_context.lock().unwrap();
            context.remote_cwd = Some("/fixture".into());
            context.remote_history = Some((false, String::new()));
        }
        let mut parser: Processor = Processor::new();
        parser.advance(&mut *terminal.shared.grid.lock().unwrap(), b"\x1b[?2004h");
        assert_eq!(
            terminal.submit(&"é".repeat(512)),
            Err("SSH Bash commands are limited to 1,023 bytes per line.")
        );
        assert!(!terminal.shell_context().busy);
        assert!(terminal.shared.command.lock().unwrap().is_none());
    }

    #[test]
    fn remote_pty_keeps_output_in_the_grid() {
        let mut command = CommandBuilder::new("/bin/echo");
        command.arg("RAKIT-RAW-FIXTURE");
        let (terminal, _, worker) = Terminal::start_process(
            Size { cols: 80, rows: 24 },
            None,
            Some(SshLaunch::Raw(command)),
            blocks::Blocks::default(),
            false,
            || Ok(()),
        )
        .unwrap();
        terminal.set_shell_mode(false);
        let deadline = Instant::now() + Duration::from_secs(5);
        while terminal.status().is_none() {
            assert!(Instant::now() < deadline, "PTY fixture did not exit");
            thread::sleep(Duration::from_millis(10));
        }
        assert!(terminal.is_ssh());
        assert_eq!(terminal.status(), Some("SSH connection closed."));
        assert!(
            terminal
                .frame()
                .runs
                .iter()
                .any(|run| run.text.contains("RAKIT-RAW-FIXTURE"))
        );
        assert!(terminal.shell_context().cwd.is_none());
        assert!(terminal.blocks().is_empty());
        worker.join();
    }

    #[test]
    fn live_find_counts_grid_matches_and_tracks_navigation() {
        let mut command = CommandBuilder::new("/usr/bin/printf");
        command.arg("needle NEEDLE\nother\n");
        let (terminal, _, worker) = Terminal::start_process(
            Size { cols: 80, rows: 24 },
            None,
            Some(SshLaunch::Raw(command)),
            blocks::Blocks::default(),
            false,
            || Ok(()),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while terminal.status().is_none() {
            assert!(Instant::now() < deadline, "PTY fixture did not exit");
            thread::sleep(Duration::from_millis(10));
        }
        worker.join();

        assert_eq!(
            terminal.find("needle", None, false, false, 10),
            Some((2, None))
        );
        assert_eq!(
            terminal.find("needle", Some(true), false, false, 10),
            Some((2, Some(1)))
        );
        assert_eq!(
            terminal.find("needle", Some(true), false, false, 10),
            Some((2, Some(2)))
        );
        assert_eq!(
            terminal.find("needle", None, false, true, 10),
            Some((1, None))
        );
        assert_eq!(
            terminal.find("needle", None, false, false, 1),
            Some((2, None))
        );
        assert_eq!(terminal.find("(", None, true, false, 10), None);
    }

    #[test]
    fn foreground_command_names_the_running_job() {
        let (terminal, _, worker) =
            Terminal::start(Size { cols: 80, rows: 24 }, None, || Ok(())).unwrap();
        terminal.set_shell_mode(true);
        let deadline = Instant::now() + Duration::from_secs(10);
        while terminal.shell_context().prompt_revision == 0 {
            assert!(Instant::now() < deadline, "shell prompt did not appear");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(terminal.send(b"sleep 30\r"));
        let deadline = Instant::now() + Duration::from_secs(10);
        let found = loop {
            // Until the job takes the terminal, the probe still names the idle shell.
            if let Some(command) = terminal.foreground_command().filter(|c| c == "sleep 30") {
                break command;
            }
            assert!(Instant::now() < deadline, "foreground job was not reported");
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(found, "sleep 30");
        assert!(terminal.send(&[0x03]));
        drop(worker);
    }

    #[test]
    fn shell_round_trip_resize_and_descendant_cleanup() {
        let (terminal, _, worker) =
            Terminal::start(Size { cols: 80, rows: 24 }, None, || Ok(())).unwrap();
        // Keep output on the grid instead of moving it into a command block.
        terminal.set_shell_mode(true);
        terminal.resize(Size { cols: 91, rows: 28 });
        assert!(terminal.send(b"stty -echo; stty size | tr ' ' ':'; sleep 300 & printf '\\116\\101\\124\\111\\126\\105:%s\\n' $!\r"));
        let deadline = Instant::now() + Duration::from_secs(5);
        let pid = loop {
            let mut rows = vec![String::new(); 28];
            for run in terminal.frame().runs {
                rows[run.row].push_str(&run.text);
            }
            if let Some(pid) = rows.iter().find_map(|row| {
                row.strip_prefix("NATIVE:")?
                    .trim()
                    .parse::<libc::pid_t>()
                    .ok()
            }) {
                assert!(rows.iter().any(|row| row == "28:91"));
                break pid;
            }
            assert!(Instant::now() < deadline, "PTY fixture did not finish");
            thread::sleep(Duration::from_millis(10));
        };
        assert!(pid > 1);
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
        worker.join();
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(
                Instant::now() < deadline,
                "PTY descendant survived shutdown"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
#[test]
fn cold_history_preserves_cells_search_and_reflow() {
    use alacritty_terminal::{event::VoidListener, index::Direction, term::search::RegexSearch};
    let mut term = Term::new(Config::default(), &Size { cols: 24, rows: 6 }, VoidListener);
    let mut parser: Processor = Processor::new();
    let original = "awal-café-語界-pemisah-終端-akhir";
    parser.advance(
        &mut term,
        format!("\x1b[38;2;20;90;240m{original}\x1b[0m\r\n").as_bytes(),
    );
    for _ in 0..96 {
        parser.advance(&mut term, b"tail\r\n");
    }
    // The upstream regex iterates base cells, omitting combining extras.
    let base = original.replace('\u{0301}', "");
    let mut search = RegexSearch::new(&base).unwrap();
    let find = |term: &Term<VoidListener>, search: &mut RegexSearch| {
        term.search_next(
            search,
            Point::new(term.topmost_line(), Column(0)),
            Direction::Right,
            Side::Left,
            None,
        )
        .unwrap()
    };
    let before = find(&term, &mut search);
    assert!(before.start().line.0 < -64);
    assert_eq!(
        term.grid()[Point::new(before.start().line, Column(8))].zerowidth(),
        Some(&['\u{0301}'][..])
    );
    term.resize(Size { cols: 47, rows: 6 });
    let after = find(&term, &mut search);
    let mut selection = Selection::new(SelectionType::Simple, *after.start(), Side::Left);
    selection.update(*after.end(), Side::Right);
    term.selection = Some(selection);
    assert_eq!(term.selection_to_string().as_deref(), Some(original));
    assert_eq!(
        term.grid()[*after.start()].fg,
        Color::Spec(Rgb {
            r: 20,
            g: 90,
            b: 240
        })
    );
    term.resize(Size { cols: 18, rows: 6 });
    assert!(find(&term, &mut search).start().line.0 < -64);
}
