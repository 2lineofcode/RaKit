use super::*;
use polling::{Events, PollMode};
use portable_pty::{CommandBuilder, native_pty_system};
use std::{
    io::{self, Read, Write},
    os::fd::BorrowedFd,
    path::Path,
    time::Duration,
};

const CHUNK: usize = 8192;

fn reconcile(shared: &Shared, term: &Term<Replies>) {
    shared.predictor.lock().unwrap().output(
        cursor_at(term),
        |line, col| term.grid()[Line(line)][Column(col)].c,
        Instant::now(),
    );
}

pub(super) fn run_shell(
    shared: &Shared,
    size: Size,
    cwd: Option<&Path>,
    remote: Launch,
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
    let program = matches!(&remote, Launch::Program(..));
    let ssh = !matches!(remote, Launch::Local { .. }) && !program;
    let (mut shell, mut integration) = match remote {
        Launch::Program(program, args) => {
            let mut command = CommandBuilder::new(program);
            command.args(args);
            (command, None)
        }
        Launch::Disconnected => unreachable!("disconnected sessions have no worker"),
        Launch::Saved(target) => {
            let (shell, integration) = shell::Integration::for_ssh(target, shared.prompts.clone())
                .map_err(|_| "Failed to prepare SSH integration.")?;
            let mut context = shared.shell_context.lock().unwrap();
            context.remote = true;
            context.remote_session = shell::next_ssh_session();
            (shell, Some(integration))
        }
        #[cfg(test)]
        Launch::Raw(command) => (command, None),
        Launch::Local { lazy_nvm } => {
            let mut shell = CommandBuilder::new("/bin/zsh");
            shell.args(["-l", "-i"]);
            shell.env("SHELL", "/bin/zsh");
            // Instant Prompt buffers and scans our large OSC catalog before delivering ready.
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
            let integration =
                shell::Integration::install(&mut shell, user_dotdir.as_deref(), lazy_nvm)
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
        let mut kube_revision = 0;
        // The next block holds the hand-typed `ssh` command, which ran here.
        let mut entering_ssh = false;
        let mut cwd: Option<String> = None;
        let mut remote_session = shared.shell_context.lock().unwrap().remote_session;
        while !commands.is_closed() {
            let (submission_pending, request_kube) = {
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
                let request = context.kube_requested.is_some()
                    && !context.busy
                    && !context.remote
                    && context.prompt_revision != kube_revision;
                if request {
                    kube_revision = context.prompt_revision;
                }
                (submission.is_some(), request)
            };
            if request_kube
                && let Some(integration) = &integration
                && integration.request_kube().is_err()
            {
                shared.shell_context.lock().unwrap().kube_label = Some(String::new());
                let _ = changed.try_send(());
            }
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
    let closing_local = commands.is_closed() && !ssh && !program;
    if closing_local
        && let Some(integration) = &integration
        && shared.shell_context.lock().unwrap().prompt_revision == 0
    {
        integration.finish_history_read();
    }
    // A child exiting with unread output can wait for the PTY to close.
    drop(read);
    drop(write);
    drop(pair.master);
    if closing_local {
        // SIGHUP starts Zsh's final history save. Keep the PID owned until it finishes.
        let deadline = Instant::now() + Duration::from_millis(250);
        while Instant::now() < deadline && matches!(child.exited(), Ok(false)) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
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
mod tests {
    use super::write_pending;
    use std::io::{self, Write};

    struct Writer {
        available: usize,
        written: Vec<u8>,
    }

    impl Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.available == 0 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let n = self.available.min(bytes.len());
            self.written.extend_from_slice(&bytes[..n]);
            self.available -= n;
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn partial_write_resumes_at_the_first_unsent_byte() {
        let bytes = "a界b".as_bytes();
        let mut writer = Writer {
            available: 2,
            written: Vec::new(),
        };
        let mut offset = 0;
        write_pending(&mut writer, bytes, &mut offset).unwrap();
        assert_eq!(offset, 2);
        writer.available = bytes.len();
        write_pending(&mut writer, bytes, &mut offset).unwrap();
        assert_eq!(offset, bytes.len());
        assert_eq!(writer.written, bytes);
    }
}
