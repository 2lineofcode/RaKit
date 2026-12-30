use super::*;

impl SftpView {
    /// Recompute the visible rows after entries or view options change.
    pub(super) fn arrange(&mut self, index: usize, cx: &mut Context<Self>) {
        let panel = &mut self.panels[index];
        let query = panel.query.read(cx).value();
        panel.rows = Rc::new(panel.directory.as_ref().map_or_else(Vec::new, |directory| {
            model::sorted(
                &directory.entries,
                &query,
                panel.sort,
                panel.descending,
                panel.hidden,
            )
        }));
        if !panel.hidden {
            panel.selected.retain(|name| !name.starts_with('.'));
            if panel.anchor.as_ref().is_some_and(|n| n.starts_with('.')) {
                panel.anchor = None;
            }
        }
        if let Some(cursor) = &panel.cursor
            && !panel.names().contains(&cursor.as_str())
        {
            panel.cursor = None;
        }
        self.gesture_revision += 1;
        cx.notify();
    }

    pub(super) fn set_directory(
        &mut self,
        index: usize,
        directory: Option<Directory>,
        cx: &mut Context<Self>,
    ) {
        if index == LEFT
            && let Some(local) = directory.as_ref().filter(|dir| !dir.remote)
        {
            self.saved_local = Some(PathBuf::from(&local.path));
        }
        let panel = &mut self.panels[index];
        let old = panel.directory.as_ref().map(|d| (&d.token, &d.path));
        let new = directory.as_ref().map(|d| (&d.token, &d.path));
        if old.map(|d| d.0) != new.map(|d| d.0) {
            panel.back.clear();
            panel.forward.clear();
        }
        let moved = old != new;
        panel.directory = directory.map(Rc::new);
        if moved {
            panel.selected.clear();
            panel.anchor = None;
            panel.cursor = None;
            panel.scroll.scroll_to_item(0, ScrollStrategy::Top);
        } else if let Some(directory) = &panel.directory {
            let names: HashSet<&str> = directory.entries.iter().map(|e| e.name.as_str()).collect();
            panel.selected.retain(|name| names.contains(name.as_str()));
        }
        self.arrange(index, cx);
        if moved {
            let panel = &self.panels[index];
            let depth = panel
                .directory
                .as_ref()
                .map_or(0, |d| d.path.split('/').filter(|p| !p.is_empty()).count());
            panel.path_scroll.scroll_to_item(depth);
        }
    }

    /// List `path`; `travel` is `Some(true)` for Back and `Some(false)` for Forward.
    fn load(
        &mut self,
        index: usize,
        path: String,
        history: bool,
        travel: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let panel = &mut self.panels[index];
        let Some(directory) = panel.directory.clone() else {
            return;
        };
        if panel.loading {
            return;
        }
        panel.epoch += 1;
        panel.loading = true;
        let epoch = panel.epoch;
        self.gesture_revision += 1;
        let side = Self::side(index, directory.remote);
        let token = directory.token.clone();
        let from = directory.path.clone();
        let task = cx.background_spawn(async move { service.list(side, &token, &path) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if view.panels[index].epoch != epoch {
                    return;
                }
                view.panels[index].loading = false;
                match result {
                    Ok(directory) => {
                        view.set_directory(index, Some(directory), cx);
                        let panel = &mut view.panels[index];
                        match travel {
                            Some(true) => {
                                panel.back.pop();
                                panel.forward.push(from);
                            }
                            Some(false) => {
                                panel.forward.pop();
                                panel.back.push(from);
                            }
                            None if history => {
                                panel.back.push(from);
                                panel.forward.clear();
                                if panel.back.len() > 100 {
                                    panel.back.remove(0);
                                }
                            }
                            None => {}
                        }
                    }
                    Err(error) => view.error = Some(error),
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn navigate(&mut self, index: usize, path: String, cx: &mut Context<Self>) {
        let same = self.panels[index]
            .directory
            .as_ref()
            .is_some_and(|d| d.path == path);
        if !same && !self.panel_busy(index) {
            self.load(index, path, true, None, cx);
        }
    }

    pub(super) fn travel(&mut self, index: usize, back: bool, cx: &mut Context<Self>) {
        let panel = &self.panels[index];
        let stack = if back { &panel.back } else { &panel.forward };
        if let Some(path) = stack.last().cloned()
            && !self.panel_busy(index)
        {
            self.load(index, path, true, Some(back), cx);
        }
    }

    pub(super) fn refresh(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(path) = self.panels[index]
            .directory
            .as_ref()
            .map(|d| d.path.clone())
        {
            self.load(index, path, false, None, cx);
        }
    }

    pub(super) fn flush_refresh(&mut self, cx: &mut Context<Self>) {
        if self.visible
            && self.window_visible
            && self.refresh_pending
            && !self.busy
            && !self.connecting
            && self.panels.iter().all(|panel| !panel.loading)
        {
            self.refresh_pending = false;
            self.refresh(LEFT, cx);
            self.refresh(RIGHT, cx);
        }
    }
}
