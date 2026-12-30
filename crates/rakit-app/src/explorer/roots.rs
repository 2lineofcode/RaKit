use super::*;

impl Explorer {
    pub(crate) fn restore_tree(&mut self, state: Option<crate::workspace::state::Explorer>) {
        self.restore_tree = state;
    }

    pub(crate) fn saved_tree(&self) -> Option<crate::workspace::state::Explorer> {
        if let Some(pending) = &self.restore_tree {
            return Some(pending.clone());
        }
        let root = self.root.as_ref().filter(|_| !self.ssh_context)?;
        let mut expanded: Vec<_> = self.expanded.iter().cloned().collect();
        expanded.sort();
        expanded.truncate(32);
        Some(crate::workspace::state::Explorer {
            root: root.clone(),
            expanded,
            selected: self
                .selected
                .as_ref()
                .map(|entry| entry.path.clone())
                .or_else(|| self.restore_selection.clone()),
        })
    }

    pub fn set_root(&mut self, root: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.preview
            .update(cx, |preview, cx| preview.set_local_context(cx));
        if !self.ssh_context && self.root == root {
            return;
        }
        self.ssh_context = false;
        self.remote = None;
        self.reset_root(root, window, cx);
    }

    pub fn set_remote_root(
        &mut self,
        target: Option<RemoteTarget>,
        saved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ssh_saved = saved;
        if self.ssh_context && self.remote == target {
            return;
        }
        let root = target.as_ref().map(|target| target.cwd().to_owned());
        let same_directory = self
            .remote
            .as_ref()
            .zip(target.as_ref())
            .is_some_and(|(old, new)| old.same_directory(new));
        self.ssh_context = true;
        self.remote = target;
        if same_directory {
            self.renew_scope();
            self.expanded
                .retain(|path| self.listings.contains_key(path));
            if let Some(remote) = self.remote.clone() {
                self.preview
                    .update(cx, |preview, cx| preview.update_remote(remote, window, cx));
            }
            self.reload_keeping(window, cx);
            cx.notify();
            return;
        }
        self.preview.update(cx, |preview, cx| {
            if let Some(target) = self
                .remote
                .clone()
                .filter(|target| preview.matches_remote(target, cx))
            {
                preview.update_remote(target, window, cx);
            } else {
                preview.clear_scope(cx);
            }
        });
        self.reset_root(root, window, cx);
    }

    // Uploads belong to the pane and keep running across directory changes.
    fn renew_scope(&mut self) {
        self.scope.store(true, Ordering::Release);
        self.scope = Arc::default();
        self.stop.store(true, Ordering::Release);
        for (stop, _) in self.measuring.take().into_iter().chain(self.seeking.take()) {
            stop.store(true, Ordering::Release);
        }
        self.menu = None;
        self.loading = false;
    }

    fn reset_root(&mut self, root: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.renew_scope();
        self.root = root.clone();
        self.folder = root.clone();
        self.listings.clear();
        self.expanded.clear();
        self.restore_selection = None;
        self.marks.clear();
        self.selected = None;
        self.size = None;
        self.unread = None;
        self.fold = None;
        self.naming = None;
        self.renaming = None;
        self.finding = false;
        self.found = None;
        self.matches = None;
        self.error = None;
        if let Some(path) = root {
            if !self.ssh_context
                && let Some(saved) = self.restore_tree.take().filter(|saved| saved.root == path)
            {
                self.expanded.extend(saved.expanded.into_iter().take(32));
                self.restore_selection = saved.selected;
                self.reload_keeping(window, cx);
            } else {
                self.list(path, window, cx);
                self.refresh_marks(cx);
            }
        }
        cx.notify();
    }
}
