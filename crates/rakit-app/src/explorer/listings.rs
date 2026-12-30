use super::*;

impl Explorer {
    /// Read the tree again once a command has finished.
    pub fn refresh_after(&mut self, revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ssh_context && std::mem::replace(&mut self.revision, revision) != revision {
            self.reload_keeping(window, cx);
        }
    }

    pub(super) fn reload_keeping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut open: Vec<_> = self.expanded.iter().cloned().collect();
        // Parents sort before their children, and the root is read first.
        open.sort();
        open.splice(0..0, self.root.clone());
        if self.ssh_context {
            self.list_remote(open, window, cx);
        } else {
            for path in open {
                self.list(path, window, cx);
            }
        }
        self.refresh_marks(cx);
    }

    /// Read several remote folders in one job; one SSH request runs at a time.
    fn list_remote(&mut self, paths: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(remote) = self.remote.clone() else {
            return;
        };
        if self.loading || paths.is_empty() {
            return;
        }
        self.loading = true;
        self.error = None;
        let scope = self.scope.clone();
        let stop = scope.clone();
        let source = remote.clone();
        let job = cx.background_spawn(async move {
            paths
                .into_iter()
                .map(|path| {
                    let listed = remote.list(&path, &stop);
                    (path, listed)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let listed = job.await;
            let _ = this.update_in(cx, |this, _, cx| {
                if scope.load(Ordering::Acquire) {
                    return;
                }
                this.loading = false;
                // A newer prompt reloads again; keep what is shown until then.
                if !source.is_current() {
                    this.expanded
                        .retain(|path| this.listings.contains_key(path));
                    cx.notify();
                    return;
                }
                for (path, listed) in listed {
                    this.listed(path, listed, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn listed(&mut self, path: String, listed: Result<Directory, String>, cx: &mut Context<Self>) {
        match listed {
            Ok(directory) => {
                // A file opened before its folder was read is selected now.
                let shown = self
                    .restore_selection
                    .clone()
                    .or_else(|| self.preview.read(cx).path(cx));
                let entry = shown.filter(|_| self.selected.is_none()).and_then(|shown| {
                    directory
                        .entries
                        .iter()
                        .find(|entry| entry.path == shown)
                        .cloned()
                });
                self.listings.insert(path, directory);
                if let Some(entry) = entry {
                    self.restore_selection = None;
                    self.select(entry, cx);
                }
            }
            Err(error) => {
                if self.ssh_context {
                    // A removed or renamed folder closes without a message.
                    if self.expanded.remove(&path) {
                        self.listings.remove(&path);
                    } else {
                        self.error = Some(error);
                    }
                } else {
                    self.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn list(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let (base, target) = (root.clone(), path.clone());
        let remote = self.remote.clone();
        let ssh_context = self.ssh_context;
        if ssh_context {
            if self.loading || remote.is_none() {
                return;
            }
            self.loading = true;
            self.error = None;
        }
        let scope = self.scope.clone();
        let stop = scope.clone();
        let source = remote.clone();
        let job = cx.background_spawn(async move {
            if let Some(remote) = remote {
                remote.list(&target, &stop)
            } else {
                debug_assert!(!ssh_context);
                explorer::list(&base, &target)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let listed = job.await;
            let _ = this.update_in(cx, |this, _, cx| {
                if scope.load(Ordering::Acquire) {
                    return;
                }
                if ssh_context {
                    this.loading = false;
                    if source.as_ref().is_some_and(|source| !source.is_current()) {
                        this.expanded.remove(&path);
                        cx.notify();
                        return;
                    }
                }
                // A single remote folder is one the user just opened.
                if ssh_context && listed.is_err() {
                    this.expanded.remove(&path);
                    this.error = listed.err();
                    cx.notify();
                    return;
                }
                let unread = this.unread.as_deref() == Some(path.as_str());
                this.listed(path.clone(), listed, cx);
                if unread {
                    this.unread = None;
                    this.slide(path, true, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = None;
        self.reload_keeping(window, cx);
    }
}
