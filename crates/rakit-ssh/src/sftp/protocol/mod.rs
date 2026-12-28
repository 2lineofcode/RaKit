//! Ported from RaKit src-tauri/src/ssh/sftp/protocol/mod.rs at 3cab6227.
mod packets;
use packets::Reader;
use packets::attrs;
use packets::put32;
use packets::response;
use packets::status;
use packets::string;
// SFTP v3 wire format: draft-ietf-secsh-filexfer-02, over the OpenSSH subsystem.
use super::{Entry, name, path};
use rakit_core::ssh::Host;
use rakit_terminal::ssh::{Target, askpass::Broker};
use std::{
    io::{Read, Write},
    os::{fd::AsRawFd, unix::process::CommandExt},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub struct Client {
    child: Child,
    input: ChildStdin,
    output: ChildStdout,
    _auth: Option<Broker>,
    cancel: Arc<AtomicBool>,
    deadline: Option<Instant>,
    id: u32,
    pub replace: bool,
    pub broken: bool,
}
fn command(host: &Host) -> Result<portable_pty::CommandBuilder, String> {
    Target::new(&host.address, &host.username, host.port).map_err(|_| "Invalid SSH endpoint.")?;
    let mut cmd = portable_pty::CommandBuilder::new("/usr/bin/ssh");
    cmd.args([
        "-T",
        "-s",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "ControlMaster=no",
        "-o",
        "ControlPath=none",
        "-o",
        "ControlPersist=no",
        "-o",
        "ForkAfterAuthentication=no",
        "-o",
        "ClearAllForwardings=yes",
        "-o",
        "PermitLocalCommand=no",
        "-o",
        "RemoteCommand=none",
        "-o",
        "UpdateHostKeys=no",
        "-o",
        "ForwardAgent=no",
        "-o",
        "ForwardX11=no",
        "-o",
        "Tunnel=no",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ConnectionAttempts=1",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=3",
        "-o",
        "NumberOfPasswordPrompts=1",
        "-o",
        "KbdInteractiveAuthentication=no",
    ]);
    if host.credential_ref.is_some() {
        cmd.args([
            "-o",
            "BatchMode=no",
            "-o",
            "PreferredAuthentications=password",
            "-o",
            "PubkeyAuthentication=no",
            "-o",
            "PasswordAuthentication=yes",
        ]);
    } else {
        cmd.args(["-o", "BatchMode=yes"]);
    }
    if let Some(port) = host.port {
        cmd.args(["-p", &port.to_string()]);
    }
    if !host.username.is_empty() {
        cmd.args(["-l", &host.username]);
    }
    cmd.args(["--", &host.address, "sftp"]);
    Ok(cmd)
}
impl Client {
    pub fn connect(
        host: &Host,
        password: Option<Zeroizing<Vec<u8>>>,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        Self::connect_until(host, password, cancel, None)
    }

    pub(super) fn connect_until(
        host: &Host,
        password: Option<Zeroizing<Vec<u8>>>,
        cancel: Arc<AtomicBool>,
        deadline: Option<Instant>,
    ) -> Result<Self, String> {
        let mut builder = command(host)?;
        let auth = match password {
            Some(password) => Some(Broker::start(password, &mut builder)?),
            None if host.credential_ref.is_some() => {
                return Err(
                    "Saved SSH password is unavailable. Update it in host settings.".into(),
                );
            }
            None => None,
        };
        let argv = builder.get_argv();
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..]);
        cmd.env_remove("RAKIT_NATIVE_SSH_ASKPASS_SOCKET");
        if auth.is_some() {
            for key in [
                "SSH_ASKPASS",
                "SSH_ASKPASS_REQUIRE",
                "RAKIT_NATIVE_SSH_ASKPASS_SOCKET",
            ] {
                if let Some(value) = builder.get_env(key) {
                    cmd.env(key, value);
                }
            }
        }
        Self::spawn_with_deadline(cmd, auth, cancel, deadline)
    }

    #[cfg(test)]
    fn spawn(cmd: Command, auth: Option<Broker>, cancel: Arc<AtomicBool>) -> Result<Self, String> {
        Self::spawn_with_deadline(cmd, auth, cancel, None)
    }

    pub(super) fn connect_mux(
        cmd: Command,
        cancel: Arc<AtomicBool>,
        deadline: Instant,
    ) -> Result<Self, String> {
        Self::spawn_with_deadline(cmd, None, cancel, Some(deadline))
    }

    fn spawn_with_deadline(
        mut cmd: Command,
        auth: Option<Broker>,
        cancel: Arc<AtomicBool>,
        deadline: Option<Instant>,
    ) -> Result<Self, String> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // ASKPASS peer validation and cleanup require a private POSIX session.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
        let mut child = cmd.spawn().map_err(|_| "Unable to start SFTP.")?;
        let input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let mut client = Self {
            child,
            input,
            output,
            _auth: auth,
            cancel,
            deadline,
            id: 0,
            replace: false,
            broken: false,
        };
        if let Some(auth) = &client._auth {
            auth.set_client(client.child.id())?;
        }
        for fd in [client.input.as_raw_fd(), client.output.as_raw_fd()] {
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
            {
                return Err("Unable to start SFTP.".into());
            }
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        client.send(&[1, 0, 0, 0, 3], deadline)?;
        let data = client.receive(deadline)?;
        let mut r = Reader(&data);
        if r.byte()? != 2 || r.u32()? != 3 {
            return Err("SFTP version 3 is required.".into());
        }
        while !r.0.is_empty() {
            let key = r.string()?;
            let value = r.string()?;
            if key == b"posix-rename@openssh.com" && value == b"1" {
                client.replace = true;
            }
        }
        Ok(client)
    }
    #[cfg(test)]
    pub(super) fn fixture(root: &std::path::Path, cancel: Arc<AtomicBool>) -> Result<Self, String> {
        let mut cmd = Command::new(if cfg!(target_os = "linux") {
            "/usr/lib/openssh/sftp-server"
        } else {
            "/usr/libexec/sftp-server"
        });
        cmd.args(["-d"]).arg(root);
        Self::spawn(cmd, None, cancel)
    }
    fn ready(&self, fd: i32, events: i16, deadline: Instant) -> Result<(), String> {
        loop {
            if self.cancel.load(Ordering::Acquire) {
                return Err("Transfer cancelled.".into());
            }
            let now = Instant::now();
            if now >= deadline || self.deadline.is_some_and(|deadline| now >= deadline) {
                return Err("SFTP request timed out.".into());
            }
            let mut p = libc::pollfd {
                fd,
                events,
                revents: 0,
            };
            let result = unsafe { libc::poll(&mut p, 1, 100) };
            if result < 0
                && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
            {
                return Err("SFTP connection closed.".into());
            }
            if result > 0 {
                return Ok(());
            }
        }
    }
    fn send(&mut self, data: &[u8], deadline: Instant) -> Result<(), String> {
        let frame = [&(data.len() as u32).to_be_bytes()[..], data].concat();
        let mut offset = 0;
        while offset < frame.len() {
            self.ready(self.input.as_raw_fd(), libc::POLLOUT, deadline)?;
            match self.input.write(&frame[offset..]) {
                Ok(0) => return Err("SFTP connection closed.".into()),
                Ok(n) => offset += n,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Err("SFTP connection closed.".into()),
            }
        }
        Ok(())
    }
    fn exact(&mut self, data: &mut [u8], deadline: Instant) -> Result<(), String> {
        let mut offset = 0;
        while offset < data.len() {
            self.ready(self.output.as_raw_fd(), libc::POLLIN, deadline)?;
            match self.output.read(&mut data[offset..]) {
                Ok(0) => {
                    return Err(
                        "SFTP connection closed. Check host key and authentication in Terminal."
                            .into(),
                    );
                }
                Ok(n) => offset += n,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Err("SFTP connection closed.".into()),
            }
        }
        Ok(())
    }
    fn receive(&mut self, deadline: Instant) -> Result<Vec<u8>, String> {
        let mut size = [0; 4];
        self.exact(&mut size, deadline)?;
        let size = u32::from_be_bytes(size) as usize;
        if !(5..=1_048_576).contains(&size) {
            return Err("Invalid SFTP response.".into());
        }
        let mut data = vec![0; size];
        self.exact(&mut data, deadline)?;
        Ok(data)
    }
    fn request(&mut self, kind: u8, args: Vec<u8>) -> Result<Vec<u8>, String> {
        if self.broken {
            return Err("SFTP connection closed.".into());
        }
        self.id = self.id.wrapping_add(1);
        let id = self.id;
        let result = (|| {
            let deadline = Instant::now() + Duration::from_secs(30);
            let mut data = vec![kind];
            put32(&mut data, id);
            data.extend(args);
            self.send(&data, deadline)?;
            let data = self.receive(deadline)?;
            let mut r = Reader(&data);
            r.byte()?;
            if r.u32()? != id {
                return Err("Invalid SFTP response.".into());
            }
            Ok(data)
        })();
        if result.is_err() {
            self.broken = true;
        }
        result
    }
    pub fn realpath(&mut self, value: &str) -> Result<String, String> {
        let data = self.request(16, string(value.as_bytes()))?;
        let mut r = response(&data, 104)?;
        if r.u32()? != 1 {
            return Err("Invalid SFTP response.".into());
        }
        let p = std::str::from_utf8(r.string()?)
            .map_err(|_| "Unsupported filename encoding.")?
            .to_string();
        path(&p)?;
        Ok(p)
    }
    fn handle(&mut self, kind: u8, args: Vec<u8>) -> Result<Vec<u8>, String> {
        let data = self.request(kind, args)?;
        let mut r = response(&data, 102)?;
        let h = r.string()?;
        if h.len() > 1024 {
            return Err("Invalid SFTP response.".into());
        }
        Ok(h.to_vec())
    }
    pub fn close_handle(&mut self, h: &[u8]) -> Result<(), String> {
        let data = self.request(4, string(h))?;
        status(&data, 0)
    }
    pub fn list(&mut self, dir: &str) -> Result<Vec<Entry>, String> {
        path(dir)?;
        let h = self.handle(11, string(dir.as_bytes()))?;
        let result: Result<Vec<Entry>, String> = (|| {
            let mut entries = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(60);
            let mut seen = std::collections::HashSet::new();
            loop {
                if Instant::now() > deadline {
                    return Err("SFTP request timed out.".into());
                }
                let data = self.request(12, string(&h))?;
                if data[0] == 101 && status(&data, 1).is_ok() {
                    break;
                }
                let mut r = response(&data, 104)?;
                let count = r.u32()?;
                if count == 0 || count > 10_000 {
                    return Err("Folder is too large (10,000 items maximum).".into());
                }
                for _ in 0..count {
                    let filename = std::str::from_utf8(r.string()?)
                        .map_err(|_| "Unsupported filename encoding.")?
                        .to_string();
                    r.string()?;
                    let mut entry = attrs(&mut r)?;
                    if filename == "." || filename == ".." {
                        continue;
                    }
                    name(&filename)?;
                    if !seen.insert(filename.clone()) {
                        return Err("Invalid SFTP response.".into());
                    }
                    entry.name = filename;
                    entries.push(entry);
                    if entries.len() > 10_000 {
                        return Err("Folder is too large (10,000 items maximum).".into());
                    }
                }
            }
            Ok(entries)
        })();
        let closed = self.close_handle(&h);
        let entries = result?;
        closed?;
        Ok(entries)
    }
    pub fn stat(&mut self, p: &str) -> Result<Option<Entry>, String> {
        path(p)?;
        let data = self.request(7, string(p.as_bytes()))?;
        if data[0] == 101 && status(&data, 2).is_ok() {
            return Ok(None);
        }
        attrs(&mut response(&data, 105)?).map(Some)
    }
    pub fn mkdir(&mut self, p: &str) -> Result<(), String> {
        let mut a = string(p.as_bytes());
        put32(&mut a, 4);
        put32(&mut a, 0o700);
        let data = self.request(14, a)?;
        status(&data, 0)
    }
    pub fn remove(&mut self, p: &str, dir: bool) -> Result<(), String> {
        let data = self.request(if dir { 15 } else { 13 }, string(p.as_bytes()))?;
        status(&data, 0)
    }
    pub fn rename(&mut self, old: &str, new: &str, replace: bool) -> Result<(), String> {
        let mut a = if replace {
            if !self.replace {
                return Err("This SFTP server cannot replace files atomically.".into());
            }
            string(b"posix-rename@openssh.com")
        } else {
            Vec::new()
        };
        a.extend(string(old.as_bytes()));
        a.extend(string(new.as_bytes()));
        let data = self.request(if replace { 200 } else { 18 }, a)?;
        status(&data, 0)
    }
    pub fn open(&mut self, p: &str, write: bool) -> Result<Vec<u8>, String> {
        let mut a = string(p.as_bytes());
        put32(&mut a, if write { 2 | 8 | 32 } else { 1 });
        put32(&mut a, if write { 4 } else { 0 });
        if write {
            put32(&mut a, 0o600);
        }
        self.handle(3, a)
    }
    pub fn read(&mut self, h: &[u8], offset: u64) -> Result<Option<Vec<u8>>, String> {
        self.read_at(h, offset, 32768)
    }
    fn read_at(&mut self, h: &[u8], offset: u64, length: u32) -> Result<Option<Vec<u8>>, String> {
        let mut a = string(h);
        a.extend(offset.to_be_bytes());
        put32(&mut a, length);
        let data = self.request(5, a)?;
        read_data(&data, length as usize)
    }
    fn batch(
        &mut self,
        requests: Vec<(u8, Vec<u8>)>,
        timeout: Duration,
    ) -> Result<Vec<Vec<u8>>, String> {
        if self.broken || requests.is_empty() || requests.len() > 8 {
            return Err("Invalid SFTP response.".into());
        }
        let result = (|| {
            let mut ids = vec![];
            for (kind, args) in requests {
                self.id = self.id.wrapping_add(1);
                ids.push(self.id);
                let mut data = vec![kind];
                put32(&mut data, self.id);
                data.extend(args);
                self.send(&data, Instant::now() + timeout)?;
            }
            let mut replies: Vec<Option<Vec<u8>>> = vec![None; ids.len()];
            for _ in 0..ids.len() {
                // Bound each packet, not the entire progressing window.
                let data = self.receive(Instant::now() + timeout)?;
                if data.len() > 32768 + 1024 {
                    return Err("Invalid SFTP response.".into());
                }
                let mut reader = Reader(&data);
                reader.byte()?;
                let id = reader.u32()?;
                let index = ids
                    .iter()
                    .position(|sent| *sent == id)
                    .ok_or("Invalid SFTP response.")?;
                if replies[index].is_some() {
                    return Err("Invalid SFTP response.".into());
                }
                replies[index] = Some(data);
            }
            Ok(replies.into_iter().map(Option::unwrap).collect())
        })();
        if result.is_err() {
            self.broken = true;
        }
        result
    }
    pub fn read_batch(
        &mut self,
        h: &[u8],
        offset: u64,
        remaining: u64,
    ) -> Result<Option<Vec<u8>>, String> {
        if remaining == 0 {
            return self.read(h, offset);
        }
        let length = remaining.min(8 * 32768) as usize;
        let mut requests = vec![];
        for start in (0..length).step_by(32768) {
            let at = offset
                .checked_add(start as u64)
                .ok_or("Invalid SFTP response.")?;
            let mut args = string(h);
            args.extend(at.to_be_bytes());
            put32(&mut args, (length - start).min(32768) as u32);
            requests.push((5, args));
        }
        let replies = self.batch(requests, Duration::from_secs(30))?;
        let mut bytes = Vec::with_capacity(length);
        for (index, reply) in replies.iter().enumerate() {
            let expected = (length - index * 32768).min(32768);
            let mut part = read_data(reply, expected)?
                .ok_or("Source changed since preview. Prepare the transfer again.")?;
            // A server may return a short DATA packet before EOF; fill its exact range without skipping bytes.
            while part.len() < expected {
                let at = offset
                    .checked_add((index * 32768 + part.len()) as u64)
                    .ok_or("Invalid SFTP response.")?;
                let rest = self
                    .read_at(h, at, (expected - part.len()) as u32)?
                    .ok_or("Source changed since preview. Prepare the transfer again.")?;
                part.extend(rest);
            }
            bytes.extend(part);
        }
        Ok(Some(bytes))
    }
    pub fn write_batch(&mut self, h: &[u8], offset: u64, bytes: &[u8]) -> Result<(), String> {
        if bytes.is_empty() || bytes.len() > 8 * 32768 {
            return Err("Invalid SFTP response.".into());
        }
        let mut requests = vec![];
        for (index, bytes) in bytes.chunks(32768).enumerate() {
            let at = offset
                .checked_add((index * 32768) as u64)
                .ok_or("Invalid SFTP response.")?;
            let mut args = string(h);
            args.extend(at.to_be_bytes());
            args.extend(string(bytes));
            requests.push((6, args));
        }
        for data in self.batch(requests, Duration::from_secs(30))? {
            status(&data, 0)?;
        }
        Ok(())
    }
}
fn read_data(data: &[u8], limit: usize) -> Result<Option<Vec<u8>>, String> {
    if data.first() == Some(&101) && status(data, 1).is_ok() {
        return Ok(None);
    }
    let mut reader = response(data, 103)?;
    let bytes = reader.string()?;
    if bytes.is_empty() || bytes.len() > limit || !reader.0.is_empty() {
        return Err("Invalid SFTP response.".into());
    }
    Ok(Some(bytes.to_vec()))
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = rakit_terminal::kill_session(self.child.id());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
#[path = "../tests/protocol_tests.rs"]
mod tests;
