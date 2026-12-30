use super::*;
use alacritty_terminal::grid::Scroll;
use std::time::Duration;

impl Terminal {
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

    /// Request at most one context per prompt, without sending the draft to the shell.
    pub fn kube_context(&self, draft: &str) -> Option<KubeContext> {
        let mut shell = self.shared.shell_context.lock().unwrap();
        if shell.busy
            || shell.remote
            || shell.kube_commands.is_empty()
            || shell.prompt_revision == 0
        {
            return None;
        }
        let command = draft.split_whitespace().next()?.rsplit('/').next()?;
        if !shell.kube_commands.split('|').any(|name| name == command) {
            return None;
        }
        let requested = *shell.kube_requested.get_or_insert_with(|| {
            let _ = self.shared.poller.notify();
            Instant::now()
        });
        Some(match &shell.kube_label {
            Some(label) if !label.is_empty() => KubeContext::Ready(label.clone()),
            None if requested.elapsed() < Duration::from_secs(3) => KubeContext::Loading,
            _ => KubeContext::Unavailable,
        })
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
}

/// Text to the PTY as a paste. Line ends become the return key, and a bracketed paste
/// cannot smuggle its own end marker or other escape sequences.
pub(super) fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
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
pub(super) fn guard_ssh_escapes(draft: &str) -> std::borrow::Cow<'_, str> {
    if draft.contains("\n~") {
        draft.replace("\n~", "\n\x1b[201~\x1b[200~~").into()
    } else {
        draft.into()
    }
}
