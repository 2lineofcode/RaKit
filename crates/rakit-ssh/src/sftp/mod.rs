//! SFTP v3 over the system OpenSSH client, ported from RaKit src-tauri/src/ssh/sftp/.
mod commands;
mod dropped;
mod local;
mod model;
mod protocol;
mod terminal_images;
mod transfer;

pub use dropped::upload_dropped;
pub use model::{Directory, Entry, Preview, Progress, Side, TransferInput};
pub use terminal_images::{upload_terminal_files, upload_terminal_images};

use local::Local;
use protocol::Client;
use rakit_core::{
    DataDir,
    ssh::{Credentials, Host},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use transfer::{Job, Plan};

struct Remote {
    token: String,
    host: Host,
    client: Client,
}
struct Root {
    token: String,
    local: Local,
}
impl Root {
    fn directory(&self) -> Result<Directory, String> {
        Ok(Directory {
            token: self.token.clone(),
            label: self.local.label.clone(),
            path: "/".into(),
            entries: self.local.list("/")?,
            remote: false,
        })
    }
}
/// One SFTP workspace: two panels, one staged preview and a serial transfer queue.
///
/// Wrap it in an `Arc`. Every method that touches the filesystem or network blocks, so
/// call it from a background thread. Call `close` on quit: the queue worker keeps the
/// service alive until then.
pub struct Sftp {
    data: DataDir,
    credentials: Arc<dyn Credentials + Send + Sync>,
    local: Mutex<Option<Root>>,
    remote: Mutex<Option<Remote>>,
    peer: Mutex<Option<Remote>>,
    connect_cancel: Mutex<Option<Arc<AtomicBool>>>,
    peer_cancel: Mutex<Option<Arc<AtomicBool>>>,
    connecting: Mutex<()>,
    pending: Mutex<Option<Plan>>,
    jobs: Mutex<Vec<Job>>,
    // shortcut: retry until quit, add a profile journal if cleanup must survive restarts.
    partials: Mutex<Vec<(Host, String)>>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    wake: std::sync::Condvar,
    stopped: AtomicBool,
}
impl Sftp {
    pub fn new(data: DataDir, credentials: Arc<dyn Credentials + Send + Sync>) -> Self {
        Self {
            data,
            credentials,
            local: Mutex::default(),
            remote: Mutex::default(),
            peer: Mutex::default(),
            connect_cancel: Mutex::default(),
            peer_cancel: Mutex::default(),
            connecting: Mutex::default(),
            pending: Mutex::default(),
            jobs: Mutex::default(),
            partials: Mutex::default(),
            worker: Mutex::default(),
            wake: std::sync::Condvar::new(),
            stopped: AtomicBool::new(false),
        }
    }
    fn default_local(&self, home: &std::path::Path) -> Result<Directory, String> {
        let mut root = self.local.lock().map_err(|_| "SFTP unavailable.")?;
        if let Some(root) = root.as_ref() {
            return root.directory();
        }
        let selected = Root {
            token: uuid::Uuid::new_v4().to_string(),
            local: Local::new(home)?,
        };
        let directory = selected.directory()?;
        *root = Some(selected);
        Ok(directory)
    }
    /// Cancels everything, closes both connections and joins the queue worker.
    pub fn close(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Ok(jobs) = self.jobs.lock() {
            for job in jobs.iter() {
                job.cancel.store(true, Ordering::Release);
            }
        }
        self.wake.notify_all();
        // A preview holds both browsing slots, so cancel both before waiting on either.
        let _ = self.cancel_connection(Side::Remote);
        let _ = self.cancel_connection(Side::Peer);
        let _ = self.disconnect(Side::Remote);
        let _ = self.disconnect(Side::Peer);
        // Connecting clients own the process until publishing the browsing connection.
        drop(self.connecting.lock());
        let worker = self.worker.lock().ok().and_then(|mut worker| worker.take());
        if let Some(worker) = worker {
            let _ = worker.join();
        }
        if let Ok(mut plan) = self.pending.lock() {
            *plan = None;
        }
    }
    fn connection(&self, side: Side) -> Result<&Mutex<Option<Remote>>, String> {
        match side {
            Side::Remote => Ok(&self.remote),
            Side::Peer => Ok(&self.peer),
            Side::Local => Err("Invalid file action.".into()),
        }
    }
    fn connection_cancel(&self, side: Side) -> Result<&Mutex<Option<Arc<AtomicBool>>>, String> {
        match side {
            Side::Remote => Ok(&self.connect_cancel),
            Side::Peer => Ok(&self.peer_cancel),
            Side::Local => Err("Invalid file action.".into()),
        }
    }
    fn cancel_connection(&self, side: Side) -> Result<(), String> {
        if let Some(cancel) = self
            .connection_cancel(side)?
            .lock()
            .map_err(|_| "SFTP unavailable.")?
            .take()
        {
            cancel.store(true, Ordering::Release);
        }
        Ok(())
    }
    /// Cancels a pending connect and closes a browsing connection; queued transfers
    /// keep their own connections. May wait for an in-flight request.
    pub fn disconnect(&self, side: Side) -> Result<(), String> {
        self.cancel_connection(side)?;
        *self
            .connection(side)?
            .lock()
            .map_err(|_| "SFTP unavailable.")? = None;
        Ok(())
    }
    fn local(&self, token: &str) -> Result<Local, String> {
        if token.len() != 36 {
            return Err("Select a local folder first.".into());
        }
        let root = self.local.lock().map_err(|_| "SFTP unavailable.")?;
        let root = root
            .as_ref()
            .filter(|r| r.token == token)
            .ok_or("Select a local folder first.")?;
        root.local.copy()
    }
    fn remote(
        &self,
        side: Side,
        token: &str,
    ) -> Result<std::sync::MutexGuard<'_, Option<Remote>>, String> {
        if token.len() != 36 {
            return Err("Connect to an SFTP host first.".into());
        }
        let guard = self
            .connection(side)?
            .try_lock()
            .map_err(|_| "SFTP is busy. Try again shortly.")?;
        if guard.as_ref().is_none_or(|r| r.token != token) {
            return Err("Connect to an SFTP host first.".into());
        }
        Ok(guard)
    }
}
pub(super) fn path(value: &str) -> Result<(), String> {
    if value.is_empty() || value.len() > 4096 || value.chars().any(char::is_control) {
        return Err("Invalid file path.".into());
    }
    Ok(())
}
pub(super) fn name(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.len() > 255
        || value.contains('/')
        || value.chars().any(char::is_control)
    {
        return Err(
            "Enter a filename without slashes or control characters (255 bytes maximum).".into(),
        );
    }
    Ok(())
}
pub(super) fn join(dir: &str, n: &str) -> Result<String, String> {
    path(dir)?;
    name(n)?;
    let p = format!("{}/{}", dir.trim_end_matches('/'), n);
    path(&p)?;
    Ok(p)
}
fn validate_names(names: &[String]) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for n in names {
        name(n)?;
        if !seen.insert(n) {
            return Err("Invalid file action.".into());
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests;
