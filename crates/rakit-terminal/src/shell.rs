use crate::{
    agent::{AgentState, Event, hooks::Agent},
    completion::ShellCatalog,
};
use portable_pty::CommandBuilder;
use std::{ffi::OsStr, fs, io, path::Path, sync::Arc, time::Instant};
use tempfile::TempDir;

const OSC: &str = "\x1b]777;rakit;";
const MAX_PATH: usize = 4096;
const MAX_FRAME: usize = 3 * MAX_PATH + 64;
const MAX_CATALOG: usize = 128 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SshStage {
    PreparingTerminal,
    CheckingConfig,
    OpeningConnection,
    StartingRemoteShell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SshStartup {
    pub stage: SshStage,
    pub started: Instant,
    /// True once PTY output has moved the cursor or advanced a line.
    pub has_output: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SshAuth {
    pub pid: u32,
    /// The port OpenSSH resolved from its options and config.
    pub port: u16,
    /// Names the reply file the wrapper waits for.
    pub request: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellContext {
    pub cwd: Option<String>,
    /// The last local folder, kept while an SSH connection hides `cwd`.
    pub local_cwd: Option<String>,
    /// Remote paths are display-only. Local I/O uses `cwd`.
    pub remote_cwd: Option<String>,
    pub remote: bool,
    /// The active SSH connection. Zero denotes the local shell.
    pub remote_session: u64,
    /// The typed `ssh` destination, when a saved host could reproduce it.
    pub ssh_target: Option<rakit_core::ssh::Target>,
    /// The `ssh` process about to start, waiting to hear about a password.
    pub(crate) ssh_auth: Option<SshAuth>,
    /// Remote shell, user and hostname from the integrated shell.
    pub remote_history_host: Option<(String, String, String)>,
    /// Counts this shell's manual connections; `manual-ssh.zsh` names sockets by it.
    pub(crate) ssh_generation: u64,
    pub ssh_startup: Option<SshStartup>,
    pub busy: bool,
    pub prompt_revision: u64,
    pub(crate) input_ready: Option<u64>,
    pub(crate) input_received: Option<u64>,
    pub(crate) input_done: Option<u64>,
    pub ssh_submission: Option<(u64, bool)>,
    /// The shell reported that a command started; `busy` is already set on submit.
    pub executing: bool,
    pub exit_status: Option<u8>,
    pub command_duration: Option<std::time::Duration>,
    /// Names known to the shell, for completion.
    pub catalog: Arc<ShellCatalog>,
    pub remote_catalog: Arc<ShellCatalog>,
    /// Whether the server's history file is zsh's, and its path.
    pub(crate) remote_history: Option<(bool, String)>,
    /// Unreported until the first local prompt. An empty path disables import.
    local_history_file: Option<String>,
    local_history_default: bool,
    pub agent: AgentState,
}

impl ShellContext {
    pub fn local_history(&self) -> Vec<String> {
        if self.remote {
            return Vec::new();
        }
        let paths = if let Some(path) = self.local_history_file.as_deref() {
            if path.is_empty() {
                return Vec::new();
            }
            if Path::new(path).is_absolute() {
                vec![path.into()]
            } else if let Some(cwd) = &self.cwd {
                vec![Path::new(cwd).join(path)]
            } else {
                return Vec::new();
            }
        } else if self.local_history_default && !self.catalog.home.is_empty() {
            [".zsh_history", ".zhistory"]
                .map(|name| Path::new(&self.catalog.home).join(name))
                .into()
        } else {
            return Vec::new();
        };
        paths
            .iter()
            .find_map(|path| crate::remote_history::read_local(path).ok())
            .unwrap_or_default()
    }

    pub(crate) fn ssh_stage(&mut self, stage: SshStage) {
        let progress = self.ssh_startup.get_or_insert_with(|| SshStartup {
            stage,
            started: Instant::now(),
            has_output: false,
        });
        progress.stage = stage;
    }
}

/// Identifies one SSH connection across all panes.
pub(crate) fn next_ssh_session() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Terminal output, split at the shell's command boundaries.
pub(crate) enum Chunk<'a> {
    Output(&'a [u8]),
    Busy,
    SshStart,
    SshEnter(u64),
    Ready,
}

pub(crate) struct Integration {
    _directory: Option<TempDir>,
    pub(crate) sockets: Option<TempDir>,
    pub(crate) decoder: Decoder,
    pub(crate) askpass: Option<crate::ssh::askpass::Broker>,
}

impl Integration {
    /// Give a typed `ssh` that waits the channel it asks through, with the
    /// saved password if there is one. `shell` is the pane's process, whose
    /// child it must be.
    pub(crate) fn answer_ssh(
        &mut self,
        auth: SshAuth,
        target: Option<&rakit_core::ssh::Target>,
        shell: u32,
        prompts: std::sync::Arc<crate::ssh::askpass::Prompts>,
    ) {
        prompts.forget_password();
        let Some(sockets) = &self.sockets else { return };
        self.askpass = None;
        let reply = crate::ssh::askpass::child_of(auth.pid, shell)
            .then(|| {
                let password =
                    target.and_then(|target| crate::ssh::saved_password(target, auth.port));
                // Never hand a saved password to a key nobody has confirmed.
                let strict = if password.is_some() { "strict\n" } else { "" };
                let broker = crate::ssh::askpass::Broker::listen(password, Some(prompts)).ok()?;
                broker.set_client(auth.pid).ok()?;
                let [helper, socket] = broker.helper().ok()?;
                let text = format!("{}\n{}\n{strict}", helper.to_str()?, socket.to_str()?);
                self.askpass = Some(broker);
                Some(text)
            })
            .flatten()
            .unwrap_or_default();
        // Renamed into place, so the shell never reads half of it.
        let name = sockets.path().join(format!("a-{}", auth.request));
        let partial = name.with_extension("part");
        if fs::write(&partial, reply).is_ok() {
            let _ = fs::rename(partial, name);
        }
    }

    pub(crate) fn for_ssh(
        mut target: crate::ssh::Target,
        prompts: std::sync::Arc<crate::ssh::askpass::Prompts>,
    ) -> io::Result<(CommandBuilder, Self)> {
        let sockets = tempfile::Builder::new()
            .prefix("rakit-mux-")
            .tempdir_in("/tmp")?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let remote = uuid::Uuid::new_v4().simple().to_string();
        let agent = uuid::Uuid::new_v4().simple().to_string();
        let bootstrap = remote_bootstrap(&remote, &agent, target.cwd.as_deref());
        let password = target.password.take().and_then(|read| read());
        let mut command = target.command(
            Some((&sockets.path().join("m-1"), &bootstrap)),
            password.is_some(),
        );
        let askpass = crate::ssh::askpass::Broker::listen(password, Some(prompts))
            .ok()
            .filter(|broker| broker.arm(&mut command).is_ok());
        Ok((
            command,
            Self {
                _directory: None,
                sockets: Some(sockets),
                askpass,
                decoder: Decoder::new(&token)
                    .with_remote(&remote)
                    .with_agents(&agent),
            },
        ))
    }

    pub(crate) fn install(
        command: &mut CommandBuilder,
        user_dotdir: Option<&OsStr>,
    ) -> io::Result<Self> {
        let directory = tempfile::Builder::new().prefix("rakit-shell-").tempdir()?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let remote = uuid::Uuid::new_v4().simple().to_string();
        let sockets = tempfile::Builder::new()
            .prefix("rakit-mux-")
            .tempdir_in("/tmp")
            .ok();
        // A remote host gets its own token, never this pane's.
        let remote_agent = uuid::Uuid::new_v4().simple().to_string();
        for (name, script) in zsh_startup() {
            fs::write(directory.path().join(name), script)?;
        }
        let mut script = include_str!("native-shell.zsh").replace("RAKIT_NATIVE_TOKEN", &token);
        script.push('\n');
        script.push_str(
            &include_str!("manual-ssh.zsh")
                .replace("RAKIT_CONTROL", &token)
                .replace(
                    "RAKIT_SOCKET_DIR",
                    &quote(
                        sockets
                            .as_ref()
                            .and_then(|dir| dir.path().to_str())
                            .unwrap_or_default(),
                    ),
                )
                .replace(
                    "RAKIT_BOOTSTRAP",
                    &quote(&remote_bootstrap(&remote, &remote_agent, None)),
                ),
        );
        let notify_token = uuid::Uuid::new_v4().simple().to_string();
        script.push('\n');
        script.push_str(
            &include_str!("codex/notify-env.sh").replace("RAKIT_NOTIFY_MARKER", &notify_token),
        );
        if let Some(launch) = crate::codex::pane_launch() {
            let relay = directory.path().join("codex-notify.sh");
            fs::write(&relay, launch.relay.as_bytes())?;
            if let Some(relay) = relay.to_str() {
                script.push_str(&launch.wrapper(relay));
            }
        }
        fs::write(directory.path().join("integration.zsh"), script)?;
        command.env("RAKIT_USER_ZDOTDIR", user_dotdir.unwrap_or(OsStr::new("")));
        command.env(
            "RAKIT_USER_ZDOTDIR_SET",
            if user_dotdir.is_some() { "1" } else { "0" },
        );
        command.env("ZDOTDIR", directory.path());
        Ok(Self {
            _directory: Some(directory),
            sockets,
            askpass: None,
            decoder: Decoder::new(&token)
                .with_remote(&remote)
                .with_agents(&notify_token)
                .with_agents(&remote_agent),
        })
    }
}

/// Read the rendered PS1 from an input-free login PTY on a background thread.
pub fn preview_prompt(cancelled: &std::sync::atomic::AtomicBool) -> Option<String> {
    capture_prompt(
        &std::env::var_os("HOME")?,
        std::env::var_os("ZDOTDIR").as_deref(),
        cancelled,
    )
}

fn capture_prompt(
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
    for (name, script) in zsh_startup() {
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

fn zsh_startup() -> impl Iterator<Item = (&'static str, String)> {
    [".zshenv", ".zprofile", ".zshrc", ".zlogin"].into_iter().map(|name| {
            let mut script = String::new();
            if name == ".zshenv" {
                // The composer is the prompt here. Powerlevel10k's instant prompt
                // captures what the shell prints while starting, which made the
                // first prompt take most of a minute, and left a dead prompt over SSH.
                script.push_str("typeset -gi __p9k_instant_prompt_disabled=1\n");
                script.push_str(
                    "typeset -g _rakit_integration_dir=$ZDOTDIR\n\
                     typeset -g _rakit_user_dotdir=${RAKIT_USER_ZDOTDIR-}\n\
                     typeset -g _rakit_user_dotdir_set=${RAKIT_USER_ZDOTDIR_SET:-0}\n\
                     unset RAKIT_USER_ZDOTDIR RAKIT_USER_ZDOTDIR_SET\n",
                );
            }
            let restore = "if [[ $_rakit_user_dotdir_set == 1 ]]; then ZDOTDIR=$_rakit_user_dotdir; else unset ZDOTDIR; fi\n";
            script.push_str(restore);
            script.push_str(&format!("if [[ -r \"${{ZDOTDIR-$HOME}}/{name}\" ]]; then builtin source \"${{ZDOTDIR-$HOME}}/{name}\"; fi\n"));
            script.push_str("_rakit_user_dotdir_set=${+ZDOTDIR}\n_rakit_user_dotdir=${ZDOTDIR-}\n");
            if name == ".zlogin" {
                script.push_str("builtin source \"$_rakit_integration_dir/integration.zsh\"\n");
                script.push_str(restore);
            } else {
                script.push_str("if [[ ! -o rcs ]]; then\n builtin source \"$_rakit_integration_dir/integration.zsh\"\n");
                script.push_str(restore);
                script.push_str("else ZDOTDIR=$_rakit_integration_dir; fi\n");
            }
        (name, script)
    })
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// `agent` is the token the remote shell's agent hooks report with. It is not `token`, so
/// programs on the server cannot forge the shell's own markers.
fn remote_bootstrap(token: &str, agent: &str, cwd: Option<&str>) -> String {
    let mut script = cwd.map_or_else(String::new, |path| {
        format!("cd -- {} || exit 1\n", quote(path))
    });
    script.push_str(&include_str!("ssh-bootstrap.sh").replace("RAKIT_REMOTE_TOKEN", token));
    let prompt = format!(
        "{}\n{}",
        include_str!("ssh-remote-prompt.sh").replace("RAKIT_REMOTE_TOKEN", token),
        include_str!("codex/notify-env.sh").replace("RAKIT_NOTIFY_MARKER", agent),
    );
    let bash = format!("{}\n{prompt}", include_str!("ssh-bash-startup.sh"));
    for (name, body) in zsh_startup().chain([("integration.zsh", prompt), ("bashrc", bash)]) {
        script.push_str(&format!(
            "cat >\"$dir/{name}\" <<'RAKIT_SCRIPT' || exit 1\n{body}\nRAKIT_SCRIPT\n"
        ));
    }
    script.push_str(
        "umask \"$saved_umask\"\n\
         case ${SHELL##*/} in\n\
         bash) \"$SHELL\" --rcfile \"$dir/bashrc\" -i;;\n\
         zsh) RAKIT_USER_ZDOTDIR_SET=${ZDOTDIR+1} RAKIT_USER_ZDOTDIR=${ZDOTDIR-} ZDOTDIR=$dir \"$SHELL\" -il;;\n\
         esac\n",
    );
    format!("sh -c {}", quote(&script))
}

#[derive(Clone, Copy)]
enum Notice {
    /// The older Codex relay.
    Relay(Event),
    Hook(Agent, Event),
}

pub(crate) struct Decoder {
    prefix: Vec<u8>,
    remote: Vec<u8>,
    /// Starts every agent frame; `notices` are the whole frames under this pane's own token.
    notify: Vec<u8>,
    notices: Vec<(Vec<u8>, Notice)>,
    pending: Vec<u8>,
}

impl Decoder {
    fn new(token: &str) -> Self {
        Self {
            prefix: format!("{OSC}{token};").into_bytes(),
            remote: Vec::new(),
            notify: Vec::new(),
            notices: Vec::new(),
            pending: Vec::new(),
        }
    }

    fn with_agents(mut self, token: &str) -> Self {
        self.notify = b"\x1b]777;rakit-notify;".to_vec();
        let notices = [("approval", Event::Blocked), ("turn-complete", Event::Done)]
            .into_iter()
            .map(|(name, event)| {
                let frame = format!("codex;{token};{name}\x07");
                (frame.into_bytes(), Notice::Relay(event))
            })
            .chain(Agent::ALL.into_iter().flat_map(|agent| {
                Event::ALL.map(|(name, event)| {
                    let frame = format!("agent;{token};{};{name}\x07", agent.name());
                    (frame.into_bytes(), Notice::Hook(agent, event))
                })
            }));
        self.notices.extend(notices);
        self
    }

    fn with_remote(mut self, token: &str) -> Self {
        self.remote = format!("{OSC}{token};").into_bytes();
        self
    }

    pub(crate) fn feed(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(Chunk<'_>),
        context: &mut ShellContext,
    ) {
        // Every integration frame starts with ESC ], possibly split across reads.
        if self.pending.is_empty() && !bytes.contains(&b']') && !bytes.ends_with(b"\x1b") {
            emit(Chunk::Output(bytes));
            return;
        }
        self.pending.extend_from_slice(bytes);
        let mut pending = self.pending.as_slice();
        loop {
            let find = |prefix: &[u8]| {
                (!prefix.is_empty())
                    .then(|| {
                        pending
                            .windows(prefix.len())
                            .position(|part| part == prefix)
                    })
                    .flatten()
            };
            let shell = [(false, &self.prefix), (true, &self.remote)]
                .into_iter()
                .filter_map(|(remote, prefix)| find(prefix).map(|start| (start, remote, prefix)))
                .min_by_key(|&(start, _, _)| start);
            if let Some(start) =
                find(&self.notify).filter(|&at| shell.is_none_or(|(s, _, _)| at < s))
            {
                let payload = &pending[start + self.notify.len()..];
                if let Some((frame, notice)) = self
                    .notices
                    .iter()
                    .find(|(frame, _)| payload.starts_with(frame))
                {
                    emit(Chunk::Output(&pending[..start]));
                    match *notice {
                        Notice::Relay(event) => context.agent.relay(event),
                        Notice::Hook(agent, event) => {
                            context.agent.name = Some(agent.name());
                            context.agent.apply(event)
                        }
                    }
                    pending = &payload[frame.len()..];
                    continue;
                }
                if self
                    .notices
                    .iter()
                    .any(|(frame, _)| frame.starts_with(payload))
                {
                    emit(Chunk::Output(&pending[..start]));
                    let retain = pending.len() - start;
                    self.pending.drain(..self.pending.len() - retain);
                    return;
                }
                // Not a frame after all: pass the prefix through.
                let end = start + self.notify.len();
                emit(Chunk::Output(&pending[..end]));
                pending = &pending[end..];
                continue;
            }
            let Some((start, remote, prefix)) = shell else {
                break;
            };
            emit(Chunk::Output(&pending[..start]));
            pending = &pending[start..];
            let payload = &pending[prefix.len()..];
            let limit = if payload.starts_with(b"catalog;") {
                MAX_CATALOG
            } else {
                MAX_FRAME
            };
            if let Some(end) = payload.iter().position(|&byte| byte == 7) {
                let frame = &payload[..end];
                let accepted = end <= limit
                    && if remote {
                        decode_remote(frame, context)
                    } else {
                        decode(frame, context)
                    };
                if !accepted {
                    emit(Chunk::Output(&pending[..prefix.len() + end + 1]));
                } else if frame == b"busy" {
                    emit(Chunk::Busy);
                } else if !remote && matches!(frame, b"ssh-check" | b"ssh-opening") {
                    emit(Chunk::SshStart);
                } else if !remote && frame == b"ssh-enter" {
                    emit(Chunk::SshEnter(context.remote_session));
                } else if frame.starts_with(b"ready;") {
                    emit(Chunk::Ready);
                }
                pending = &payload[end + 1..];
            } else if payload.len() > limit {
                emit(Chunk::Output(&pending[..prefix.len()]));
                pending = payload;
            } else {
                let retain = pending.len();
                self.pending.drain(..self.pending.len() - retain);
                return;
            }
        }
        let tail = [&self.prefix, &self.remote, &self.notify]
            .iter()
            .filter_map(|prefix| {
                (1..prefix.len().min(pending.len() + 1))
                    .rev()
                    .find(|&len| pending.ends_with(&prefix[..len]))
            })
            .max()
            .unwrap_or(0);
        emit(Chunk::Output(&pending[..pending.len() - tail]));
        self.pending.drain(..self.pending.len() - tail);
    }

    pub(crate) fn finish(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pending)
    }
}

fn decode(frame: &[u8], context: &mut ShellContext) -> bool {
    if frame == b"ssh-check" {
        context.ssh_stage(SshStage::CheckingConfig);
        return true;
    }
    if frame == b"ssh-opening" {
        context.ssh_stage(SshStage::OpeningConnection);
        return true;
    }
    if matches!(frame, b"ssh-enter" | b"ssh-leave") {
        context.remote = frame == b"ssh-enter";
        if context.remote {
            context.ssh_stage(SshStage::OpeningConnection);
            context.ssh_generation = context.ssh_generation.saturating_add(1);
            context.remote_session = next_ssh_session();
        } else {
            context.remote_session = 0;
            context.ssh_startup = None;
        }
        context.remote_cwd = None;
        context.remote_catalog = Arc::default();
        context.remote_history = None;
        context.remote_history_host = None;
        context.ssh_target = None;
        context.ssh_auth = None;
        context.cwd = None;
        context.agent.clear();
        context.busy = true;
        context.executing = true;
        return true;
    }
    if let Some(target) = frame.strip_prefix(b"ssh-target;") {
        let Ok(target) = std::str::from_utf8(target) else {
            return false;
        };
        let mut fields = target.split('\x1e');
        let (Some(destination), Some(login), Some(port), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return false;
        };
        context.ssh_target = context
            .remote
            .then(|| rakit_core::ssh::Target::parse(destination, login, port))
            .flatten();
        return true;
    }
    if let Some(request) = frame.strip_prefix(b"ssh-auth;") {
        let Ok(request) = std::str::from_utf8(request) else {
            return false;
        };
        let mut fields = request.split('\x1e');
        let (Some(pid), Some(port), Some(request), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return false;
        };
        let (Ok(pid), Ok(port), Ok(request)) = (pid.parse(), port.parse(), request.parse()) else {
            return false;
        };
        context.ssh_auth = context.remote.then_some(SshAuth { pid, port, request });
        return true;
    }
    if frame == b"busy" {
        context.busy = true;
        context.executing = true;
        return true;
    }
    if frame == b"history-default" {
        context.local_history_default = true;
        return true;
    }
    if let Some(path) = frame.strip_prefix(b"history;") {
        let Ok(path) = std::str::from_utf8(path) else {
            return false;
        };
        if path.len() > MAX_PATH || path.chars().any(char::is_control) {
            return false;
        }
        context.local_history_file = Some(path.to_owned());
        return true;
    }
    if let Some(catalog) = frame.strip_prefix(b"catalog;") {
        return decode_catalog(catalog, &mut context.catalog);
    }
    let Some((cwd, rest)) = std::str::from_utf8(frame)
        .ok()
        .and_then(|frame| frame.strip_prefix("ready;"))
        .and_then(|frame| frame.split_once('\x1e'))
    else {
        return false;
    };
    let (home, rest) = rest.split_once('\x1e').unwrap_or((rest, ""));
    let (cdpath, exit_status) = match rest.split_once('\x1e') {
        Some((cdpath, status)) => {
            let Ok(status) = status.parse::<u8>() else {
                return false;
            };
            (cdpath, Some(status))
        }
        None => (rest, None),
    };
    let valid_text = |path: &str| path.len() <= MAX_PATH && !path.chars().any(char::is_control);
    let valid_path =
        |path: &str| valid_text(path) && (path.is_empty() || Path::new(path).is_absolute());
    if !valid_path(cwd) || !valid_path(home) || !valid_text(cdpath) {
        return false;
    }
    let catalog = &context.catalog;
    if catalog.cwd != cwd || catalog.home != home || catalog.cdpath != cdpath {
        let catalog = Arc::make_mut(&mut context.catalog);
        catalog.cwd = cwd.to_owned();
        catalog.home = home.to_owned();
        catalog.cdpath = cdpath.to_owned();
    }
    context.cwd = (!cwd.is_empty()).then(|| cwd.to_owned());
    context.local_cwd.clone_from(&context.cwd);
    context.ssh_startup = None;
    context.busy = false;
    context.executing = false;
    context.agent.clear();
    context.exit_status = exit_status;
    context.prompt_revision = context.prompt_revision.saturating_add(1);
    true
}

fn decode_remote(frame: &[u8], context: &mut ShellContext) -> bool {
    if !context.remote {
        return false;
    }
    for (prefix, receipt) in [
        (b"input-ready;".as_slice(), &mut context.input_ready),
        (b"input-received;".as_slice(), &mut context.input_received),
        (b"input-done;".as_slice(), &mut context.input_done),
    ] {
        if let Some(id) = frame.strip_prefix(prefix) {
            *receipt = std::str::from_utf8(id).ok().and_then(|id| id.parse().ok());
            return receipt.is_some();
        }
    }
    if frame == b"ssh-shell" {
        context.ssh_stage(SshStage::StartingRemoteShell);
        return true;
    }
    if frame == b"ssh-raw" {
        context.ssh_startup = None;
        return true;
    }
    if frame == b"busy" {
        context.busy = true;
        context.executing = true;
        return true;
    }
    if let Some(catalog) = frame.strip_prefix(b"catalog;") {
        return decode_catalog(catalog, &mut context.remote_catalog);
    }
    if let Some(host) = frame.strip_prefix(b"history-host;") {
        let Some((shell, (user, hostname))) = std::str::from_utf8(host)
            .ok()
            .and_then(|text| text.split_once('\x1e'))
            .and_then(|(shell, text)| Some((shell, text.split_once('\x1e')?)))
        else {
            return false;
        };
        let valid = |field: &str| {
            !field.is_empty() && field.len() <= 256 && !field.chars().any(char::is_control)
        };
        if !matches!(shell, "bash" | "zsh") || !valid(user) || !valid(hostname) {
            return false;
        }
        context.remote_history_host = Some((shell.into(), user.into(), hostname.into()));
        return true;
    }
    if let Some(history) = frame.strip_prefix(b"history;") {
        let Some((kind, file)) = std::str::from_utf8(history)
            .ok()
            .and_then(|text| text.split_once('\x1e'))
        else {
            return false;
        };
        if !matches!(kind, "bash" | "zsh")
            || file.len() > MAX_PATH
            || file.chars().any(char::is_control)
        {
            return false;
        }
        context.remote_history = (!file.is_empty()).then(|| (kind == "zsh", file.to_owned()));
        return true;
    }
    let Some((cwd, rest)) = std::str::from_utf8(frame)
        .ok()
        .and_then(|text| text.strip_prefix("ready;"))
        .and_then(|text| text.split_once('\x1e'))
    else {
        return false;
    };
    let (home, rest) = rest.split_once('\x1e').unwrap_or(("", rest));
    let (cdpath, status) = rest.split_once('\x1e').unwrap_or(("", rest));
    let Ok(status) = status.parse::<u8>() else {
        return false;
    };
    let valid_path = |value: &str| {
        value.len() <= MAX_PATH
            && Path::new(value).is_absolute()
            && !value.chars().any(char::is_control)
    };
    if !valid_path(cwd) || !home.is_empty() && !valid_path(home) {
        return false;
    }
    // An unusable CDPATH must not cost the prompt.
    let cdpath = if cdpath.len() > MAX_PATH || cdpath.chars().any(char::is_control) {
        ""
    } else {
        cdpath
    };
    let catalog = &context.remote_catalog;
    if catalog.cwd != cwd || catalog.home != home || catalog.cdpath != cdpath {
        let catalog = Arc::make_mut(&mut context.remote_catalog);
        catalog.cwd = cwd.to_owned();
        catalog.home = home.to_owned();
        catalog.cdpath = cdpath.to_owned();
    }
    context.exit_status = context.remote_cwd.as_ref().map(|_| status);
    context.remote_cwd = Some(cwd.to_owned());
    context.ssh_startup = None;
    context.agent.clear();
    context.busy = false;
    context.executing = false;
    context.prompt_revision = context.prompt_revision.saturating_add(1);
    true
}

fn decode_catalog(frame: &[u8], catalog: &mut Arc<ShellCatalog>) -> bool {
    let Ok(text) = std::str::from_utf8(frame) else {
        return false;
    };
    let mut parts = text.split('\x1e');
    let mut list = || -> Vec<String> {
        parts
            .next()
            .unwrap_or_default()
            .split_terminator('\x1f')
            .filter(|item| !item.chars().any(char::is_control))
            .map(str::to_owned)
            .collect()
    };
    let (paths, commands, environment_names, aliases) = (list(), list(), list(), list());
    let catalog = Arc::make_mut(catalog);
    catalog.private_functions = commands
        .iter()
        .filter(|name| name.starts_with('_'))
        .cloned()
        .collect();
    // The remote script ends a list it had to cut short with `!`.
    catalog.truncated = commands.iter().any(|name| name == "!");
    catalog.commands = commands
        .into_iter()
        .filter(|name| !name.starts_with('_') && name != "!")
        .collect();
    catalog.paths = paths;
    catalog.environment_names = environment_names;
    catalog.aliases = aliases
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| (pair[0].clone(), pair[1].clone()))
        .collect();
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_shell_turns_instant_prompt_off_before_the_user_files() {
        let (_, zshenv) = super::zsh_startup().next().unwrap();
        let off = zshenv.find("__p9k_instant_prompt_disabled=1").unwrap();
        assert!(off < zshenv.find("builtin source").unwrap());
    }

    use super::*;

    #[test]
    fn previews_only_the_rendered_prompt_from_a_login_shell() {
        let home = tempfile::tempdir().unwrap();
        fs::write(
            home.path().join(".zshrc"),
            r#"
            print 'startup noise'
            fixture_prompt() { PROMPT=$'%F{green}RaKit%f %%\n> '; }
            precmd_functions=(fixture_prompt)
        "#,
        )
        .unwrap();
        let cancelled = std::sync::atomic::AtomicBool::new(false);
        let prompt = capture_prompt(
            home.path().as_os_str(),
            Some(home.path().as_os_str()),
            &cancelled,
        );
        assert_eq!(prompt.as_deref(), Some("RaKit %\n>"));
    }

    #[test]
    fn local_history_honors_custom_empty_and_unset_paths() {
        let home = tempfile::tempdir().unwrap();
        let fallback = home.path().join(".zsh_history");
        let custom = home.path().join("custom_history");
        let contents = b": 1700000000:0;echo first\\\nsecond\nls fixtures\n";
        fs::write(&custom, contents).unwrap();
        fs::write(&fallback, "pwd\n").unwrap();
        let mut shell = ShellContext {
            cwd: Some(home.path().display().to_string()),
            catalog: Arc::new(ShellCatalog {
                home: home.path().display().to_string(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(decode(b"history-default", &mut shell));
        assert_eq!(shell.local_history(), ["pwd"]);
        assert!(decode(b"history;custom_history", &mut shell));
        assert_eq!(shell.local_history(), ["echo first\nsecond", "ls fixtures"]);
        assert_eq!(fs::read(&custom).unwrap(), contents);
        assert!(decode(b"history;", &mut shell));
        assert!(shell.local_history().is_empty());
        assert!(!decode(b"history;bad\x1econtrol", &mut shell));
    }

    #[test]
    fn ssh_startup_follows_config_connection_and_remote_shell_markers() {
        let mut decoder = Decoder::new("local").with_remote("remote");
        let mut context = ShellContext::default();
        decoder.feed(b"\x1b]777;rakit;local;ssh-check\x07", |_| {}, &mut context);
        let checking = context.ssh_startup.unwrap();
        assert_eq!(checking.stage, SshStage::CheckingConfig);
        decoder.feed(b"\x1b]777;rakit;local;ssh-enter\x07", |_| {}, &mut context);
        assert_eq!(
            context.ssh_startup.unwrap().stage,
            SshStage::OpeningConnection
        );
        decoder.feed(b"\x1b]777;rakit;remote;ssh-shell\x07", |_| {}, &mut context);
        let starting = context.ssh_startup.unwrap();
        assert_eq!(starting.stage, SshStage::StartingRemoteShell);
        assert_eq!(starting.started, checking.started);
        decoder.feed(b"\x1b]777;rakit;remote;ssh-raw\x07", |_| {}, &mut context);
        assert!(context.ssh_startup.is_none());
        assert!(context.remote);
    }

    #[test]
    fn ssh_target_lasts_as_long_as_its_connection() {
        let mut decoder = Decoder::new("local").with_remote("remote");
        let mut context = ShellContext::default();
        decoder.feed(
            b"\x1b]777;rakit;local;ssh-enter\x07\x1b]777;rakit;local;ssh-target;ops@jump.test\x1e\x1e2222\x07",
            |_| {},
            &mut context,
        );
        let target = context.ssh_target.as_ref().unwrap();
        assert_eq!(target.name(), "ops@jump.test:2222");
        decoder.feed(b"\x1b]777;rakit;local;ssh-leave\x07", |_| {}, &mut context);
        assert!(context.ssh_target.is_none());
    }

    #[test]
    fn decoder_preserves_unrelated_bytes_across_every_split() {
        let ready = b"\x1b]777;rakit;test;ready;/tmp\x1e/home\x1e\x07";
        let bad = b"\x1b]777;rakit;test;ready;relative\x1e/home\x1e\x07";
        let partial = b"\x1b]777;rakit;test;bus";
        let input = [
            b"before",
            ready.as_slice(),
            bad.as_slice(),
            b"after",
            partial.as_slice(),
        ]
        .concat();
        for split in 0..=input.len() {
            let mut decoder = Decoder::new("test");
            let mut context = ShellContext::default();
            let mut output = Vec::new();
            for part in [&input[..split], &input[split..]] {
                decoder.feed(
                    part,
                    |chunk| {
                        if let Chunk::Output(bytes) = chunk {
                            output.extend_from_slice(bytes)
                        }
                    },
                    &mut context,
                );
            }
            output.extend(decoder.finish());
            assert_eq!(context.cwd.as_deref(), Some("/tmp"));
            assert!(!context.busy);
            assert_eq!(
                output,
                [b"before", bad.as_slice(), b"after", partial.as_slice()].concat()
            );
        }
    }
}

#[cfg(test)]
#[test]
fn remote_frames_cannot_restore_local_context() {
    let mut decoder = Decoder::new("local").with_remote("remote");
    let mut context = ShellContext::default();
    let frames = [
        b"\x1b]777;rakit;remote;ready;/ignored\x1e0\x07".as_slice(),
        b"\x1b]777;rakit;local;ssh-enter\x07",
        b"\x1b]777;rakit;remote;ready;/remote\x1e0\x07",
        b"\x1b]777;rakit;remote;ssh-leave\x07",
    ];
    for frame in frames {
        for part in frame.chunks(3) {
            decoder.feed(part, |_| {}, &mut context);
        }
    }
    assert!(context.remote);
    assert_eq!(context.remote_cwd.as_deref(), Some("/remote"));
    assert_eq!(context.prompt_revision, 1);
    assert!(context.cwd.is_none());
    decoder.feed(
        b"\x1b]777;rakit;local;ssh-leave\x07\x1b]777;rakit;local;ready;/local\x1e/home\x1e\x1e0\x07",
        |_| {},
        &mut context,
    );
    assert!(!context.remote);
    assert_eq!(context.cwd.as_deref(), Some("/local"));
    assert!(context.remote_cwd.is_none());
}

#[cfg(test)]
#[test]
fn codex_frames_are_counted_across_every_split() {
    let input = b"a\x1b]777;rakit-notify;codex;n;approval\x07b\x1b]777;rakit;test;busy\x07c\x1b]777;rakit-notify;codex;n;turn-complete\x07d\x1b]777;rakit-notify;codex;n;nope\x07";
    for split in 0..=input.len() {
        let mut decoder = Decoder::new("test").with_agents("n");
        let mut context = ShellContext::default();
        let mut output = Vec::new();
        for part in [&input[..split], &input[split..]] {
            decoder.feed(
                part,
                |chunk| {
                    if let Chunk::Output(bytes) = chunk {
                        output.extend_from_slice(bytes)
                    }
                },
                &mut context,
            );
        }
        output.extend(decoder.finish());
        assert_eq!(
            (context.agent.blocked, context.agent.done),
            (1, 1),
            "{split}"
        );
        assert_eq!(
            output, b"abcd\x1b]777;rakit-notify;codex;n;nope\x07",
            "{split}"
        );
    }
}

/// The remote bootstrap runs in a local PTY, standing in for the SSH server. No SSH is used.
#[cfg(test)]
#[test]
fn the_remote_shell_refreshes_completion_and_lets_copied_hooks_report() {
    use std::io::{Read, Write};

    for shell in ["/bin/zsh", "/bin/bash"] {
        // macOS ships a Bash too old for the integration.
        if shell == "/bin/bash" && cfg!(target_os = "macos") {
            continue;
        }
        let home = tempfile::tempdir().unwrap();
        let setup: toml_edit::DocumentMut = crate::codex::SETUP.parse().unwrap();
        let relay = setup["notify"].as_array().unwrap().get(2).unwrap();
        fs::write(home.path().join("relay.sh"), relay.as_str().unwrap()).unwrap();
        fs::write(home.path().join(".zshrc"), "").unwrap();
        let (_, config) = crate::agent::hooks::remote_config(Agent::Claude).unwrap();
        let config: serde_json::Value = serde_json::from_str(&config).unwrap();
        let hook = &config["hooks"]["PermissionRequest"][0]["hooks"][0]["command"];
        fs::write(home.path().join("hook.sh"), hook.as_str().unwrap()).unwrap();

        let target = crate::ssh::Target::new("fixture.test", "", None).unwrap();
        let prompts = crate::ssh::askpass::Prompts::new(async_channel::bounded(1).0);
        let (command, mut integration) =
            Integration::for_ssh(target, std::sync::Arc::new(prompts)).unwrap();
        let bootstrap = command.get_argv().last().unwrap().clone();
        let mut command = CommandBuilder::new("/bin/sh");
        command.args([OsStr::new("-c"), &bootstrap]);
        command.env_clear();
        command.env("HOME", home.path());
        command.env("SHELL", shell);
        command.env("PATH", "/usr/bin:/bin");
        command.env("TERM", "xterm-256color");
        command.cwd(home.path());

        let pair = portable_pty::native_pty_system()
            .openpty(Default::default())
            .unwrap();
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut writer = pair.master.take_writer().unwrap();
        let process = pair.slave.spawn_command(command).unwrap();
        let pid = process.process_id().unwrap();
        let mut child = crate::child::ChildGuard::new(process, pid);
        drop(pair.slave);
        let (sender, output) = std::sync::mpsc::sync_channel(64);
        std::thread::spawn(move || {
            let mut chunk = [0; 4096];
            while let Ok(count @ 1..) = reader.read(&mut chunk) {
                if sender.send(chunk[..count].to_vec()).is_err() {
                    break;
                }
            }
        });

        let mut context = ShellContext {
            remote: true,
            ..Default::default()
        };
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        let mut sent = false;
        let mut checked_catalog = false;
        let mut done = false;
        while !done && Instant::now() < deadline {
            let Ok(bytes) = output.recv_timeout(std::time::Duration::from_millis(100)) else {
                continue;
            };
            integration.decoder.feed(&bytes, |_| {}, &mut context);
            if !sent && context.prompt_revision > 0 {
                sent = true;
                writer.write_all(b"test \"$LC_COLLATE\" = C && alias fixture_git='git checkout'; export RAKIT_FIXTURE_VAR=1; fixture_command() { :; }; CDPATH=/tmp:.; false\r").unwrap();
            }
            if !checked_catalog && context.prompt_revision > 1 {
                assert_eq!(context.exit_status, Some(1));
                let catalog = &context.remote_catalog;
                assert_eq!(
                    catalog.aliases.get("fixture_git").map(String::as_str),
                    Some("git checkout")
                );
                assert!(
                    catalog
                        .commands
                        .iter()
                        .any(|name| name == "fixture_command")
                );
                assert!(
                    catalog
                        .environment_names
                        .iter()
                        .any(|name| name == "RAKIT_FIXTURE_VAR")
                );
                assert_eq!(catalog.cdpath, "/tmp:.");
                assert!(!catalog.truncated);
                checked_catalog = true;
                writer
                    .write_all(b"sh ~/hook.sh </dev/null; sh ~/relay.sh '{\"type\":\"agent-turn-complete\",}'; sleep 5\r")
                    .unwrap();
            }
            done = context.agent.blocked > 0 && context.agent.done > 0;
        }
        let _ = child.finish();
        assert!(sent, "{shell}: no remote prompt");
        assert!(checked_catalog, "{shell}: no refreshed catalog");
        assert!(done, "{shell}: the hook or relay reported nothing");
    }
}
