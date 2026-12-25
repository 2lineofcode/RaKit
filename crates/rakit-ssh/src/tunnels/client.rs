//! The private OpenSSH master and its forwarding request, ported from RaKit
//! src-tauri/src/ssh/tunnels/mod.rs and ssh/mod.rs.

use super::Tunnel;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use rakit_core::{process_wait::run_prepared, ssh::Host};
use rakit_terminal::{
    kill_session,
    ssh::{Target, askpass::Broker},
};
use std::{
    fs::DirBuilder,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, RawFd},
        unix::{fs::DirBuilderExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const OUTPUT_UNAVAILABLE: &str = "SSH tunnel output unavailable.";

pub(super) fn master_command(
    host: &Host,
    socket: &Path,
    password: bool,
) -> Result<CommandBuilder, &'static str> {
    Target::new(&host.address, &host.username, host.port).map_err(|_| "Invalid SSH endpoint.")?;
    let mut command = CommandBuilder::new("/usr/bin/ssh");
    command.args([
        "-T",
        "-oStrictHostKeyChecking=yes",
        if password {
            "-oBatchMode=no"
        } else {
            "-oBatchMode=yes"
        },
        "-oForkAfterAuthentication=no",
        "-oControlMaster=yes",
        "-oControlPath=none",
        "-oPermitLocalCommand=no",
        "-oRemoteCommand=none",
        "-N",
        "-S",
    ]);
    command.arg(socket);
    for option in [
        "ClearAllForwardings=yes",
        "GatewayPorts=no",
        "UpdateHostKeys=no",
        "VerifyHostKeyDNS=no",
        "ControlPersist=no",
        "ExitOnForwardFailure=yes",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=3",
        "ConnectTimeout=10",
        "ConnectionAttempts=1",
        "NumberOfPasswordPrompts=1",
        "KbdInteractiveAuthentication=no",
        "ForwardAgent=no",
        "ForwardX11=no",
        "Tunnel=no",
    ] {
        command.args(["-o", option]);
    }
    if password {
        command.args([
            "-oPreferredAuthentications=password,keyboard-interactive",
            "-oPubkeyAuthentication=no",
            "-oPasswordAuthentication=yes",
        ]);
    }
    if let Some(port) = host.port {
        command.args(["-p", &port.to_string()]);
    }
    if !host.username.is_empty() {
        command.args(["-l", &host.username]);
    }
    command.args(["--", &host.address]);
    command.env_remove("RAKIT_NATIVE_SSH_ASKPASS_SOCKET");
    command.env_remove("SSH_ASKPASS");
    command.env("SSH_ASKPASS_REQUIRE", "never");
    Ok(command)
}

pub(super) fn forwarding_args(socket: &Path, tunnel: &Tunnel) -> Vec<String> {
    vec![
        "-F".into(),
        "/dev/null".into(),
        "-S".into(),
        socket.to_string_lossy().into_owned(),
        "-O".into(),
        "forward".into(),
        "-o".into(),
        "ExitOnForwardFailure=yes".into(),
        "-L".into(),
        tunnel.forward(),
        "--".into(),
        "localhost".into(),
    ]
}

pub(super) struct Client {
    child: Box<dyn Child + Send + Sync>,
    pub(super) pid: u32,
    master: Box<dyn MasterPty + Send>,
    reader: Box<dyn Read + Send>,
    _writer: Box<dyn Write + Send>,
    _authentication: Option<Broker>,
}

impl Client {
    fn spawn(
        host: &Host,
        socket: &Path,
        password: Option<Zeroizing<Vec<u8>>>,
    ) -> Result<Self, &'static str> {
        let mut command = master_command(host, socket, password.is_some())?;
        let authentication = password
            .map(|password| Broker::start(password, &mut command))
            .transpose()
            .map_err(|_| "Unable to start SSH authentication.")?;
        Self::spawn_command(command, authentication)
    }

    pub(super) fn spawn_command(
        command: CommandBuilder,
        authentication: Option<Broker>,
    ) -> Result<Self, &'static str> {
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|_| "Unable to open the tunnel authentication session.")?;
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|_| "Unable to start SSH tunnel.")?;
        drop(pair.slave);
        let Some(pid) = child.process_id() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("SSH tunnel process unavailable.");
        };
        // Own the child before any fallible setup so every failure kills and reaps it.
        struct Guard(Option<Box<dyn Child + Send + Sync>>, u32);
        impl Drop for Guard {
            fn drop(&mut self) {
                if let Some(child) = &mut self.0 {
                    let _ = kill_session(self.1);
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }
        let mut guard = Guard(Some(child), pid);
        if unsafe { libc::getsid(pid as i32) } != pid as i32 {
            return Err("SSH tunnel session isolation failed.");
        }
        if let Some(authentication) = &authentication {
            authentication
                .set_client(pid)
                .map_err(|_| "SSH process identity is unavailable.")?;
        }
        let fd = pair.master.as_raw_fd().ok_or(OUTPUT_UNAVAILABLE)?;
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(OUTPUT_UNAVAILABLE);
        }
        let reader = pair
            .master
            .try_clone_reader()
            .map_err(|_| OUTPUT_UNAVAILABLE)?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|_| "SSH tunnel input unavailable.")?;
        Ok(Self {
            child: guard.0.take().ok_or("SSH tunnel process unavailable.")?,
            pid,
            master: pair.master,
            reader,
            _writer: writer,
            _authentication: authentication,
        })
    }

    pub(super) fn alive(&mut self) -> Result<bool, &'static str> {
        let mut buffer = [0; 4096];
        // Drain prompts/diagnostics without retaining authentication or terminal contents.
        for _ in 0..16 {
            match self.reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) if e.raw_os_error() == Some(libc::EIO) => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(OUTPUT_UNAVAILABLE),
            }
        }
        self.child
            .try_wait()
            .map(|status| status.is_none())
            .map_err(|_| "Unable to inspect SSH tunnel.")
    }

    pub(super) fn output_fd(&self) -> Result<RawFd, &'static str> {
        self.master.as_raw_fd().ok_or(OUTPUT_UNAVAILABLE)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = kill_session(self.pid);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Block until PTY output, a wake byte, or a one second safety timeout
/// (a ProxyJump descendant can hold the PTY open after the master exits).
pub(super) fn wait(output: RawFd, wake: &UnixStream) {
    let mut fds = [output, wake.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    // SAFETY: both descriptors outlive the call and the array length matches.
    unsafe { libc::poll(fds.as_mut_ptr(), 2, 1000) };
    // A closed PTY stays readable; pace the loop until the child can be reaped.
    if fds[0].revents & (libc::POLLHUP | libc::POLLERR) != 0 && fds[1].revents == 0 {
        thread::sleep(Duration::from_millis(20));
    }
}

pub(super) struct PrivateDirectory(pub(super) PathBuf);

impl PrivateDirectory {
    pub(super) fn new() -> Result<Self, &'static str> {
        // Keep the socket path below macOS's sockaddr_un limit, even with a long TMPDIR.
        let path = PathBuf::from("/tmp").join(format!("ne-t-{}", uuid::Uuid::new_v4().simple()));
        DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(|_| "Unable to create the private tunnel channel.")?;
        Ok(Self(path))
    }
}

impl Drop for PrivateDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("control"));
        let _ = std::fs::remove_dir(&self.0);
    }
}

/// Run one tunnel until cancelled (`Ok`) or it fails. Everything it starts is dropped on return.
pub(super) fn supervise(
    tunnel: &Tunnel,
    host: &Host,
    password: Option<Zeroizing<Vec<u8>>>,
    cancelled: &AtomicBool,
    wake: &UnixStream,
    on_ready: impl FnOnce(),
) -> Result<(), &'static str> {
    if cancelled.load(Ordering::Acquire) {
        return Ok(());
    }
    let directory = PrivateDirectory::new()?;
    let socket = directory.0.join("control");
    let mut client = Client::spawn(host, &socket, password)?;
    let output = client.output_fd()?;
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if cancelled.load(Ordering::Acquire) {
            return Ok(());
        }
        if !client.alive()? {
            return Err(
                "SSH authentication or host verification failed. Connect to the host in Terminal first, then retry.",
            );
        }
        if socket.exists() {
            break;
        }
        if Instant::now() >= deadline {
            return Err(
                "SSH tunnel authentication timed out. Check the host and SSH agent, then retry.",
            );
        }
        thread::sleep(Duration::from_millis(50));
    }
    let mut control = Command::new("/usr/bin/ssh");
    control.args(forwarding_args(&socket, tunnel));
    let result = match run_prepared(control, cancelled, Duration::from_secs(5)) {
        Ok(result) => result,
        Err(_) if cancelled.load(Ordering::Acquire) => return Ok(()),
        Err(_) => return Err("Unable to open the local forwarding port."),
    };
    if !result.success {
        return Err(if result.stderr.contains("Address already in use") {
            "Local port is already in use."
        } else {
            "Unable to open the local forwarding port."
        });
    }
    if !client.alive()? {
        return Err("SSH tunnel disconnected.");
    }
    on_ready();
    while !cancelled.load(Ordering::Acquire) {
        if !client.alive()? {
            return Err("SSH tunnel disconnected.");
        }
        wait(output, wake);
    }
    Ok(())
}
