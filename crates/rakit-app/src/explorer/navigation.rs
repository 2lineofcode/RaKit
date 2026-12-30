use super::*;

fn quote(path: &str) -> String {
    format!("'{}'", path.replace('\'', "'\\''"))
}

impl Explorer {
    /// Select a row and measure what it holds.
    pub(super) fn select(&mut self, entry: Entry, cx: &mut Context<Self>) {
        if let Some((stop, _)) = self.measuring.take() {
            stop.store(true, Ordering::Release);
        }
        self.size = None;
        if let Some(root) = self.root.clone().filter(|_| !entry.symlink) {
            let remote = self.remote.clone();
            let path = entry.path.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let cancelled = stop.clone();
            let scope = self.scope.clone();
            let task = cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
                if cancelled.load(Ordering::Acquire) {
                    return;
                }
                let flag = cancelled.clone();
                let size = cx
                    .background_spawn(async move {
                        match remote {
                            Some(remote) => remote.size(&path, &flag),
                            None => explorer::size(&root, &path, &flag),
                        }
                        .ok()
                    })
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if scope.load(Ordering::Acquire) || cancelled.load(Ordering::Acquire) {
                        return;
                    }
                    this.size = size;
                    cx.notify();
                });
            });
            self.measuring = Some((stop, task));
        }
        self.selected = Some(entry);
        cx.notify();
    }

    pub fn toggle_hidden(&mut self, cx: &mut Context<Self>) {
        self.hidden = !self.hidden;
        // Remembered where the profile may be written.
        cx.global_mut::<Prefs>().settings.explorer_show_hidden = self.hidden;
        crate::prefs::remember("/terminal/explorerShowHidden", self.hidden.into(), cx);
        cx.notify();
    }

    pub(super) fn toggle_folder(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ssh_context && self.loading {
            return;
        }
        if self.expanded.remove(&path) {
            self.unread = None;
            self.slide(path, false, cx);
        } else {
            self.expanded.insert(path.clone());
            if self.listings.contains_key(&path) {
                self.slide(path.clone(), true, cx);
            } else {
                self.unread = Some(path.clone());
            }
            self.list(path, window, cx);
        }
        cx.notify();
    }

    pub(super) fn slide(&mut self, path: String, open: bool, cx: &mut Context<Self>) {
        self.folds += 1;
        let done = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FOLD).await;
            let _ = this.update(cx, |this, cx| {
                this.fold = None;
                cx.notify();
            });
        });
        self.fold = Some(Fold {
            path,
            open,
            turn: self.folds,
            _done: done,
        });
        cx.notify();
    }

    pub(crate) fn select_file(&mut self, path: &str, cx: &mut Context<Self>) {
        // The row on show is the selected one, with its size in the footer.
        let entry = self
            .listings
            .values()
            .flat_map(|directory| &directory.entries)
            .find(|entry| entry.path == path)
            .cloned();
        if let Some(entry) = entry {
            self.select(entry, cx);
        }
    }

    pub fn open_file(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.select_file(&path, cx);
        let remote = self.remote.clone();
        self.preview.update(cx, |preview, cx| {
            if let Some(remote) = remote {
                preview.open_remote(remote, path, window, cx);
            } else if !self.ssh_context {
                preview.open(root, path, window, cx);
            }
        });
    }

    pub(super) fn insert_path(&mut self, cx: &mut Context<Self>) {
        if let Some(entry) = &self.selected {
            cx.emit(Event::Insert(quote(&entry.path), self.remote.clone()));
        }
    }
}
