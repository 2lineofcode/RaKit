//! Single writer thread for the terminal layout; the latest snapshot wins.

use rakit_core::{DataDir, layout};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
};

pub struct LayoutStore {
    pending: Arc<Mutex<Option<layout::Workspace>>>,
    wake: mpsc::SyncSender<()>,
    writer: thread::JoinHandle<()>,
}

impl LayoutStore {
    pub fn start(data: DataDir) -> std::io::Result<Self> {
        let pending: Arc<Mutex<Option<layout::Workspace>>> = Arc::default();
        let (wake, woken) = mpsc::sync_channel(1);
        let queued = pending.clone();
        let writer = thread::Builder::new()
            .name("rakit-layout".into())
            .spawn(move || {
                let write = || {
                    if let Some(snapshot) = queued.lock().unwrap().take()
                        && let Err(error) = layout::save(&data, &snapshot)
                    {
                        eprintln!("{error}");
                    }
                };
                while woken.recv().is_ok() {
                    write();
                }
                write();
            })?;
        Ok(Self {
            pending,
            wake,
            writer,
        })
    }

    pub fn save(&self, snapshot: layout::Workspace) {
        *self.pending.lock().unwrap() = Some(snapshot);
        let _ = self.wake.try_send(());
    }

    /// Flush the last snapshot. Call off the main thread.
    pub fn finish(self) {
        drop(self.wake);
        let _ = self.writer.join();
    }
}
