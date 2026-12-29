mod history;
mod model;
mod notifications;
mod probe;
mod session;
mod storage;
pub use model::{HostSnapshot, Incident, Probe, Snapshot, TrayHost};
pub use notifications::{Alert, AlertDelivery};
use rakit_core::DataDir;
use session::Session;
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{File, OpenOptions},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};
use storage::Storage;

const HISTORY: usize = 60;

use crate::host_history::validate_host;

/// One bounded probe without a saved host, session, history or alerts.
pub fn probe_once(host: &str, cancel: &AtomicBool) -> Option<f64> {
    let host = validate_host(host).ok()?;
    probe::probe(&host, cancel).ok().flatten().flatten()
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            status: "idle".into(),
            host: String::new(),
            message: "Ready to ping.".into(),
            completed: 0,
            received: 0,
            average_ms: None,
            min_ms: None,
            max_ms: None,
            samples: VecDeque::new(),
            probe_error: None,
            history_error: None,
            notification_error: None,
        }
    }
}
impl Snapshot {
    fn record(&mut self, latency: Option<f64>) {
        self.completed += 1;
        if let Some(ms) = latency {
            self.received += 1;
            self.average_ms = Some(
                self.average_ms.unwrap_or(0.0)
                    + (ms - self.average_ms.unwrap_or(0.0)) / self.received as f64,
            );
            self.min_ms = Some(self.min_ms.map_or(ms, |old| old.min(ms)));
            self.max_ms = Some(self.max_ms.map_or(ms, |old| old.max(ms)));
        }
        if self.samples.len() == HISTORY {
            self.samples.pop_front();
        }
        self.samples.push_back(Probe {
            sequence: self.completed,
            at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            latency_ms: latency,
        });
        self.message = if latency.is_some() {
            "Reply received."
        } else {
            "No reply within 1 second."
        }
        .into();
    }
}

const MAX_HOSTS: usize = 20;
struct Hosts {
    store: Storage,
    sessions: BTreeMap<i64, Session>,
    order: Vec<i64>,
    _ownership: Option<File>,
}

pub struct Ping {
    closing: AtomicBool,
    startup_attempted: Mutex<bool>,

    interval: Arc<AtomicU64>,
    notifications: Arc<notifications::Notifications>,
    data: DataDir,
    hosts: Mutex<Option<Hosts>>,
}
impl Ping {
    pub fn tray_status(
        &self,
        selected: Option<i64>,
        include_hosts: bool,
    ) -> Result<(Option<f64>, Vec<TrayHost>), String> {
        self.with_hosts(|hosts| {
            let mut latency = None;
            let mut rows = Vec::new();
            for &id in &hosts.order {
                if selected.is_some_and(|selected| selected != id) && !include_hosts {
                    continue;
                }
                let session = hosts.sessions.get(&id).ok_or("Ping host not found.")?;
                let data = session.data.lock().map_err(|_| "Ping state lock failed.")?;
                let reply = data.running_latency();
                if selected == Some(id) || (selected.is_none() && latency.is_none()) {
                    latency = reply;
                }
                if include_hosts {
                    let status = match data.status.as_str() {
                        _ if data.probe_error.is_some() => "Unavailable",
                        "running" if data.completed == 0 => "Probing…",
                        "running" if reply.is_none() => "No reply",
                        "running" => "Reply received",
                        "stopped" => "Paused",
                        "error" => "Unavailable",
                        _ => "Idle",
                    };
                    rows.push(TrayHost {
                        name: if session.alias.is_empty() {
                            data.host.clone()
                        } else {
                            session.alias.clone()
                        },
                        status,
                        latency: reply,
                    });
                } else if selected.is_some() || latency.is_some() {
                    break;
                }
            }
            Ok((latency, rows))
        })
    }

    pub fn set_notifications(&self, enabled: bool, misses: u16, delivery: AlertDelivery) {
        self.notifications.configure(enabled, misses, delivery);
    }

    pub fn set_interval(&self, seconds: u64) {
        if self.interval.swap(seconds.clamp(1, 60), Ordering::Relaxed) == seconds.clamp(1, 60) {
            return;
        }
        if let Ok(hosts) = self.hosts.lock()
            && let Some(hosts) = hosts.as_ref()
        {
            for session in hosts.sessions.values() {
                session.wake();
            }
        }
    }
    pub fn new(data: DataDir) -> Self {
        Self {
            interval: Arc::new(AtomicU64::new(1)),
            notifications: Arc::default(),

            closing: AtomicBool::new(false),
            startup_attempted: Mutex::new(false),
            data,
            hosts: Mutex::new(None),
        }
    }
    fn with_hosts<T>(
        &self,
        action: impl FnOnce(&mut Hosts) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut hosts = self.hosts.lock().map_err(|_| "Ping hosts lock failed.")?;
        if self.closing.load(Ordering::Acquire) {
            return Err("Ping is closing.".into());
        }
        if hosts.is_none() {
            *hosts = Some(Hosts::open(
                &self.data,
                self.interval.clone(),
                self.notifications.clone(),
            )?);
        }
        action(hosts.as_mut().ok_or("Ping hosts unavailable.")?)
    }
    pub fn writable(&self) -> bool {
        self.data.is_writable()
    }
    fn require_write(&self) -> Result<(), String> {
        if self.writable() {
            Ok(())
        } else {
            Err("Ping changes require an isolated profile.".into())
        }
    }
    pub fn history(&self, id: i64) -> Result<Vec<Incident>, String> {
        self.with_hosts(|hosts| {
            if !hosts.sessions.contains_key(&id) {
                return Err("Ping host not found.".into());
            }
            hosts.store.ping_incidents(id)
        })
    }
    pub fn suggestions(&self) -> Result<Vec<String>, String> {
        crate::host_history::load(&self.data)
    }
    pub fn clear_history(&self, id: i64) -> Result<(), String> {
        self.require_write()?;
        self.with_hosts(|hosts| {
            if !hosts.sessions.contains_key(&id) {
                return Err("Ping host not found.".into());
            }
            hosts.store.clear_ping_incidents(id)
        })
    }
    pub fn snapshot(&self) -> Result<Vec<HostSnapshot>, String> {
        self.with_hosts(|hosts| {
            hosts
                .order
                .iter()
                .map(|&id| {
                    let session = hosts.sessions.get(&id).ok_or("Ping host not found.")?;
                    Ok(HostSnapshot {
                        id,
                        alias: session.alias.clone(),
                        snapshot: session.snapshot()?,
                    })
                })
                .collect()
        })
    }
    pub fn add(&self, host: &str) -> Result<(), String> {
        self.require_write()?;
        let address = validate_host(host)?
            .trim_end_matches('.')
            .to_ascii_lowercase();
        self.with_hosts(|hosts| {
            if hosts.sessions.len() >= MAX_HOSTS {
                return Err("You can save up to 20 ping hosts.".into());
            }
            for session in hosts.sessions.values() {
                if session.snapshot()?.host == address {
                    return Err("This host is already saved.".into());
                }
            }
            let id = hosts.store.add(&address)?;
            let mut session =
                Session::for_host(address, self.interval.clone(), self.notifications.clone());
            session.history = Some((id, self.data.root().join("rakit.sqlite3")));
            hosts.sessions.insert(id, session);
            hosts.order.push(id);
            Ok(())
        })
    }
    pub fn reorder(&self, ids: &[i64]) -> Result<(), String> {
        self.require_write()?;
        self.with_hosts(|hosts| {
            hosts.store.reorder_ping_hosts(ids)?;
            hosts.order = ids.to_vec();
            Ok(())
        })
    }
    pub fn set_alias(&self, id: i64, alias: &str) -> Result<String, String> {
        self.require_write()?;
        self.with_hosts(|hosts| {
            let session = hosts.sessions.get_mut(&id).ok_or("Ping host not found.")?;
            let saved = hosts.store.set_alias(id, alias)?;
            session.alias = saved.clone();
            Ok(saved)
        })
    }
    pub fn remove(&self, id: i64) -> Result<(), String> {
        self.require_write()?;
        self.with_hosts(|hosts| {
            let session = hosts.sessions.get(&id).ok_or("Ping host not found.")?;
            session.stop()?;
            hosts.store.remove(id)?;
            hosts.sessions.remove(&id);
            hosts.order.retain(|&saved| saved != id);
            Ok(())
        })
    }
    pub fn autostart(&self, enabled: bool) -> Result<(), String> {
        if !enabled {
            return Ok(());
        }
        self.require_write()?;
        let mut attempted = self
            .startup_attempted
            .lock()
            .map_err(|_| "Ping startup lock failed.")?;
        if *attempted {
            return Ok(());
        }
        if enabled {
            self.with_hosts(|hosts| hosts.start_ids(&hosts.store.ping_resume_ids()?))?;
        }
        *attempted = true;
        Ok(())
    }
    pub fn start(&self, id: Option<i64>) -> Result<(), String> {
        self.require_write()?;
        self.with_hosts(|hosts| {
            if id.is_some_and(|id| !hosts.sessions.contains_key(&id)) {
                return Err("Ping host not found.".into());
            }
            let ids = id.map(|id| vec![id]).unwrap_or_else(|| hosts.order.clone());
            hosts.store.set_ping_resume(id, true)?;
            hosts.start_ids(&ids)
        })
    }
    pub fn stop_requested(&self, id: Option<i64>) -> Result<(), String> {
        self.require_write()?;
        self.with_hosts(|hosts| {
            if id.is_some_and(|id| !hosts.sessions.contains_key(&id)) {
                return Err("Ping host not found.".into());
            }
            hosts.store.set_ping_resume(id, false)?;
            hosts.stop_ids(id)
        })
    }
    pub fn stop(&self) -> Result<(), String> {
        // Shutdown stops workers without changing the user's saved run intent.
        let hosts = self.hosts.lock().map_err(|_| "Ping hosts lock failed.")?;
        if let Some(hosts) = hosts.as_ref() {
            hosts.stop_ids(None)?;
        }
        Ok(())
    }
    pub fn close(&self) {
        self.closing.store(true, Ordering::Release);
        if let Ok(mut slot) = self.hosts.lock()
            && let Some(hosts) = slot.take()
        {
            let _ = hosts.stop_ids(None);
        }
    }
}
impl Drop for Ping {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
impl Hosts {
    fn start_ids(&self, ids: &[i64]) -> Result<(), String> {
        let mut errors = vec![];
        for id in ids {
            let session = self.sessions.get(id).ok_or("Ping host not found.")?;
            let snapshot = session.snapshot()?;
            if snapshot.status != "running"
                && let Err(error) = session.start(&snapshot.host)
            {
                errors.push(format!("{}: {error}", snapshot.host));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
    fn stop_ids(&self, id: Option<i64>) -> Result<(), String> {
        let sessions: Vec<_> = self
            .sessions
            .iter()
            .filter(|(key, _)| id.is_none_or(|id| id == **key))
            .map(|(_, session)| session)
            .collect();
        // Signal all selected workers before joining any of them.
        for session in &sessions {
            if let Some(worker) = session
                .worker
                .lock()
                .map_err(|_| "Ping worker lock failed.")?
                .as_ref()
            {
                worker.cancel.store(true, Ordering::Relaxed);
            }
        }
        let mut errors = vec![];
        for session in sessions {
            if let Err(error) = session.stop() {
                errors.push(error);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    fn open(
        data: &DataDir,
        interval: Arc<AtomicU64>,
        notifications: Arc<notifications::Notifications>,
    ) -> Result<Self, String> {
        let writable = data.is_writable();
        let path = data.root().join("rakit.sqlite3");
        // Keep the lock on disk so another process always opens the same inode.
        let ownership = if writable {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            let ownership = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path.with_extension("ping.lock"))
                .map_err(|error| format!("Unable to open the Ping lock: {error}"))?;
            ownership.try_lock().map_err(|error| match error {
                std::fs::TryLockError::WouldBlock => {
                    "Ping is active in another RaKit instance.".into()
                }
                std::fs::TryLockError::Error(error) => format!("Unable to lock Ping: {error}"),
            })?;
            Some(ownership)
        } else {
            None
        };
        let store = Storage::open(data, writable)?;
        let rows = store.hosts()?;
        if writable {
            store.interrupt_ping_incidents()?;
        }
        if rows.len() > MAX_HOSTS {
            return Err("The saved ping host list exceeds the 20-host limit.".into());
        }
        let mut sessions = BTreeMap::new();
        let order = rows.iter().map(|row| row.0).collect();
        for (id, host, alias) in rows {
            validate_host(&host).map_err(|e| format!("Invalid saved ping host: {e}"))?;
            let mut session = Session::for_host(host, interval.clone(), notifications.clone());
            session.alias = alias;
            session.history = Some((id, path.to_path_buf()));
            sessions.insert(id, session);
        }
        Ok(Self {
            store,
            sessions,
            order,
            _ownership: ownership,
        })
    }
}

#[cfg(test)]
mod tests;
