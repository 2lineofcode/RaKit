use super::*;

impl SftpView {
    /// Scan a transfer and ask the user to confirm it.
    pub(super) fn prepare(
        &mut self,
        index: usize,
        names: Vec<String>,
        destination: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(service), Some(left), Some(right)) = (
            self.service.clone(),
            self.panels[LEFT].directory.clone(),
            self.panels[RIGHT].directory.clone(),
        ) else {
            return;
        };
        let (source, target) = if index == LEFT {
            (&left, &right)
        } else {
            (&right, &left)
        };
        let input = TransferInput {
            direction: if index == LEFT {
                Side::Local
            } else {
                Side::Remote
            },
            peer: left.remote,
            local_token: left.token.clone(),
            remote_token: right.token.clone(),
            source: source.path.clone(),
            destination: destination.unwrap_or_else(|| target.path.clone()),
            names,
        };
        self.stage(window, cx, move || service.preview(input));
    }

    fn stage(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        preview: impl FnOnce() -> Result<Preview, String> + Send + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        let serial = self.modal_serial;
        let task = cx.background_spawn(async move { preview() });
        cx.spawn_in(window, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                let current = view.visible
                    && view.window_visible
                    && view.modal_serial == serial
                    && view.modal.is_none();
                match result {
                    Ok(preview) if current => view.show_modal(
                        Modal::Transfer {
                            preview,
                            replace: false,
                        },
                        window,
                        cx,
                    ),
                    Ok(preview) => view.discard(preview.id, cx),
                    Err(error) if current => view.error = Some(error),
                    Err(_) => {}
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn retry(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(service) = self.service.clone() {
            self.stage(window, cx, move || service.retry(&id));
        }
    }

    /// Cancel one job, or clear every finished one with an empty ID.
    pub(super) fn job(&mut self, id: String, cancel: bool, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let task = cx.background_spawn(async move {
            if cancel {
                service.cancel(&id)
            } else {
                service.clear(&id)
            }
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                match result {
                    Err(error) => view.error = Some(error),
                    Ok(()) if !cancel => view.refresh_pending = true,
                    Ok(()) => {}
                }
                view.start_poll(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Follow the queue until nothing is running. `jobs` and `clear` do no I/O.
    pub(super) fn start_poll(&mut self, cx: &mut Context<Self>) {
        if !self.visible || !self.window_visible {
            return;
        }
        self.poll = Some(cx.spawn(async move |view, cx| {
            while matches!(view.update(cx, Self::read_jobs), Ok(true)) {
                cx.background_executor()
                    .timer(Duration::from_millis(750))
                    .await;
            }
        }));
    }

    /// True while another read is needed.
    fn read_jobs(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(service) = self.service.clone() else {
            return false;
        };
        let jobs = match service.jobs() {
            Ok(jobs) => jobs,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return false;
            }
        };
        let finished = |status: &str| matches!(status, "completed" | "failed" | "cancelled");
        if jobs
            .iter()
            .any(|job| finished(&job.status) && self.statuses.get(&job.id) != Some(&job.status))
        {
            self.refresh_pending = true;
        }
        self.statuses = jobs
            .iter()
            .map(|job| (job.id.clone(), job.status.clone()))
            .collect();
        for job in jobs.iter().filter(|job| job.status == "completed") {
            let _ = service.clear(&job.id);
        }
        let next: Vec<Progress> = jobs
            .into_iter()
            .filter(|job| job.status != "completed")
            .collect();
        let changed = next.len() != self.jobs.len()
            || next
                .iter()
                .zip(&self.jobs)
                .any(|(a, b)| a.id != b.id || a.status != b.status || a.bytes != b.bytes);
        let active = next.iter().any(|job| !finished(&job.status));
        self.jobs = next;
        self.flush_refresh(cx);
        if changed {
            cx.notify();
        }
        active || self.refresh_pending
    }
}
