use super::*;

impl Workspace {
    pub(super) fn toggle_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.git = match self.git.clone() {
            // The dialog leaves by itself and then reports that it closed.
            Some(panel) if !panel.read(cx).is_closing() => {
                panel.update(cx, |panel, cx| panel.close(cx));
                return;
            }
            Some(_) => None,
            None => {
                let panel = cx.new(|cx| GitPanel::new(window, cx));
                let review = self.git_review.clone();
                panel.update(cx, |panel, _| {
                    panel.review = review;
                    if let Some(saved) = &self.ui_state.git {
                        panel.restore_view(saved);
                    }
                });
                cx.observe(&panel, |workspace, _, cx| workspace.persist_ui(cx))
                    .detach();
                cx.subscribe_in(&panel, window, Self::git_event).detach();
                Some(panel)
            }
        };
        self.sync_git(cx);
        cx.notify();
    }

    fn git_event(
        &mut self,
        panel: &Entity<GitPanel>,
        event: &crate::git::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            crate::git::Event::SendToAgent { host, text, review } => {
                match self.send_to_agent(host, text, window, cx) {
                    Ok(()) => {
                        if *review {
                            panel.update(cx, |panel, _| panel.review_sent());
                        }
                        // An unsaved conflict result keeps the dialog.
                        if !panel.read(cx).has_unsaved_resolution() {
                            self.git = None;
                        }
                        cx.notify();
                    }
                    Err(error) => {
                        panel.update(cx, |panel, cx| panel.send_failed(error, cx));
                    }
                }
            }
            crate::git::Event::RemoveWorktree(row) => {
                let panes = self
                    .views
                    .values()
                    .filter_map(|view| {
                        let shell = view.pane.read(cx).shell_context();
                        shell.cwd.or(shell.local_cwd)
                    })
                    .collect();
                panel.update(cx, |panel, cx| {
                    panel.remove_worktree(row.clone(), panes, cx)
                });
            }
            crate::git::Event::Worktree(path, agent) => {
                if let Some(id) = self.spawn_pane(Some(path.clone()), window, cx) {
                    self.views[&id].pane.update(cx, |pane, cx| {
                        pane.worktree_agent = agent.clone().map(|agent| (path.clone(), agent));
                        cx.notify();
                    });
                    if !panel.read(cx).has_unsaved_resolution() {
                        self.git = None;
                    }
                    self.show_new_tab(id, None, window, cx);
                } else {
                    let message = if agent.is_some() {
                        t("Worktree created. No tab available. See git worktree list.")
                    } else {
                        t("No tab available.")
                    };
                    panel.update(cx, |panel, cx| panel.send_failed(message, cx));
                }
            }
            crate::git::Event::Close => {
                self.git = None;
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    self.focus(tab.active, window, cx);
                }
                cx.notify();
            }
            crate::git::Event::Updated => {
                self.explorer
                    .update(cx, |explorer, cx| explorer.refresh_marks(cx));
                if let Some(pane) = self
                    .tabs
                    .get(self.active_tab)
                    .and_then(|tab| self.views.get(&tab.active))
                    .map(|view| &view.pane)
                {
                    pane.update(cx, |pane, cx| {
                        pane.refresh_git(pane.shell_context().cwd, cx)
                    });
                }
            }
        }
    }

    fn sync_git(&self, cx: &mut Context<Self>) {
        let Some(panel) = &self.git else {
            return;
        };
        let pane = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| self.views.get(&tab.active))
            .map(|view| view.pane.read(cx));
        if let Some(pane) = pane.filter(|pane| pane.in_ssh()) {
            let target = pane.remote_tools();
            panel.update(cx, |panel, cx| panel.set_remote_target(target, cx));
            return;
        }
        let target = pane.and_then(|pane| {
            let shell = pane.shell_context();
            Some((shell.cwd?, shell.prompt_revision))
        });
        panel.update(cx, |panel, cx| panel.set_target(target, cx));
    }

    pub(super) fn sync_explorer(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_git(cx);
        let view = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| self.views.get(&tab.active));
        self.explorer.update(cx, |explorer, cx| {
            explorer.timeline_pane = view.map(|view| view.pane.clone());
            if let Some(view) = view.filter(|view| view.preview != explorer.preview) {
                explorer
                    .preview
                    .update(cx, |preview, cx| preview.set_active(false, cx));
                explorer.preview = view.preview.clone();
                explorer
                    .preview
                    .update(cx, |preview, cx| preview.set_active(true, cx));
            }
            if explorer.timeline {
                cx.notify();
            }
        });
        let pane = view.map(|view| view.pane.read(cx));
        let show =
            self.explorer_visible || self.explorer.read(cx).preview.read(cx).path(cx).is_some();
        if let Some(pane) = pane.filter(|pane| pane.in_ssh()) {
            let target = if show { pane.remote_tools() } else { None };
            let saved = view.is_some_and(|view| view.ssh.is_some());
            self.explorer.update(cx, |explorer, cx| {
                explorer.set_remote_root(target, saved, window, cx)
            });
            return;
        }
        let (path, revision) = if show {
            pane.map(|pane| {
                let shell = pane.shell_context();
                (shell.cwd, shell.prompt_revision)
            })
            .unwrap_or_default()
        } else {
            (None, 0)
        };
        self.explorer.update(cx, |explorer, cx| {
            explorer.set_root(path, window, cx);
            if self.explorer_visible {
                explorer.refresh_after(revision, window, cx);
            }
        });
    }

    pub(super) fn show_timeline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_zen(window, cx);
        self.explorer_visible = true;
        self.explorer.update(cx, |explorer, cx| {
            explorer.timeline = true;
            cx.notify();
        });
        self.sync_explorer(window, cx);
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.views[&tab.active].pane.update(cx, |pane, cx| {
                pane.block_command(BlockCommand::Timeline, window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn toggle_explorer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Zen Mode hides the panel, so asking for it leaves and shows it.
        let hidden = self.zen.is_some();
        self.leave_zen(window, cx);
        self.explorer_visible = hidden || !self.explorer_visible;
        self.sync_explorer(window, cx);
        if !self.explorer_visible {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_maximize(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab)
            && tab.layout.panes().len() > 1
        {
            tab.maximized = !tab.maximized;
            cx.notify();
        }
    }

    pub(super) fn show_explorer(
        &mut self,
        searching: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.explorer_visible || self.zen.is_some() {
            self.toggle_explorer(window, cx);
        }
        self.explorer.update(cx, |explorer, cx| {
            explorer.show_search(searching, window, cx)
        });
    }

    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let aspect = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| self.views.get(&tab.active))
            .and_then(|view| view.pane.read(cx).background_aspect());
        let panel = cx.new(|cx| SettingsPanel::new(window, aspect, cx));
        if let Some(saved) = &self.ui_state.settings {
            panel.update(cx, |panel, cx| {
                panel.show(&saved.destination, &saved.tab, None, cx)
            });
        }
        cx.observe(&panel, |workspace, _, cx| workspace.persist_ui(cx))
            .detach();
        let events = cx.subscribe_in(&panel, window, |this, _, event, window, cx| match event {
            settings::Event::CheckUpdates => this.check_updates(true, window, cx),
            settings::Event::Changed => this.apply_settings(window, cx),
            settings::Event::Close => {
                this.settings = None;
                if let Some(tab) = this.tabs.get(this.active_tab) {
                    this.focus(tab.active, window, cx);
                }
            }
        });
        self.settings = Some((panel, events));
        cx.notify();
    }

    fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        crate::menu_bar::refresh(cx);
        prefs::apply_appearance(window, cx);
        self.refresh_palette_agents(cx);
        if let Some(error) = crate::quake::apply(cx) {
            self.error = Some(error);
        }
        for view in self.views.values() {
            view.pane.read(cx).configure(cx);
        }
        self.network
            .0
            .clone()
            .update(cx, |tools, cx| tools.apply_settings(cx));
        cx.refresh_windows();
    }
}
