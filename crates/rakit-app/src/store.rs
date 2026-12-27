//! Single database writer: the latest layout snapshot wins, history is queued.

use crate::workspace::state;
use rakit_core::{DataDir, history, layout};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread,
};

type Forgotten = (String, Option<history::HistoryHost>);

pub struct LayoutStore {
    pending: Arc<Mutex<Option<layout::Workspace>>>,
    ui: Arc<Mutex<Option<state::State>>>,
    records: Arc<Mutex<Vec<history::Record>>>,
    forgotten: Arc<Mutex<Vec<Forgotten>>>,
    wake: mpsc::SyncSender<()>,
    writer: thread::JoinHandle<()>,
}

impl LayoutStore {
    pub fn start(data: DataDir) -> std::io::Result<Self> {
        let pending: Arc<Mutex<Option<layout::Workspace>>> = Arc::default();
        let (wake, woken) = mpsc::sync_channel(1);
        let queued = pending.clone();
        let ui: Arc<Mutex<Option<state::State>>> = Arc::default();
        let ui_queued = ui.clone();
        let records: Arc<Mutex<Vec<history::Record>>> = Arc::default();
        let unsaved = records.clone();
        let forgotten: Arc<Mutex<Vec<Forgotten>>> = Arc::default();
        let removed = forgotten.clone();
        let writer = thread::Builder::new()
            .name("rakit-layout".into())
            .spawn(move || {
                let write = || {
                    let snapshot = queued.lock().unwrap().take();
                    if let Some(snapshot) = snapshot
                        && let Err(error) = layout::save(&data, &snapshot)
                    {
                        eprintln!("{error}");
                        // Retried with the next write unless a newer layout arrives.
                        queued.lock().unwrap().get_or_insert(snapshot);
                    }
                    let ui = ui_queued.lock().unwrap().take();
                    if let Some(ui) = ui
                        && state::save(&data, &ui).is_err()
                    {
                        eprintln!("Unable to save native workspace state.");
                        ui_queued.lock().unwrap().get_or_insert(ui);
                    }
                    let records = std::mem::take(&mut *unsaved.lock().unwrap());
                    for record in records {
                        if let Err(error) = history::record(&data, &record) {
                            eprintln!("{error}");
                        }
                    }
                    for (command, host) in std::mem::take(&mut *removed.lock().unwrap()) {
                        if let Err(error) = history::forget_for(&data, &command, host.as_ref()) {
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
            ui,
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

    pub fn save_ui(&self, snapshot: state::State) {
        *self.ui.lock().unwrap() = Some(snapshot);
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

    pub fn forget(&self, command: String, host: Option<history::HistoryHost>) {
        let mut forgotten = self.forgotten.lock().unwrap();
        if forgotten.len() < 256 {
            forgotten.push((command, host));
        }
        drop(forgotten);
        let _ = self.wake.try_send(());
    }

    /// Flush the last snapshot. Call off the main thread.
    pub fn finish(self) {
        drop(self.wake);
        let _ = self.writer.join();
    }
}
