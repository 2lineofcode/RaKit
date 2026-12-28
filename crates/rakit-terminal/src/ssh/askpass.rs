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
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use zeroize::Zeroizing;

const SOCKET_ENV: &str = "RAKIT_NATIVE_SSH_ASKPASS_SOCKET";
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
        && unsafe { libc::getsid(peer.pid) } == pid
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
        && unsafe { libc::getsid(peer) } == pid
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
        if password.is_empty()
            || password.len() > 1023
            || password
                .iter()
                .any(|byte| matches!(byte, 0 | b'\r' | b'\n'))
        {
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
        let executable =
            std::env::current_exe().map_err(|_| "SSH authentication helper is unavailable.")?;
        let client = broker.client.clone();
        let stopped = broker.stopped.clone();
        broker.worker = Some(
            thread::Builder::new()
                .name("ssh-authentication".into())
                .spawn(move || {
                    let mut password = Some(password);
                    while !stopped.load(Ordering::Acquire) {
                        // An SSH child may ask before spawn_command returns its PID.
                        let target = client.lock().ok().and_then(|value| *value);
                        if target.is_none() {
                            thread::sleep(Duration::from_millis(10));
                            continue;
                        }
                        match listener.accept() {
                            Ok((mut stream, _)) => {
                                if !authorized(&stream, target) {
                                    continue;
                                }
                                let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
                                let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
                                let mut request = [0];
                                if stream.read_exact(&mut request).is_err() || request != *b"P" {
                                    continue;
                                }
                                let value = password.take();
                                let bytes = value
                                    .as_deref()
                                    .map(|value| value.as_slice())
                                    .unwrap_or_default();
                                if stream
                                    .write_all(&(bytes.len() as u16).to_be_bytes())
                                    .is_ok()
                                {
                                    let _ = stream.write_all(bytes);
                                }
                                break;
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
        command.env("SSH_ASKPASS", executable);
        command.env("SSH_ASKPASS_REQUIRE", "force");
        command.env(SOCKET_ENV, &socket);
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

fn password_prompt(prompt: &str, hint: Option<&str>) -> bool {
    hint.is_none() && prompt.trim_end().ends_with("'s password:") && prompt.contains('@')
}
fn stored_password(socket: PathBuf) -> Option<Zeroizing<Vec<u8>>> {
    let mut stream = UnixStream::connect(socket).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    stream.write_all(b"P").ok()?;
    let mut size = [0; 2];
    stream.read_exact(&mut size).ok()?;
    let size = u16::from_be_bytes(size) as usize;
    if size == 0 || size > 1023 {
        return None;
    }
    let mut password = Zeroizing::new(vec![0; size]);
    stream.read_exact(&mut password).ok()?;
    Some(password)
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
            if hint.as_deref() == Some("none") {
                return Err(());
            }
            if password_prompt(&prompt, hint.as_deref())
                && let Some(password) = stored_password(socket.into())
            {
                return response(&password);
            }
            // Keep host-key confirmation, retries and MFA on the controlling terminal.
            let echo = hint.as_deref() == Some("confirm") || prompt.contains("(yes/no");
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
