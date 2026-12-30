use super::*;

impl TunnelsView {
    pub(in crate::workspace) fn running_ids(&self) -> Vec<i64> {
        self.rows
            .iter()
            .filter(|row| active(row.status))
            .map(|row| row.tunnel.id)
            .collect()
    }

    pub(in crate::workspace) fn start_project(
        &mut self,
        ids: Vec<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run(
            window,
            cx,
            move |tunnels| {
                let rows = tunnels.snapshot()?;
                for id in ids {
                    if !rows
                        .iter()
                        .any(|row| row.tunnel.id == id && active(row.status))
                    {
                        tunnels.start(id)?;
                    }
                }
                Ok(())
            },
            |view, result, _, _| view.action_error = result.err(),
        );
    }

    pub(super) fn set_running(
        &mut self,
        id: i64,
        start: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run(
            window,
            cx,
            move |tunnels| {
                if start {
                    tunnels.start(id)
                } else {
                    tunnels.stop(id)
                }
            },
            move |view, result, _, _| match result {
                Ok(()) => {
                    if let Some(row) = view.rows.iter_mut().find(|row| row.tunnel.id == id) {
                        row.status = if start {
                            Status::Starting
                        } else {
                            Status::Stopped
                        };
                        row.error = None;
                    }
                }
                Err(error) => view.action_error = Some(error),
            },
        );
    }

    pub(super) fn can_reorder(&self, cx: &App) -> bool {
        self.editable() && self.search.read(cx).value().trim().is_empty() && self.rows.len() > 1
    }

    /// Move `id` to where `target` is now; the list changes once it is saved.
    pub(super) fn reorder(
        &mut self,
        id: i64,
        target: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if id == target || !self.can_reorder(cx) {
            return;
        }
        let mut ids: Vec<i64> = self.rows.iter().map(|row| row.tunnel.id).collect();
        let (Some(from), Some(to)) = (
            ids.iter().position(|other| *other == id),
            ids.iter().position(|other| *other == target),
        ) else {
            return;
        };
        let moved = ids.remove(from);
        ids.insert(to, moved);
        let order = ids.clone();
        self.run(
            window,
            cx,
            move |tunnels| tunnels.reorder(&ids),
            move |view, result, _, _| match result {
                Ok(()) => view
                    .rows
                    .sort_by_key(|row| order.iter().position(|id| *id == row.tunnel.id)),
                Err(error) => view.action_error = Some(error),
            },
        );
    }

    pub(super) fn ask_remove(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editable() || self.dialog_open() {
            return;
        }
        let Some(row) = self
            .rows
            .iter()
            .find(|row| row.tunnel.id == id && !active(row.status))
        else {
            return;
        };
        let tunnel = row.tunnel.clone();
        cx.stop_active_drag(window);
        let answer = crate::ui::confirm_destructive(
            window,
            t("Remove tunnel?"),
            &tunnel.label,
            t("Remove tunnel"),
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            if !answer.await {
                return;
            }
            let _ = view.update_in(cx, |view, window, cx| {
                if !view.editable()
                    || view.dialog_open()
                    || !view
                        .rows
                        .iter()
                        .any(|row| row.tunnel == tunnel && !active(row.status))
                {
                    return;
                }

                view.run(
                    window,
                    cx,
                    move |tunnels| tunnels.remove(id),
                    move |view, result, window, cx| {
                        if let Err(error) = result {
                            view.action_error = Some(error);
                            return;
                        }
                        view.rows.retain(|row| row.tunnel.id != id);
                        if view.focus.contains_focused(window, cx) {
                            view.focus_list(window, cx);
                        }
                    },
                );
            });
        })
        .detach();
    }
}
