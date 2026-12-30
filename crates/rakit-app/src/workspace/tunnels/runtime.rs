use super::*;
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

/// Created on first use, off the main thread.
pub(super) type Backend = Arc<OnceLock<Result<(Tunnels, bool), &'static str>>>;

/// The backend and whether the profile accepts writes.
fn open(backend: &Backend, data: DataDir) -> Result<(&Tunnels, bool), &'static str> {
    backend
        .get_or_init(|| {
            let writable = data.is_writable();
            let passwords = Arc::new(PasswordFiles::new(&data));
            Ok((Tunnels::new(data, passwords), writable))
        })
        .as_ref()
        .map(|(tunnels, writable)| (tunnels, *writable))
        .map_err(|error| *error)
}

impl TunnelsView {
    pub(super) fn update_polling(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visible && window.is_visible() {
            self.poll(cx);
        } else {
            self.polling = None;
            self.stale = true;
            if self.visible {
                cx.stop_active_drag(window);
            }
        }
    }

    /// App quit: stop every tunnel and resolve once it is cleaned up.
    pub(in crate::workspace) fn shutdown(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.visible = false;
        self.polling = None;
        let backend = self.backend.clone();
        cx.background_spawn(async move {
            if let Ok((tunnels, _)) = backend.get_or_init(|| Err("SSH tunnels are shutting down."))
            {
                tunnels.close();
            }
        })
    }

    /// Read the state every second while it can change and the view is on screen.
    pub(super) fn poll(&mut self, cx: &mut Context<Self>) {
        if self.polling.is_some() || !self.stale {
            return;
        }
        self.polling = Some(cx.spawn(async move |view, cx| {
            loop {
                let Ok((busy, epoch, backend, data)) = view.read_with(cx, |view, _| {
                    (
                        view.busy,
                        view.epoch,
                        view.backend.clone(),
                        view.data.clone(),
                    )
                }) else {
                    return;
                };
                if busy {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    continue;
                }
                let result = cx
                    .background_spawn(async move {
                        let (tunnels, writable) = open(&backend, data)?;
                        Ok::<_, &'static str>((tunnels.snapshot()?, writable))
                    })
                    .await;
                let applied = view.update(cx, |view, cx| {
                    if view.epoch == epoch {
                        match result {
                            Ok((rows, writable)) => {
                                view.stale = rows.iter().any(|row| active(row.status));
                                view.rows = rows;
                                view.writable = writable;
                                view.ready = true;
                                view.load_error = None;
                            }
                            Err(error) => view.load_error = Some(error),
                        }
                    }
                    cx.notify();
                    if !view.stale {
                        view.polling = None;
                    }
                    view.stale
                });
                if !matches!(applied, Ok(true)) {
                    return;
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
            }
        }));
    }

    /// Run one backend call off the main thread, then refresh.
    pub(super) fn run(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Tunnels) -> Result<(), &'static str> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<(), &'static str>, &mut Window, &mut Context<Self>)
        + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.epoch += 1;
        self.action_error = None;
        self.form_error = None;
        let backend = self.backend.clone();
        let data = self.data.clone();
        let task = cx.background_spawn(async move { work(open(&backend, data)?.0) });
        cx.spawn_in(window, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                view.epoch += 1;
                view.stale = true;
                done(view, result, window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
