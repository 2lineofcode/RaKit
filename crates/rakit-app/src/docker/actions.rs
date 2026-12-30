use super::*;

impl DockerView {
    /// Asks first when the change destroys something or leaves this computer.
    pub(super) fn request(
        &mut self,
        action: Action,
        title: String,
        verb: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.context.is_none() {
            return;
        }
        let requires_confirmation = matches!(
            action,
            Action::Container(Verb::Remove, _)
                | Action::RemoveImages(_)
                | Action::RunImage(_)
                | Action::RemoveVolumes(_)
                | Action::RemoveNetworks(_)
                | Action::Compose(..)
        );
        if !requires_confirmation && !self.remote() {
            self.perform(action, title, cx);
            return;
        }
        let mut detail = format!("{}: {}", t("Docker context"), self.destination());
        match &action {
            Action::Compose(_, project, _) => {
                detail.push_str(&format!("\n{}", project.directory));
                for file in &project.files {
                    detail.push_str(&format!("\n{file}"));
                }
            }
            Action::RemoveImages(references) => {
                for reference in references.iter().take(20) {
                    detail.push_str(&format!("\n{reference}"));
                }
            }
            Action::RunImage(_) => {
                detail.push_str(&format!(
                    "\n{}",
                    t("Starts a container with no ports, volumes or variables set.")
                ));
            }
            Action::RemoveVolumes(names) => {
                for name in names.iter().take(20) {
                    detail.push_str(&format!("\n{name}"));
                }
                detail.push_str(&format!("\n{}", t("The data in this volume is deleted.")));
            }
            _ => {}
        }
        let destructive_label = match &action {
            Action::Container(Verb::Stop, _) => Some("Stop Container"),
            Action::Container(Verb::Restart, _) => Some("Restart Container"),
            Action::Container(Verb::Remove, _) => Some("Remove Container"),
            Action::Compose(ComposeVerb::Stop, ..) => Some("Stop Compose Project"),
            Action::Compose(ComposeVerb::Restart, ..) => Some("Restart Compose Project"),
            Action::RemoveImages(ids) => Some(if ids.len() == 1 {
                "Remove Image"
            } else {
                "Remove Images"
            }),
            Action::RemoveVolumes(ids) => Some(if ids.len() == 1 {
                "Remove Volume"
            } else {
                "Remove Volumes"
            }),
            Action::RemoveNetworks(ids) => Some(if ids.len() == 1 {
                "Remove Network"
            } else {
                "Remove Networks"
            }),
            _ => None,
        };
        let answer = if let Some(label) = destructive_label {
            crate::ui::confirm_destructive(window, &title, &detail, t(label), cx)
        } else {
            let answer = window.prompt(
                PromptLevel::Warning,
                &title,
                Some(&detail),
                &[t("Cancel"), t(verb)],
                cx,
            );
            cx.spawn(async move |_, _| answer.await == Ok(1))
        };
        let generation = self.generation;
        cx.spawn(async move |view, cx| {
            if !answer.await {
                return;
            }
            let _ = view.update(cx, |view, cx| {
                // The answer is only good for the context it was asked about.
                if view.generation == generation && view.open {
                    view.perform(action, title, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn perform(&mut self, action: Action, title: String, cx: &mut Context<Self>) {
        let (Some(docker), Some(context)) = (self.docker.clone(), self.context.clone()) else {
            return;
        };
        if self.busy() {
            return;
        }
        self.notice = None;
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.action = Some((job, title.clone()));
        let generation = self.generation;
        let task = cx.background_spawn(async move {
            let _finished = finished;
            docker.act(&context.endpoint, &action, &cancel)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if view.generation != generation {
                    return;
                }
                view.action = None;
                if let Err(error) = result {
                    // The title was also the question asked before.
                    let title = title.trim_end_matches('?');
                    view.notice = Some(format!("{title}: {}", describe(&error)));
                }
                view.refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn inspect(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let Some(docker) = self.docker.clone() else {
            return;
        };
        let (job, finished) = ScanJob::new(());
        let cancel = job.cancel.clone();
        self.inspecting = Some(job);
        let reads = self.reads;
        let task = cx.background_spawn({
            let cancel = cancel.clone();
            async move {
                let _finished = finished;
                docker.inspect(&id, &cancel)
            }
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                // Leaving the tab drops the job, and with it the answer.
                if view.reads != reads || !view.active || cancel.load(Ordering::Acquire) {
                    return;
                }
                view.inspecting = None;
                match result {
                    Ok(text) => {
                        view.overlay = Overlay::Inspect(Inspect {
                            scroll: UniformListScrollHandle::new(),
                            title: name,
                            lines: Arc::new(
                                text.lines().map(|line| line.to_owned().into()).collect(),
                            ),
                        });
                    }
                    Err(error) => view.notice = Some(describe(&error)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_shell(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        let Some(docker) = &self.docker else {
            return;
        };
        if !docker::valid_id(id) {
            return;
        }
        // The script is fixed and runs inside the container; no input reaches it.
        let args = docker.argv(&[
            "exec",
            "--interactive",
            "--tty",
            id,
            "sh",
            "-c",
            "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi",
        ]);
        cx.emit(OpenShell {
            program: docker.program().to_owned(),
            args,
            title: format!("{name} · {}", self.context_name()),
        });
    }
}
