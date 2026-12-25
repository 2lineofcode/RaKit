use super::{Snapshot, history, notifications, validate_host};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Condvar;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::thread;
use std::time::Duration;
use std::time::Instant;

pub(super) struct Worker {
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) join: thread::JoinHandle<()>,
}

#[derive(Default)]
pub(super) struct Session {
    pub(super) history: Option<(i64, PathBuf)>,
    pub(super) alias: String,
    notifications: Arc<notifications::Notifications>,
    pub(super) interval: Arc<AtomicU64>,
    wake: Arc<(Mutex<()>, Condvar)>,
    pub(super) data: Arc<Mutex<Snapshot>>,
    pub(super) worker: Mutex<Option<Worker>>,
}

impl Session {
    pub(super) fn start(&self, host: &str) -> Result<(), String> {
        self.start_with_probe(host, super::probe::probe)
    }
    fn start_with_probe(
        &self,
        host: &str,
        mut probe: impl FnMut(&str, &AtomicBool) -> Result<Option<Option<f64>>, String> + Send + 'static,
    ) -> Result<(), String> {
        let host = validate_host(host)?;
        let mut slot = self.worker.lock().map_err(|_| "Ping worker lock failed.")?;
        if let Some(worker) = slot.as_ref() {
            if !worker.join.is_finished() {
                return Err("Stop the current ping before starting another.".into());
            }
        }
        if let Some(worker) = slot.take() {
            worker.join.join().map_err(|_| "Ping worker failed.")?;
        }
        *self.data.lock().map_err(|_| "Ping state lock failed.")? = Snapshot {
            status: "running".into(),
            host: host.clone(),
            message: "Waiting for the first reply…".into(),
            ..Snapshot::default()
        };
        let data = self.data.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let interval = self.interval.clone();
        let wake = self.wake.clone();
        let history = self.history.clone();
        let notifications = self.notifications.clone();
        let join = thread::Builder::new()
            .name("ping".into())
            .spawn(move || {
                let mut alerts = notifications::AlertState::default();
                let mut history = history.map(|(id, path)| history::Recorder::new(id, path));
                while !stop.load(Ordering::Relaxed) {
                    let at = Instant::now();
                    let result = probe(&host, &stop);
                    let Ok(mut state) = data.lock() else {
                        break;
                    };
                    match result {
                        Ok(Some(latency)) => {
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                            state.probe_error = None;
                            state.record(latency);
                            let recorded_at = state.samples.back().map_or(0, |probe| probe.at);
                            drop(state);
                            if let Some(history) = history.as_mut() {
                                if history.probe(latency.is_some(), recorded_at).is_err() {
                                    if let Ok(mut state) = data.lock() {
                                        state.history_error =
                                            Some("Some Ping events could not be saved.".into());
                                    }
                                }
                            }
                            match notifications.probe(&mut alerts, latency.is_some(), &host) {
                                Ok(false) => {}
                                result => {
                                    if let Ok(mut state) = data.lock() {
                                        state.notification_error = result.err();
                                    }
                                }
                            }
                        }
                        Ok(None) => break,
                        Err(error) => {
                            state.probe_error = Some(error);
                            alerts = notifications::AlertState::default();
                            drop(state);
                            if let Some(history) = history.as_mut() {
                                if history.interrupt().is_err() {
                                    if let Ok(mut state) = data.lock() {
                                        state.history_error =
                                            Some("Some Ping events could not be saved.".into());
                                    }
                                }
                            }
                        }
                    }
                    let mut waiting = wake.0.lock().unwrap_or_else(|error| error.into_inner());
                    while !stop.load(Ordering::Relaxed) {
                        let remaining =
                            Duration::from_secs(interval.load(Ordering::Relaxed).max(1))
                                .saturating_sub(at.elapsed());
                        if remaining.is_zero() {
                            break;
                        }
                        waiting = wake
                            .1
                            .wait_timeout(waiting, remaining)
                            .unwrap_or_else(|error| error.into_inner())
                            .0;
                    }
                }
                if let Some(history) = history.as_mut() {
                    if history.finish().is_err() {
                        if let Ok(mut state) = data.lock() {
                            state.history_error =
                                Some("Some Ping events could not be saved.".into());
                        }
                    }
                }
            })
            .map_err(|error| {
                if let Ok(mut state) = self.data.lock() {
                    state.status = "error".into();
                    state.message = format!("Failed to start ping worker: {error}");
                }
                format!("Failed to start ping worker: {error}")
            })?;
        *slot = Some(Worker { cancel, join });
        Ok(())
    }
    pub fn stop(&self) -> Result<(), String> {
        let mut slot = self.worker.lock().map_err(|_| "Ping worker lock failed.")?;
        if let Some(worker) = slot.take() {
            worker.cancel.store(true, Ordering::Relaxed);
            self.wake();
            worker.join.join().map_err(|_| "Ping worker failed.")?;
        }
        let mut data = self.data.lock().map_err(|_| "Ping state lock failed.")?;
        if data.status == "running" {
            data.probe_error = None;
            data.status = "stopped".into();
            data.message = "Ping stopped.".into();
        }
        Ok(())
    }
    pub(super) fn snapshot(&self) -> Result<Snapshot, String> {
        self.data
            .lock()
            .map(|data| data.clone())
            .map_err(|_| "Ping state lock failed.".into())
    }
    pub(super) fn wake(&self) {
        // Hold the same lock as the waiter so Stop/interval updates cannot lose their wakeup.
        let _guard = self
            .wake
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.wake.1.notify_all();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl Session {
    pub(super) fn for_host(
        host: String,
        interval: Arc<AtomicU64>,
        notifications: Arc<notifications::Notifications>,
    ) -> Self {
        Self {
            history: None,
            alias: String::new(),
            interval,
            notifications,
            wake: Arc::default(),
            data: Arc::new(Mutex::new(Snapshot {
                host,
                ..Snapshot::default()
            })),
            worker: Mutex::new(None),
        }
    }
}
