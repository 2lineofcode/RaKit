//! Local TCP forwarding backend, ported from RaKit src-tauri/src/ssh/tunnels/.
//!
//! [`Tunnels`] is owned by the app. Its methods touch SQLite and may join a worker,
//! so call them off the main thread and call [`Tunnels::close`] on quit.

mod client;
mod storage;

use rakit_core::{
    DataDir,
    ssh::{self, Credentials, Host},
};
use std::{
    collections::HashMap,
    io::Write,
    os::unix::net::UnixStream,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

const WORKER_FAILED: &str = "SSH tunnel worker failed.";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tunnel {
    /// Zero for a definition that has not been saved yet.
    pub id: i64,
    pub host_id: i64,
    pub label: String,
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
}

impl Tunnel {
    pub fn validate(mut self) -> Result<Self, &'static str> {
        self.label = self.label.trim().into();
        self.remote_host = self.remote_host.trim().into();
        if self.id < 0 || self.host_id <= 0 {
            return Err("Choose a saved SSH host.");
        }
        if self.label.is_empty()
            || self.label.chars().count() > 80
            || self.label.len() > 320
            || self.label.chars().any(char::is_control)
        {
            return Err("Enter a tunnel name of up to 80 characters.");
        }
        if self.local_port < 1024 || self.remote_port == 0 {
            return Err("Local port must be 1024–65535; destination port must be 1–65535.");
        }
        if self.remote_host.is_empty()
            || self.remote_host.len() > 253
            || self.remote_host.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || !label.as_bytes()[0].is_ascii_alphanumeric()
                    || !label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
        {
            return Err("Enter a destination hostname or IPv4 address.");
        }
        Ok(self)
    }

    fn forward(&self) -> String {
        format!(
            "127.0.0.1:{}:{}:{}",
            self.local_port, self.remote_host, self.remote_port
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Stopped,
    Starting,
    /// The master is authenticated and the listener accepted; the destination is not probed.
    Running,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub tunnel: Tunnel,
    pub status: Status,
    /// Set only when `status` is [`Status::Failed`].
    pub error: Option<&'static str>,
}

type Progress = (Status, Option<&'static str>);

struct Run {
    local_port: u16,
    cancelled: Arc<AtomicBool>,
    wake: UnixStream,
    progress: Arc<Mutex<Progress>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Run {
    fn active(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| !worker.is_finished())
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        let _ = (&self.wake).write(&[0]);
    }

    fn stop(&mut self) {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct Tunnels {
    data: DataDir,
    credentials: Arc<dyn Credentials + Send + Sync>,
    closing: AtomicBool,
    runs: Mutex<HashMap<i64, Run>>,
}

impl Tunnels {
    pub fn new(data: DataDir, credentials: Arc<dyn Credentials + Send + Sync>) -> Self {
        Self {
            data,
            credentials,
            closing: AtomicBool::new(false),
            runs: Mutex::default(),
        }
    }

    fn runs(&self) -> Result<MutexGuard<'_, HashMap<i64, Run>>, &'static str> {
        self.runs.lock().map_err(|_| WORKER_FAILED)
    }

    /// Saved tunnels in their saved order, each with its current state.
    pub fn snapshot(&self) -> Result<Vec<Snapshot>, &'static str> {
        let tunnels = storage::list(&self.data)?;
        let runs = self.runs()?;
        tunnels
            .into_iter()
            .map(|tunnel| {
                let (status, error) = runs
                    .get(&tunnel.id)
                    .map(|run| {
                        run.progress
                            .lock()
                            .map(|progress| *progress)
                            .map_err(|_| WORKER_FAILED)
                    })
                    .transpose()?
                    .unwrap_or_default();
                Ok(Snapshot {
                    tunnel,
                    status,
                    error,
                })
            })
            .collect()
    }

    /// Create (`id == 0`) or update a definition. Never opens a connection.
    pub fn save(&self, tunnel: Tunnel) -> Result<Tunnel, &'static str> {
        let mut runs = self.runs()?;
        if runs.get(&tunnel.id).is_some_and(Run::active) {
            return Err("Stop the tunnel before editing or removing it.");
        }
        let saved = storage::save(&self.data, tunnel)?;
        runs.remove(&saved.id);
        Ok(saved)
    }

    pub fn remove(&self, id: i64) -> Result<(), &'static str> {
        let mut runs = self.runs()?;
        if runs.get(&id).is_some_and(Run::active) {
            return Err("Stop the tunnel before editing or removing it.");
        }
        storage::remove(&self.data, id)?;
        runs.remove(&id);
        Ok(())
    }

    /// `ids` must hold every saved tunnel exactly once. Running tunnels are unaffected.
    pub fn reorder(&self, ids: &[i64]) -> Result<(), &'static str> {
        storage::reorder(&self.data, ids)
    }

    /// Returns once the worker exists; follow progress through [`Self::snapshot`].
    pub fn start(&self, id: i64) -> Result<(), &'static str> {
        let mut runs = self.runs()?;
        if self.closing.load(Ordering::Acquire) {
            return Err("SSH tunnels are shutting down.");
        }
        let tunnel = storage::get(&self.data, id)?.validate()?;
        let host = ssh::host(&self.data, tunnel.host_id)?;
        if runs.get(&id).is_some_and(Run::active) {
            return Err("SSH tunnel is already active.");
        }
        if runs.values().filter(|run| run.active()).count() >= 16 {
            return Err("You can run up to 16 SSH tunnels.");
        }
        if runs
            .values()
            .any(|run| run.active() && run.local_port == tunnel.local_port)
        {
            return Err("Local port is already in use.");
        }
        let local_port = tunnel.local_port;
        let cancelled = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new((Status::Starting, None)));
        let (wake, woken) = UnixStream::pair().map_err(|_| "Unable to start SSH tunnel.")?;
        wake.set_nonblocking(true)
            .map_err(|_| "Unable to start SSH tunnel.")?;
        let worker = {
            let cancelled = cancelled.clone();
            let progress = progress.clone();
            let data = self.data.clone();
            let credentials = self.credentials.clone();
            thread::Builder::new()
                .name("ssh-tunnel".into())
                .spawn(move || {
                    let set = |value: Progress| {
                        if let Ok(mut progress) = progress.lock() {
                            *progress = value;
                        }
                    };
                    let result = password(&host, &data, &*credentials).and_then(|password| {
                        client::supervise(&tunnel, &host, password, &cancelled, &woken, || {
                            set((Status::Running, None))
                        })
                    });
                    set(match result {
                        Err(error) if !cancelled.load(Ordering::Acquire) => {
                            (Status::Failed, Some(error))
                        }
                        _ => (Status::Stopped, None),
                    });
                })
                .map_err(|_| "Unable to start SSH tunnel.")?
        };
        runs.insert(
            id,
            Run {
                local_port,
                cancelled,
                wake,
                progress,
                worker: Some(worker),
            },
        );
        Ok(())
    }

    /// Works while starting or running; returns after the SSH processes are reaped.
    pub fn stop(&self, id: i64) -> Result<(), &'static str> {
        if id <= 0 {
            return Err("SSH tunnel not found.");
        }
        if let Some(run) = self.runs()?.get_mut(&id) {
            run.stop();
        }
        Ok(())
    }

    /// Stop every tunnel and refuse new ones.
    pub fn close(&self) {
        self.closing.store(true, Ordering::Release);
        let mut runs = self
            .runs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Signal all before joining any.
        runs.values().for_each(Run::cancel);
        runs.clear();
    }
}

impl Drop for Tunnels {
    fn drop(&mut self) {
        self.close();
    }
}

/// Only passwords saved by RaKit Native are readable; other hosts use keys or the agent.
fn password(
    host: &Host,
    data: &DataDir,
    credentials: &dyn Credentials,
) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, &'static str> {
    if !host.has_native_password() {
        return Ok(None);
    }
    host.password(data, credentials)
        .map(Some)
        .ok_or("Unable to read the saved SSH password. Update it in host settings.")
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
