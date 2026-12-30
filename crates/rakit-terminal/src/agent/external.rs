//! Opt-in local hook service. Only the listener thread owns the registry and socket.
mod process;
#[cfg(test)]
mod tests;

use super::{AgentState, Event, hooks::Agent};
use async_channel::{Receiver, Sender};
use process::{Process, Source};
use std::{
    fs, io,
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt},
        net::UnixListener,
    },
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    net::UnixStream,
    time::{timeout, timeout_at},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id {
    pub agent: &'static str,
    pub pid: i32,
    pub started: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: Id,
    pub name: &'static str,
    pub cwd: Option<String>,
    pub source: Option<String>,
    pub state: AgentState,
    target: Option<Source>,
}

impl Session {
    pub fn new(id: Id, name: &'static str) -> Self {
        Self {
            id,
            name,
            cwd: None,
            source: None,
            state: AgentState::default(),
            target: None,
        }
    }

    pub fn can_focus(&self) -> bool {
        self.target.is_some()
    }

    /// Blocking. Recheck both process identities and their relationship before activation.
    pub fn focus(&self) -> bool {
        let Some(target) = self.target else {
            return false;
        };
        Process::read(self.id.pid).is_some_and(|p| {
            p.started == self.id.started
                && p.source()
                    .is_some_and(|(_, current)| current == Some(target))
        }) && target.activate()
    }
}

struct Message {
    agent: &'static str,
    pid: i32,
    event: Event,
}

impl Message {
    fn parse(line: &[u8]) -> Option<Self> {
        if line.len() > 64 {
            return None;
        }
        let mut fields = std::str::from_utf8(line)
            .ok()?
            .strip_suffix('\n')?
            .split(';');
        if fields.next()? != "v1" {
            return None;
        }
        let name = fields.next()?;
        let agent = Agent::ALL.into_iter().find(|a| a.name() == name)?.name();
        let kind = fields.next()?;
        let event = Event::ALL.into_iter().find(|(k, _)| *k == kind)?.1;
        let pid = fields.next()?;
        if fields.next().is_some() || !pid.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let pid = pid.parse().ok()?;
        (pid > 1).then_some(Self { agent, pid, event })
    }

    async fn read(stream: &mut UnixStream) -> Option<(Self, i32)> {
        let peer = stream.peer_cred().ok()?;
        if peer.uid() != unsafe { libc::geteuid() } {
            return None;
        }
        let mut bytes = [0; 65];
        let mut len = 0;
        while len < 64 {
            let n = stream.read(&mut bytes[len..]).await.ok()?;
            if n == 0 {
                return None;
            }
            len += n;
            if bytes[..len].contains(&b'\n') {
                return Some((Self::parse(&bytes[..len])?, peer.pid()?));
            }
        }
        None
    }

    fn apply(self, peer: i32, sessions: &mut Vec<Session>) -> Option<()> {
        let name = rakit_core::agent::named(self.agent, None)?;
        let process = Process::agent(peer, self.pid, name)?;
        let id = Id {
            agent: self.agent,
            pid: process.pid,
            started: process.started,
        };
        let cwd = process.cwd();
        let session = if let Some(s) = sessions.iter_mut().find(|s| s.id == id) {
            s
        } else {
            if sessions.len() >= 64 {
                return None;
            }
            let mut session = Session::new(id, name);
            if let Some((label, target)) = process.source() {
                session.source = Some(label);
                session.target = target;
            }
            sessions.push_mut(session)
        };
        session.cwd = cwd;
        session.state.name = Some(self.agent);
        // SessionEnd can precede /clear. Only process exit retires the identity.
        session.state.apply(self.event);
        Some(())
    }
}

pub struct Listener {
    pub updates: Receiver<Vec<Session>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Listener {
    /// Blocking. Isolated profiles never bind the user's normal socket.
    pub fn start(data: &rakit_core::DataDir) -> io::Result<Self> {
        if data.is_isolated() {
            let dir = data.root().join("agents");
            let listener = Self::bind(&dir)?;
            if let Err(error) = super::hooks::dev_templates(&dir) {
                listener.stop();
                return Err(error);
            }
            return Ok(listener);
        }
        #[cfg(target_os = "linux")]
        let (base, dir) = ("XDG_RUNTIME_DIR", "rakit");
        #[cfg(target_os = "macos")]
        let (base, dir) = ("HOME", "Library/Application Support/RaKit Native");
        let root = std::env::var_os(base)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or(io::ErrorKind::InvalidInput)?;
        Self::bind(&root.join(dir))
    }

    fn bind(dir: &Path) -> io::Result<Self> {
        match fs::DirBuilder::new().mode(0o700).create(dir) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let meta = dir.symlink_metadata()?;
        if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let path = dir.join("agent.sock");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let listener = match UnixListener::bind(&path) {
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                let old = path.symlink_metadata()?;
                if !old.file_type().is_socket() || old.uid() != meta.uid() {
                    return Err(e);
                }
                let probe = runtime.block_on(async {
                    timeout(Duration::from_millis(200), UnixStream::connect(&path)).await
                });
                if !matches!(probe, Ok(Err(err)) if err.kind() == io::ErrorKind::ConnectionRefused)
                    || path.symlink_metadata()?.ino() != old.ino()
                {
                    return Err(e);
                }
                fs::remove_file(&path)?;
                UnixListener::bind(&path)?
            }
            result => result?,
        };
        let socket = Socket {
            inode: path.symlink_metadata()?.ino(),
            path,
        };
        listener.set_nonblocking(true)?;
        let (tx, updates) = async_channel::bounded(1);
        let worker = thread::Builder::new()
            .name("rakit-agents".into())
            .spawn(move || {
                let _socket = socket;
                runtime.block_on(futures_lite::future::or(tx.closed(), serve(listener, &tx)));
            })?;
        Ok(Self {
            updates,
            worker: Some(worker),
        })
    }

    /// Blocking shutdown for orderly disable, restart and quit.
    pub fn stop(mut self) {
        self.updates.close();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.updates.close();
    }
}

struct Socket {
    path: PathBuf,
    inode: u64,
}

impl Drop for Socket {
    fn drop(&mut self) {
        if self
            .path
            .symlink_metadata()
            .is_ok_and(|m| m.ino() == self.inode && m.file_type().is_socket())
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

async fn serve(listener: UnixListener, tx: &Sender<Vec<Session>>) {
    let Ok(listener) = tokio::net::UnixListener::from_std(listener) else {
        return;
    };
    let mut sessions: Vec<Session> = Vec::new();
    let mut deadline = None;
    loop {
        let accepted = if sessions.is_empty() {
            deadline = None;
            listener.accept().await
        } else {
            let now = tokio::time::Instant::now();
            let at = *deadline.get_or_insert(now + Duration::from_secs(5));
            if now >= at {
                deadline = None;
                let n = sessions.len();
                sessions
                    .retain(|s| Process::read(s.id.pid).is_some_and(|p| p.started == s.id.started));
                if sessions.len() != n {
                    let _ = tx.force_send(sessions.clone());
                }
                continue;
            }
            let Ok(result) = timeout_at(at, listener.accept()).await else {
                continue;
            };
            result
        };
        let Ok((mut stream, _)) = accepted else {
            return;
        };
        if let Ok(Some((msg, peer))) =
            timeout(Duration::from_millis(200), Message::read(&mut stream)).await
            && msg.apply(peer, &mut sessions).is_some()
        {
            let _ = tx.force_send(sessions.clone());
        }
    }
}
