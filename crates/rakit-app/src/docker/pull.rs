use super::*;

impl DockerView {
    pub(super) fn pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((job, ..)) = &self.pull {
            job.stop();
            return;
        }
        let Some((input, _)) = &self.reference else {
            return;
        };
        let reference = input.read(cx).value().trim().to_owned();
        if !docker::valid_reference(&reference) {
            self.notice = Some(t("Enter an image reference, such as nginx:latest.").into());
            cx.notify();
            return;
        }
        self.request_pull(reference, window, cx);
    }

    /// Pulls a reference that is already known to be valid, asking first when remote.
    pub(super) fn request_pull(
        &mut self,
        reference: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.remote() {
            self.start_pull(reference, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Info,
            &tf("Pull {0}?", &[&reference]),
            Some(&format!("{}: {}", t("Docker context"), self.destination())),
            &[t("Cancel"), t("Pull")],
            cx,
        );
        let generation = self.generation;
        cx.spawn(async move |view, cx| {
            if answer.await == Ok(1) {
                let _ = view.update(cx, |view, cx| {
                    if view.generation == generation && view.open {
                        view.start_pull(reference, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn start_pull(&mut self, reference: String, cx: &mut Context<Self>) {
        let (Some(docker), Some(context)) = (self.docker.clone(), self.context.clone()) else {
            return;
        };
        if self.pull.is_some() {
            return;
        }
        self.notice = None;
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        let progress = Arc::new(Mutex::new(String::new()));
        let shared = progress.clone();
        let ticker = cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                if view.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        self.pull = Some((job, progress, ticker));
        self.pull_status = None;
        let generation = self.generation;
        let name = reference.clone();
        let task = cx.background_spawn(async move {
            let _finished = finished;
            docker.pull(&context.endpoint, &reference, &cancel, &move |line| {
                *shared.lock().unwrap() = line;
            })
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if view.generation != generation {
                    return;
                }
                view.pull = None;
                view.pull_status = Some(match result {
                    Ok(()) => tf("Pulled {0}.", &[&name]),
                    Err(docker::Error::Cancelled) => tf("Pull of {0} cancelled.", &[&name]),
                    Err(error) => format!("{name}: {}", describe(&error)),
                });
                view.refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
