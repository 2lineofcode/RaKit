use super::startup::zsh_startup;
use portable_pty::CommandBuilder;
use std::{ffi::OsStr, fs, time::Instant};

/// Read the rendered PS1 from an input-free login PTY on a background thread.
pub fn preview_prompt(cancelled: &std::sync::atomic::AtomicBool) -> Option<String> {
    capture_prompt(
        &std::env::var_os("HOME")?,
        std::env::var_os("ZDOTDIR").as_deref(),
        cancelled,
    )
}

pub(super) fn capture_prompt(
    home: &OsStr,
    user_dotdir: Option<&OsStr>,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Option<String> {
    use std::{io::Read, sync::atomic::Ordering, time::Duration};

    if cancelled.load(Ordering::Acquire) {
        return None;
    }
    let directory = tempfile::Builder::new()
        .prefix("rakit-prompt-")
        .tempdir()
        .ok()?;
    for (name, script) in zsh_startup(false) {
        fs::write(directory.path().join(name), script).ok()?;
    }
    let token = uuid::Uuid::new_v4().simple().to_string();
    let script = r#"
function _rakit_preview_prompt() {
  local status_before_preview=$?
  local rendered
  rendered=$(
    function _rakit_preview_status() { return "$1"; }
    _rakit_preview_status "$status_before_preview"
    builtin print -rnP -- "$PROMPT"
  ) 2>/dev/null
  builtin printf '\033]777;RAKIT_PREVIEW;start\007%s\033]777;RAKIT_PREVIEW;end\007' "${rendered[1,4096]}"
  unset HISTFILE
  builtin exit
}
precmd_functions+=(_rakit_preview_prompt)
"#.replace("RAKIT_PREVIEW", &token);
    fs::write(directory.path().join("integration.zsh"), script).ok()?;

    let mut command = CommandBuilder::new("/bin/zsh");
    command.args(["-l", "-i"]);
    command.cwd(home);
    command.env("HOME", home);
    command.env("TERM", "xterm-256color");
    command.env(
        "RAKIT_USER_ZDOTDIR_SET",
        if user_dotdir.is_some() { "1" } else { "0" },
    );
    command.env("RAKIT_USER_ZDOTDIR", user_dotdir.unwrap_or_default());
    command.env("ZDOTDIR", directory.path());
    let size = crate::Size {
        cols: 100,
        rows: 12,
    };
    let pair = portable_pty::native_pty_system()
        .openpty(size.pty().ok()?)
        .ok()?;
    let mut reader = pair.master.try_clone_reader().ok()?;
    let fd = pair.master.as_raw_fd()?;
    if cancelled.load(Ordering::Acquire) {
        return None;
    }
    let mut process = pair.slave.spawn_command(command).ok()?;
    let Some(pid) = process.process_id() else {
        let _ = process.kill();
        let _ = process.wait();
        return None;
    };
    let mut child = crate::child::ChildGuard::new(process, pid);
    drop(pair.slave);
    let start = format!("\x1b]777;{token};start\x07");
    let end = format!("\x1b]777;{token};end\x07");
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut bytes = Vec::new();
    let mut chunk = [0; 4096];
    let mut descriptor = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    while bytes.len() < 64 * 1024 && Instant::now() < deadline && !cancelled.load(Ordering::Acquire)
    {
        // SAFETY: the master owns fd throughout this poll.
        if unsafe { libc::poll(&mut descriptor, 1, 40) } <= 0 {
            continue;
        }
        let count = reader.read(&mut chunk).ok()?;
        if count == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..count]);
        if let Some(offset) = bytes
            .windows(start.len())
            .position(|part| part == start.as_bytes())
        {
            let body = &bytes[offset + start.len()..];
            if let Some(end) = body
                .windows(end.len())
                .position(|part| part == end.as_bytes())
            {
                child.finish().ok()?;
                return prompt_text(&body[..end], size);
            }
        }
    }
    None
}

fn prompt_text(bytes: &[u8], size: crate::Size) -> Option<String> {
    use crate::{Column, Config, Dimensions, Flags, Line, Processor, Term};

    let mut term = Term::new(
        Config::default(),
        &size,
        alacritty_terminal::event::VoidListener,
    );
    let mut parser: Processor = Processor::new();
    parser.advance(&mut term, bytes);
    let mut lines = Vec::new();
    for line in 0..=term.grid().cursor.point.line.0 {
        let mut text = String::new();
        for col in 0..term.columns() {
            let cell = &term.grid()[Line(line)][Column(col)];
            if !cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                text.push(cell.c);
                if let Some(marks) = cell.zerowidth() {
                    text.extend(marks);
                }
            }
        }
        lines.push(text.trim_end().to_owned());
    }
    let text = lines.join("\n");
    (!text.trim().is_empty()).then_some(text)
}
