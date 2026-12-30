use super::*;

impl GitPanel {
    /// Run a read against the active pane.
    pub(super) fn read<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(git::Repository<'_>, &AtomicBool) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let target = self.target.clone();
        self.request(
            cx,
            move |stop| {
                work(
                    target
                        .repository()
                        .ok_or("Waiting for the shell directory.")?,
                    stop,
                )
            },
            done,
        );
    }

    /// Run a read off the main thread; a newer one cancels it.
    pub(super) fn request<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&AtomicBool) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.stop.store(true, Ordering::Release);
        self.stop = Arc::default();
        let stop = self.stop.clone();
        if self.target.cwd().is_none() {
            self.loading = false;
            self.error = None;
            cx.notify();
            return;
        }
        self.loading = true;
        self.error = None;
        let flag = stop.clone();
        let job = cx.background_spawn(async move { work(&flag) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |panel, cx| {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                if let SessionTarget::Remote(Some(remote)) = &panel.target
                    && !remote.is_current()
                {
                    return;
                }
                panel.loading = false;
                match result {
                    Ok(value) => done(panel, value, cx),
                    Err(error) => panel.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Run one change to the repository at a time, then reload.
    pub(super) fn write(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(git::Repository<'_>, &AtomicBool) -> Result<(), String> + Send + 'static,
    ) {
        self.write_then(cx, work, |_, _, _| {});
    }

    pub(super) fn write_then<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(git::Repository<'_>, &AtomicBool) -> Result<T, String> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let target = self.target.clone();
        if self.busy || target.repository().is_none() {
            return;
        }
        self.cancel_commit_ai();
        self.busy = true;
        self.error = None;
        self.notice = None;
        let stop = self.write_stop.clone();
        let flag = stop.clone();
        let job = cx.background_spawn(async move {
            work(
                target
                    .repository()
                    .ok_or("Waiting for the shell directory.")?,
                &flag,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |panel, cx| {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                panel.busy = false;
                if result.is_ok()
                    || result.as_ref().is_err_and(|notice| {
                        notice.starts_with("Operation completed")
                            || notice.starts_with("The operation completed,")
                    })
                {
                    if matches!(panel.ask, Some((Ask::Commit(..) | Ask::Worktrees(_), _))) {
                        let focus = if matches!(panel.ask, Some((Ask::Worktrees(_), _))) {
                            panel.focus.clone()
                        } else {
                            panel.commits_focus.clone()
                        };
                        panel.ask = None;
                        let _ = panel
                            .window
                            .update(cx, |_, window, cx| focus.focus(window, cx));
                    }
                    panel.stash_retry = None;
                    panel.commit_selection = Default::default();
                    panel.branch_selection = Default::default();
                    panel.tip = None;
                    panel.tip_history = None;
                }
                panel.close_detail();
                panel.refresh(cx);
                // After the refresh, which clears the previous error.
                match result {
                    Ok(value) => done(panel, value, cx),
                    Err(error) => panel.error = Some(error),
                }
                if panel.offers_stash() {
                    let focus = panel.stash_message.focus_handle(cx);
                    let _ = panel
                        .window
                        .update(cx, |_, window, cx| focus.focus(window, cx));
                }
                cx.emit(Event::Updated);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Ask before an action that loses work.
    pub(super) fn confirm(
        &mut self,
        title: &str,
        detail: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        if self.target.repository().is_none() {
            return;
        }
        let target = self.target.clone();
        let stop = self.write_stop.clone();
        let answer = window.prompt(
            PromptLevel::Warning,
            title,
            Some(detail),
            &[t("Cancel"), t("Continue")],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = this.update(cx, |panel, cx| {
                    if !stop.load(Ordering::Acquire) && panel.target == target {
                        then(panel, cx);
                    }
                });
            }
        })
        .detach();
    }
}
