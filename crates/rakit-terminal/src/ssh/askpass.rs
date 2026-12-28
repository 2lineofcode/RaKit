//! One-use OpenSSH ASKPASS broker, ported from RaKit src-tauri/src/ssh/askpass.rs.

use portable_pty::CommandBuilder;
use std::{
    ffi::CString,
    fs::{self, DirBuilder},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{DirBuilderExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use zeroize::Zeroizing;

const SOCKET_ENV: &str = "RAKIT_NATIVE_SSH_ASKPASS_SOCKET";
/// Longest question OpenSSH can put to the app; host key warnings run to lines.
const PROMPT_LIMIT: usize = 8192;
const ANSWERED: u8 = 0;
const CANCELLED: u8 = 1;
const UNANSWERED: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    /// Yes or no, such as trusting a new host key.
    Confirm,
    Password,
    Passphrase,
    /// Anything else OpenSSH or the server asks, such as a one-time code.
    Secret,
}

/// A question from OpenSSH waiting for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshPrompt {
    pub id: u64,
    pub kind: PromptKind,
    pub text: String,
    /// A password was already given to this connection and it asks again.
    pub rejected: bool,
}

/// `None` cancels.
type Answer = Option<Zeroizing<String>>;

/// Where one pane's questions wait to be shown and answered.
pub(crate) struct Prompts {
    pending: Mutex<Option<(SshPrompt, mpsc::SyncSender<Answer>)>>,
    changed: async_channel::Sender<()>,
    /// The password last typed into the dialog, in memory until the pane
    /// takes it to offer saving, or the connection ends.
    typed: Mutex<Option<Zeroizing<String>>>,
}

impl Prompts {
    pub(crate) fn new(changed: async_channel::Sender<()>) -> Self {
        Self {
            pending: Mutex::default(),
            changed,
            typed: Mutex::default(),
        }
    }

    pub(crate) fn take_password(&self) -> Option<Zeroizing<String>> {
        self.typed.lock().ok()?.take()
    }

    fn keep_password(&self, password: Option<Zeroizing<String>>) {
        if let Ok(mut typed) = self.typed.lock() {
            *typed = password;
        }
    }

    pub(crate) fn forget_password(&self) {
        self.keep_password(None);
    }

    pub(crate) fn current(&self) -> Option<SshPrompt> {
        let pending = self.pending.lock().ok()?;
        pending.as_ref().map(|(prompt, _)| prompt.clone())
    }

    pub(crate) fn answer(&self, id: u64, answer: Answer) {
        let Ok(mut pending) = self.pending.lock() else {
            return;
        };
        if pending.as_ref().is_some_and(|(prompt, _)| prompt.id == id)
            && let Some((_, reply)) = pending.take()
        {
            let _ = reply.send(answer);
            let _ = self.changed.try_send(());
        }
    }

    /// Show `prompt` and wait for the answer, until `stopped`.
    fn ask(&self, prompt: SshPrompt, stopped: &AtomicBool) -> Answer {
        let (reply, answer) = mpsc::sync_channel(1);
        *self.pending.lock().ok()? = Some((prompt, reply));
        let _ = self.changed.try_send(());
        let answer = loop {
            if stopped.load(Ordering::Acquire) {
                break None;
            }
            match answer.recv_timeout(Duration::from_millis(20)) {
                Ok(answer) => break answer,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break None,
            }
        };
        if let Ok(mut pending) = self.pending.lock() {
            pending.take();
        }
        let _ = self.changed.try_send(());
        answer
    }
}

/// Answers the helper's questions for one connection: the saved password
/// first, then the user.
struct Desk {
    password: Option<Zeroizing<Vec<u8>>>,
    prompts: Option<Arc<Prompts>>,
    password_given: bool,
    cancelled: bool,
}

impl Desk {
    fn answer(
        &mut self,
        confirm: bool,
        text: &str,
        stopped: &AtomicBool,
    ) -> (u8, Zeroizing<Vec<u8>>) {
        let empty = Zeroizing::default;
        let password = !confirm && password_prompt(text);
        if password && let Some(saved) = self.password.take() {
            self.password_given = true;
            return (ANSWERED, saved);
        }
        // One cancel ends the login; OpenSSH would otherwise ask twice more.
        if self.cancelled {
            return (CANCELLED, empty());
        }
        let Some(prompts) = &self.prompts else {
            return (UNANSWERED, empty());
        };
        let kind = if confirm {
            PromptKind::Confirm
        } else if password {
            PromptKind::Password
        } else if text.starts_with("Enter passphrase") {
            PromptKind::Passphrase
        } else {
            PromptKind::Secret
        };
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let prompt = SshPrompt {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            kind,
            text: text
                .chars()
                .filter(|c| *c == '\n' || !c.is_control())
                .collect(),
            rejected: password && self.password_given,
        };
        match prompts.ask(prompt, stopped) {
            Some(answer) if answer.len() <= 1023 => {
                self.password_given |= password;
                if password {
                    prompts.keep_password(Some(answer.clone()));
                }
                (ANSWERED, Zeroizing::new(answer.as_bytes().to_vec()))
            }
            _ => {
                self.cancelled = true;
                prompts.forget_password();
                (CANCELLED, empty())
            }
        }
    }
}

/// Read one question from the helper and write its answer.
fn serve(stream: &mut UnixStream, desk: &mut Desk, stopped: &AtomicBool) -> Option<()> {
    stream.set_nonblocking(false).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_millis(250)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_millis(250)))
        .ok()?;
    let mut header = [0; 3];
    stream.read_exact(&mut header).ok()?;
    let size = u16::from_be_bytes([header[1], header[2]]) as usize;
    if !matches!(header[0], b'C' | b'P') || size > PROMPT_LIMIT {
        return None;
    }
    let mut text = vec![0; size];
    stream.read_exact(&mut text).ok()?;
    let text = String::from_utf8(text).ok()?;
    let (status, value) = desk.answer(header[0] == b'C', &text, stopped);
    stream.write_all(&[status]).ok()?;
    stream.write_all(&(value.len() as u16).to_be_bytes()).ok()?;
    stream.write_all(&value).ok()
}
type Client = (i32, u64, u64);
#[cfg(target_os = "linux")]
fn info(pid: i32) -> Option<rakit_core::linux::Process> {
    rakit_core::linux::process(pid)
}

#[cfg(target_os = "macos")]
fn info(pid: i32) -> Option<libc::proc_bsdinfo> {
    let mut value = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    if unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            value.as_mut_ptr().cast(),
            size,
        )
    } != size
    {
        return None;
    }
    Some(unsafe { value.assume_init() })
}
#[cfg(target_os = "linux")]
fn authorized(stream: &UnixStream, client: Option<Client>) -> bool {
    let Some((pid, start, _)) = client else {
        return false;
    };
    let mut peer = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut size = std::mem::size_of_val(&peer) as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut peer as *mut libc::ucred).cast(),
            &mut size,
        )
    };
    result == 0
        && size as usize == std::mem::size_of_val(&peer)
        && peer.uid == unsafe { libc::geteuid() }
        && info(peer.pid).is_some_and(|child| child.parent == pid)
        && unsafe { libc::getsid(peer.pid) == libc::getsid(pid) }
        && info(pid).is_some_and(|parent| parent.start == start)
}

#[cfg(target_os = "macos")]
fn authorized(stream: &UnixStream, client: Option<Client>) -> bool {
    let Some((pid, seconds, micros)) = client else {
        return false;
    };
    let mut peer: i32 = 0;
    let mut size = std::mem::size_of_val(&peer) as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&mut peer as *mut i32).cast(),
            &mut size,
        )
    } != 0
    {
        return false;
    }
    let Some(parent) = info(pid) else {
        return false;
    };
    let Some(child) = info(peer) else {
        return false;
    };
    parent.pbi_start_tvsec == seconds
        && parent.pbi_start_tvusec == micros
        && child.pbi_ppid == pid as u32
        && child.pbi_uid == unsafe { libc::geteuid() }
        && unsafe { libc::getsid(peer) == libc::getsid(pid) }
}

/// Whether process `pid` is a direct child of `parent`.
pub(crate) fn child_of(pid: u32, parent: u32) -> bool {
    let Some(value) = info(pid as i32) else {
        return false;
    };
    #[cfg(target_os = "linux")]
    let actual = value.parent as u32;
    #[cfg(target_os = "macos")]
    let actual = value.pbi_ppid;
    actual == parent
}

pub struct Broker {
    root: PathBuf,
    client: Arc<Mutex<Option<Client>>>,
    stopped: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Broker {
    pub fn start(
        password: Zeroizing<Vec<u8>>,
        command: &mut CommandBuilder,
    ) -> Result<Self, String> {
        let broker = Self::listen(Some(password), None)?;
        broker.arm(command)?;
        Ok(broker)
    }

    /// Point an OpenSSH command at this channel.
    pub(crate) fn arm(&self, command: &mut CommandBuilder) -> Result<(), String> {
        let [helper, socket] = self.helper()?;
        command.env("SSH_ASKPASS", helper);
        command.env("SSH_ASKPASS_REQUIRE", "force");
        command.env(SOCKET_ENV, socket);
        Ok(())
    }

    /// The `SSH_ASKPASS` program and the socket it asks through.
    pub(crate) fn helper(&self) -> Result<[PathBuf; 2], String> {
        const MISSING: &str = "SSH authentication helper is unavailable.";
        let executable = std::env::current_exe().map_err(|_| MISSING)?;
        // A rebuilt app leaves a path that no longer runs; OpenSSH then could not ask at all.
        if !executable.is_file() {
            return Err(MISSING.into());
        }
        Ok([executable, self.root.join("auth")])
    }

    /// Answer the questions of the client named later.
    pub(crate) fn listen(
        password: Option<Zeroizing<Vec<u8>>>,
        prompts: Option<Arc<Prompts>>,
    ) -> Result<Self, String> {
        if password.as_ref().is_some_and(|password| {
            password.is_empty()
                || password.len() > 1023
                || password
                    .iter()
                    .any(|byte| matches!(byte, 0 | b'\r' | b'\n'))
        }) {
            return Err("Saved SSH password is invalid. Update it in host settings.".into());
        }
        // Keep the socket path below macOS's sockaddr_un limit, even with a long TMPDIR.
        let root =
            PathBuf::from("/tmp").join(format!("rakit-auth-{}", uuid::Uuid::new_v4().simple()));
        DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .map_err(|_| "Unable to create the private SSH authentication channel.")?;
        let mut broker = Self {
            root,
            client: Arc::new(Mutex::new(None)),
            stopped: Arc::new(AtomicBool::new(false)),
            worker: None,
        };
        let socket = broker.root.join("auth");
        let listener = UnixListener::bind(&socket)
            .map_err(|_| "Unable to create the private SSH authentication channel.")?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))
            .map_err(|_| "Unable to protect the SSH authentication channel.")?;
        listener
            .set_nonblocking(true)
            .map_err(|_| "Unable to initialize SSH authentication.")?;
        let client = broker.client.clone();
        let stopped = broker.stopped.clone();
        broker.worker = Some(
            thread::Builder::new()
                .name("ssh-authentication".into())
                .spawn(move || {
                    let mut desk = Desk {
                        password,
                        prompts,
                        password_given: false,
                        cancelled: false,
                    };
                    while !stopped.load(Ordering::Acquire) {
                        // An SSH child may ask before spawn_command returns its PID.
                        let target = client.lock().ok().and_then(|value| *value);
                        if target.is_none() {
                            thread::sleep(Duration::from_millis(10));
                            continue;
                        }
                        match listener.accept() {
                            Ok((mut stream, _)) => {
                                if authorized(&stream, target) {
                                    serve(&mut stream, &mut desk, &stopped);
                                }
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                thread::sleep(Duration::from_millis(20))
                            }
                            Err(_) => break,
                        }
                    }
                })
                .map_err(|_| "Unable to start SSH authentication.")?,
        );
        Ok(broker)
    }
    pub fn set_client(&self, pid: u32) -> Result<(), String> {
        let value = info(pid as i32).ok_or("SSH process identity is unavailable.")?;
        #[cfg(target_os = "macos")]
        let identity = (pid as i32, value.pbi_start_tvsec, value.pbi_start_tvusec);
        #[cfg(target_os = "linux")]
        let identity = (pid as i32, value.start, 0);
        *self
            .client
            .lock()
            .map_err(|_| "SSH authentication state is unavailable.")? = Some(identity);
        Ok(())
    }
}
impl Drop for Broker {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let _ = fs::remove_file(self.root.join("auth"));
        let _ = fs::remove_dir(&self.root);
    }
}

fn password_prompt(prompt: &str) -> bool {
    prompt.trim_end().ends_with("'s password:") && prompt.contains('@')
}
/// Put a question to the app. The status says whether it answered.
fn ask(socket: PathBuf, confirm: bool, prompt: &str) -> Option<(u8, Zeroizing<Vec<u8>>)> {
    let mut stream = UnixStream::connect(socket).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    let size = u16::try_from(prompt.len())
        .ok()
        .filter(|size| usize::from(*size) <= PROMPT_LIMIT)?;
    stream
        .write_all(&[if confirm { b'C' } else { b'P' }])
        .ok()?;
    stream.write_all(&size.to_be_bytes()).ok()?;
    stream.write_all(prompt.as_bytes()).ok()?;
    // No read timeout: the user takes as long as they take.
    let mut header = [0; 3];
    stream.read_exact(&mut header).ok()?;
    let size = u16::from_be_bytes([header[1], header[2]]) as usize;
    if size > 1023 {
        return None;
    }
    let mut value = Zeroizing::new(vec![0; size]);
    stream.read_exact(&mut value).ok()?;
    Some((header[0], value))
}
#[cfg_attr(target_os = "linux", link(name = "bsd"))]
unsafe extern "C" {
    fn readpassphrase(
        prompt: *const libc::c_char,
        buffer: *mut libc::c_char,
        size: usize,
        flags: i32,
    ) -> *mut libc::c_char;
}
fn response(bytes: &[u8]) -> Result<(), ()> {
    let mut output = std::io::stdout().lock();
    output
        .write_all(bytes)
        .and_then(|()| output.flush())
        .map_err(|_| ())
}
pub fn run() -> Option<i32> {
    let socket = std::env::var_os(SOCKET_ENV)?;
    // A stale inherited environment must not turn a normal launch into a helper.
    if std::env::args_os().len() != 2 {
        return None;
    }
    Some(
        (|| -> Result<(), ()> {
            let prompt = std::env::args_os()
                .nth(1)
                .ok_or(())?
                .into_string()
                .map_err(|_| ())?;
            if prompt.len() > 16384 {
                return Err(());
            }
            let hint = std::env::var("SSH_ASKPASS_PROMPT").ok();
            // A notice, such as a security key waiting for a touch.
            if hint.as_deref() == Some("none") {
                if let Ok(mut tty) = fs::OpenOptions::new().write(true).open("/dev/tty") {
                    let _ = writeln!(tty, "{prompt}");
                }
                return Ok(());
            }
            let echo = hint.as_deref() == Some("confirm") || prompt.contains("(yes/no");
            match ask(socket.into(), echo, &prompt) {
                Some((ANSWERED, value)) => return response(&value),
                Some((CANCELLED, _)) => return Err(()),
                // Without the app, such as for a jump host, ask on the terminal.
                _ => {}
            }
            let prompt = CString::new(prompt).map_err(|_| ())?;
            let mut buffer = Zeroizing::new(vec![0u8; 1024]);
            let result = unsafe {
                readpassphrase(
                    prompt.as_ptr(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                    0x02 | i32::from(echo),
                )
            };
            if result.is_null() {
                return Err(());
            }
            let length = buffer.iter().position(|byte| *byte == 0).ok_or(())?;
            response(&buffer[..length])
        })()
        .map(|()| 0)
        .unwrap_or(1),
    )
}

#[cfg(test)]
#[path = "askpass_tests.rs"]
mod tests;
