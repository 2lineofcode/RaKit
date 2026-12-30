//! Terminal sessions and the shared state between a PTY worker and its callers.

pub mod agent;
pub mod ai;

mod attachment_image;
mod blocks;
mod child;
pub mod codex;
mod colors;
pub mod completion;
pub mod explorer;
mod frame;
pub mod git;
mod input;
mod mouse;
mod predict;
mod process_wait;
mod pty;
mod remote_history;
mod remote_tools;
mod selection;
mod session;
mod shell;
pub mod ssh;

pub use agent::{AgentStatus, CANCEL_WINDOW};
pub use blocks::{Block, OutputLine, Span};
pub use child::{ChildGuard, kill_session};
pub use colors::Colors;
pub use mouse::Mouse;
pub use remote_tools::RemoteTarget;
pub use shell::{KubeContext, ShellContext, SshStage, SshStartup, preview_prompt};

use alacritty_terminal::{
    event::{Event, EventListener},
    grid::{Dimensions, GridCell},
    index::{Column, Line},
    term::{Config, Term, TermMode, cell::Flags, search::Match},
    vte::ansi::{CursorShape, CursorStyle, Processor, Rgb},
};
use async_channel::{Receiver, Sender};
use polling::Poller;
use portable_pty::PtySize;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::Instant,
};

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
                    _ => colors::indexed_color(index as u8, &colors),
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

enum Launch {
    Local {
        lazy_nvm: bool,
    },
    /// One program in the PTY, without zsh or shell integration.
    Program(std::path::PathBuf, Vec<String>),
    Saved(ssh::Target),
    Disconnected,
    #[cfg(test)]
    Raw(portable_pty::CommandBuilder),
}

impl Terminal {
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
}

/// The cursor as screen line and column.
fn cursor_at<T>(term: &Term<T>) -> (i32, usize) {
    let point = term.grid().cursor.point;
    (point.line.0, point.column.0)
}

#[cfg(test)]
mod behavior_tests;

#[cfg(test)]
mod tests;
