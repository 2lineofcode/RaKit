//! Single database writer: the latest layout snapshot wins, history is queued.

use rakit_core::{DataDir, history, layout};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
};

pub struct LayoutStore {
    pending: Arc<Mutex<Option<layout::Workspace>>>,
    records: Arc<Mutex<Vec<history::Record>>>,
    forgotten: Arc<Mutex<Vec<String>>>,
    wake: mpsc::SyncSender<()>,
    writer: thread::JoinHandle<()>,
}

impl LayoutStore {
    pub fn start(data: DataDir) -> std::io::Result<Self> {
        let pending: Arc<Mutex<Option<layout::Workspace>>> = Arc::default();
        let (wake, woken) = mpsc::sync_channel(1);
        let queued = pending.clone();
        let records: Arc<Mutex<Vec<history::Record>>> = Arc::default();
        let unsaved = records.clone();
        let forgotten: Arc<Mutex<Vec<String>>> = Arc::default();
        let removed = forgotten.clone();
        let writer = thread::Builder::new()
            .name("rakit-layout".into())
            .spawn(move || {
                let write = || {
                    if let Some(snapshot) = queued.lock().unwrap().take()
                        && let Err(error) = layout::save(&data, &snapshot)
                    {
                        eprintln!("{error}");
                    }
                    let records = std::mem::take(&mut *unsaved.lock().unwrap());
                    for record in records {
                        if let Err(error) = history::record(&data, &record) {
                            eprintln!("{error}");
                        }
                    }
                    for command in std::mem::take(&mut *removed.lock().unwrap()) {
                        if let Err(error) = history::forget(&data, &command) {
                            eprintln!("{error}");
                        }
                    }
                };
                while woken.recv().is_ok() {
                    write();
                }
                write();
            })?;
        Ok(Self {
            pending,
            records,
            forgotten,
            wake,
            writer,
        })
    }

    pub fn save(&self, snapshot: layout::Workspace) {
        *self.pending.lock().unwrap() = Some(snapshot);
        let _ = self.wake.try_send(());
    }

    /// A writer that cannot keep up drops new history rather than growing.
    pub fn record(&self, record: history::Record) {
        let mut records = self.records.lock().unwrap();
        if records.len() < 256 {
            records.push(record);
        }
        drop(records);
        let _ = self.wake.try_send(());
    }

    pub fn forget(&self, command: String) {
        self.forgotten.lock().unwrap().push(command);
        let _ = self.wake.try_send(());
    }

    /// Flush the last snapshot. Call off the main thread.
    pub fn finish(self) {
        drop(self.wake);
        let _ = self.writer.join();
    }
}
