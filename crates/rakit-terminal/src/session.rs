use super::*;
use std::io;

impl Terminal {
    pub fn start(
        size: Size,
        cwd: Option<PathBuf>,
        prepare: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) -> io::Result<(Self, Receiver<()>, Worker)> {
        Self::start_local(size, cwd, true, prepare)
    }

    pub fn start_local(
        size: Size,
        cwd: Option<PathBuf>,
        lazy_nvm: bool,
        prepare: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) -> io::Result<(Self, Receiver<()>, Worker)> {
        Self::start_process(
            size,
            cwd,
            Launch::Local { lazy_nvm },
            blocks::Blocks::default(),
            false,
            prepare,
        )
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
            Launch::Program(program, args),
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
            Launch::Saved(target),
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
            Launch::Disconnected,
            Default::default(),
            false,
            || Ok(()),
        )
    }

    pub fn restart_local(
        &self,
        size: Size,
        lazy_nvm: bool,
        prepare: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) -> io::Result<(Self, Receiver<()>, Worker)> {
        let cwd = self.shell_context().cwd.map(PathBuf::from);
        let blocks = self.shared.blocks.lock().unwrap().clone();
        Self::start_process(size, cwd, Launch::Local { lazy_nvm }, blocks, true, prepare)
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
        Self::start_process(size, None, Launch::Saved(target), blocks, false, || Ok(()))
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

    pub(super) fn start_process(
        size: Size,
        cwd: Option<PathBuf>,
        remote: Launch,
        blocks: blocks::Blocks,
        fallback_cwd: bool,
        prepare: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) -> io::Result<(Self, Receiver<()>, Worker)> {
        let program = matches!(&remote, Launch::Program(..));
        let ssh = !matches!(remote, Launch::Local { .. }) && !program;
        let (input, commands) = async_channel::bounded(64);
        let (changed, changes) = async_channel::bounded(1);
        let replies = Arc::new(Mutex::new(Vec::new()));
        let colors = Arc::new(Mutex::new(Colors::default()));
        let mut context = ShellContext::default();
        let disconnected = matches!(&remote, Launch::Disconnected);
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
                    pty::run_shell(&shared, size, cwd, remote, &commands, &changed)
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
}
