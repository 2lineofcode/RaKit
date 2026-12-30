use super::*;

impl TraceroutePane {
    fn io<R: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(DataDir) -> Result<R, String> + Send + 'static,
        done: impl FnOnce(&mut Self, R) + 'static,
    ) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let data = self.data.clone();
        let job = cx.background_spawn(async move { work(data) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |pane, cx| {
                pane.busy = false;
                match result {
                    Ok(result) => done(pane, result),
                    Err(error) => pane.error = Some(error),
                }
                if pane.page == Page::History && pane.history_dirty {
                    pane.load_history(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Settings can delete saved traces while this pane is alive.
    pub(super) fn load_history(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            self.history_dirty = false;
            self.io(
                cx,
                |data| traceroute::history(&data),
                |pane, history| pane.history = history,
            );
        }
    }

    pub(super) fn delete(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        self.io(
            cx,
            move |data| traceroute::remove_history(&data, id),
            move |pane, ()| {
                match id {
                    Some(id) => pane.history.retain(|entry| entry.id != id),
                    None => pane.history.clear(),
                }
                pane.deleting = None;
                if matches!(pane.page, Page::Saved(_)) {
                    pane.page = Page::History;
                }
            },
        );
    }
}
