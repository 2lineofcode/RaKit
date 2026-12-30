use super::*;

impl FilePreview {
    pub(crate) fn saved_view(&self) -> Option<crate::workspace::state::Preview> {
        let open = self.open.as_ref()?;
        let Source::Local(root) = &open.source else {
            return None;
        };
        Some(crate::workspace::state::Preview {
            dock: Default::default(),
            peers: Vec::new(),
            files: self
                .tabs
                .iter()
                .filter_map(|tab| {
                    let Source::Local(root) = &tab.source else {
                        return None;
                    };
                    Some((root.clone(), tab.path.clone(), tab.rendered))
                })
                .collect(),
            root: root.clone(),
            path: open.path.clone(),
            hidden: false,
            expanded: self.expanded,
            rendered: self.rendered,
            actual_size: self.actual_size,
            share: self.share,
        })
    }

    pub(crate) fn restore_view(
        &mut self,
        saved: crate::workspace::state::Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for (root, path, rendered) in &saved.files {
            self.tabs.push(FileTab {
                source: Source::Local(root.clone()),
                path: path.clone(),
                key: path.clone(),
                editor: None,
                save_error: None,
                rendered: *rendered,
            });
        }
        let focus = window.focused(cx);
        self.open(saved.root, saved.path, window, cx);
        self.restoring = true;
        self.rendered = saved.rendered;
        self.actual_size = saved.actual_size;
        self.expanded = saved.expanded;
        self.share = saved.share.clamp(SHARES.0, SHARES.1);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
    }

    pub(super) fn stash(&mut self, cx: &App) {
        if let Some(open) = &self.open
            && let Some(text) = self.text(cx)
        {
            let key = open.source.key(&open.path);
            // Undo during a write can leave the editor equal to the old disk version.
            if text != open.original || self.saving.contains(&key) {
                self.drafts.insert(key, (open.original.clone(), text));
            }
        }
    }

    pub(super) fn begin_tab(&mut self, source: Source, path: String, cx: &mut Context<Self>) {
        self.stash(cx);
        if let Some(open) = &self.open
            && let Some(editor) = self.editor.take()
        {
            let previous = open.source.key(&open.path);
            if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.key == previous) {
                tab.editor = Some(editor);
                tab.rendered = self.rendered;
            }
        }
        self.release_picture(cx);
        self.cancel_remote_read();
        self.request += 1;
        let key = source.key(&path);
        let index = self
            .tabs
            .iter()
            .position(|tab| tab.key == key)
            .unwrap_or(self.tabs.len());
        if index == self.tabs.len() {
            self.tabs.push(FileTab {
                source: source.clone(),
                path: path.clone(),
                key,
                editor: None,
                save_error: None,
                rendered: true,
            });
        } else {
            self.tabs[index].source = source.clone();
        }
        self.tab_scroll.scroll_to_item(index);
        self.editor_watch = None;
        self.editor = None;
        self.error = None;
        self.actual_size = false;
        self.open = Some(Open {
            source,
            path,
            original: String::new(),
            editable: false,
            image: false,
            picture: None,
            markdown: false,
            _watch: Task::ready(()),
        });
    }

    // A read racing our own write could return the old contents after the save completes.
    pub(super) fn resume_saving_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = &self.open else { return false };
        let key = open.source.key(&open.path);
        if !self.saving.contains(&key) {
            return false;
        }
        let Some((base, _)) = self.drafts.get(&key) else {
            return false;
        };
        self.show(
            open.source.clone(),
            open.path.clone(),
            explorer::Preview {
                text: base.clone(),
                truncated: false,
            },
            window,
            cx,
        );
        true
    }

    pub(super) fn tab_at(&self, point: Point<Pixels>) -> Option<String> {
        self.tabs.iter().enumerate().find_map(|(i, tab)| {
            let bounds = self.tab_scroll.bounds_for_item(i)? + self.tab_scroll.offset();
            bounds.contains(&point).then(|| tab.key.clone())
        })
    }

    pub(super) fn move_tab(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        let position = |key: &str| self.tabs.iter().position(|tab| tab.key == key);
        if let (Some(from), Some(to)) = (position(from), position(to))
            && from != to
        {
            let tab = self.tabs.remove(from);
            self.tabs.insert(to, tab);
            self.tab_scroll.scroll_to_item(to);
            cx.notify();
        }
    }

    pub(super) fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let (source, path) = (tab.source.clone(), tab.path.clone());
        cx.emit(Event::TabSelected(path.clone()));
        match source {
            Source::Local(root) => self.open(root, path, window, cx),
            Source::Remote(remote) => self.open_remote(remote, path, window, cx),
        }
    }

    /// Close, asking first when edits would be lost.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        self.request_close(open.source.key(&open.path), open.path.clone(), window, cx);
    }

    pub(super) fn request_close(
        &mut self,
        key: String,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving.contains(&key) {
            return;
        }
        let active = self
            .open
            .as_ref()
            .is_some_and(|open| open.source.key(&open.path) == key);
        if !(active && self.dirty(cx)) && !self.drafts.contains_key(&key) {
            return self.close_tab(&key, window, cx);
        }
        let answer = crate::ui::confirm_destructive(
            window,
            t("Discard changes?"),
            &path,
            t("Discard changes"),
            cx,
        );
        let request = self.request;
        cx.spawn_in(window, async move |this, cx| {
            if answer.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.request == request {
                        this.drafts.remove(&key);
                        this.close_tab(&key, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn close_tab(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.tabs.iter().position(|tab| tab.key == key).unwrap_or(0);
        self.tabs.retain(|tab| tab.key != key);
        if self
            .open
            .as_ref()
            .is_none_or(|open| open.source.key(&open.path) != key)
        {
            cx.notify();
            return;
        }
        let expanded = self.expanded;
        self.discard(cx);
        if !self.tabs.is_empty() {
            self.expanded = expanded;
            self.select_tab(index.min(self.tabs.len() - 1), window, cx);
        }
    }

    /// Forget a file that was renamed or moved to the Trash, unless it has edits.
    pub fn has_edits_under(&self, remote: Option<&RemoteTarget>, under: &str, cx: &App) -> bool {
        let key = remote.map_or_else(|| under.into(), |remote| remote.draft_key(under));
        let matches = |path: &str| Path::new(path).starts_with(&key);
        self.open
            .as_ref()
            .is_some_and(|open| matches(&open.source.key(&open.path)) && self.dirty(cx))
            || self
                .drafts
                .keys()
                .chain(self.saving.iter())
                .any(|path| matches(path))
    }

    pub fn forget(
        &mut self,
        remote: Option<&RemoteTarget>,
        under: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = remote.map_or_else(|| under.into(), |remote| remote.draft_key(under));
        self.tabs
            .retain(|tab| !Path::new(&tab.key).starts_with(&key));
        cx.notify();
        if let Some(open) = &self.open {
            let active = open.source.key(&open.path);
            if Path::new(&active).starts_with(&key) {
                self.close_tab(&active, window, cx);
            }
        }
        self.drafts
            .retain(|path, _| !Path::new(path).starts_with(&key));
    }

    pub(super) fn discard(&mut self, cx: &mut Context<Self>) {
        self.restoring = false;
        self.release_picture(cx);
        self.cancel_remote_read();
        self.request += 1;
        self.open = None;
        self.editor_watch = None;
        self.editor = None;
        self.expanded = false;
        self.error = None;
        cx.notify();
    }
}
