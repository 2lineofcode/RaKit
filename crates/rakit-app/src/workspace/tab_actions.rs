use super::*;

impl Workspace {
    pub(super) fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // From a saved host's pane: the same host in the same folder.
        let ssh = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| self.views.get(&tab.active))
            .and_then(|view| Some((view.ssh.clone()?, view.pane.read(cx))));
        if let Some((saved, pane)) = ssh {
            let cwd = pane.shell_context().remote_cwd.map(PathBuf::from);
            return self.open_saved_ssh_at(saved, cwd, window, cx);
        }
        let cwd = self.inherited_cwd(cx);
        self.open_tab(cwd, window, cx);
    }

    /// Where a new local shell starts: the pane's folder, or the one it had
    /// before `ssh` was typed in it.
    pub(super) fn inherited_cwd(&self, cx: &App) -> Option<PathBuf> {
        let tab = self.tabs.get(self.active_tab)?;
        let shell = self.views.get(&tab.active)?.pane.read(cx).shell_context();
        shell.cwd.or(shell.local_cwd).map(PathBuf::from)
    }

    pub(super) fn open_tab_at(
        &mut self,
        cwd: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tab(Some(cwd), window, cx);
    }

    fn open_tab(&mut self, cwd: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.spawn_pane(cwd, window, cx) {
            self.show_new_tab(id, None, window, cx);
        }
    }

    pub(super) fn show_new_tab(
        &mut self,
        id: EntityId,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_tabs(window, cx);
        let tab = self.id();
        self.tabs.push(Tab {
            id: tab,
            name,
            pinned: false,
            color: None,
            layout: Layout::Pane(id),
            active: id,
            maximized: false,
        });
        self.active_tab = self.tabs.len() - 1;
        self.born_tab = Some((tab, std::time::Instant::now()));
        self.focus(id, window, cx);
    }

    pub(super) fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.show_tabs(window, cx);
        if let Some(tab) = self.tabs.get(index) {
            self.active_tab = index;
            for id in tab.layout.panes() {
                if let Some(view) = self.views.get(&id) {
                    view.pane.read(cx).acknowledge_agent();
                }
            }
            self.focus(tab.active, window, cx);
        }
    }

    pub(super) fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            self.select_tab(
                (self.active_tab as isize + delta).rem_euclid(self.tabs.len() as isize) as usize,
                window,
                cx,
            );
        }
    }

    pub(super) fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        if tab.layout.panes().len() >= MAX_PER_TAB {
            return;
        }
        let source = tab.active;
        let Some(saved) = self.views[&source].ssh.clone() else {
            self.finish_split(axis, self.inherited_cwd(cx), None, window, cx);
            return;
        };
        let data = self.data_dir.clone();
        let read = cx.background_spawn(async move { rakit_core::ssh::host(&data, saved.id) });
        cx.spawn_in(window, async move |workspace, cx| {
            let host = read.await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                let Some(tab) = workspace.tabs.get(workspace.active_tab) else {
                    return;
                };
                if tab.active != source || tab.layout.panes().len() >= MAX_PER_TAB {
                    return;
                }
                match host {
                    Ok(host) => {
                        let cwd = (host.address == saved.address
                            && host.username == saved.username
                            && host.port == saved.port)
                            .then(|| {
                                workspace.views[&source]
                                    .pane
                                    .read(cx)
                                    .shell_context()
                                    .remote_cwd
                            })
                            .flatten()
                            .map(PathBuf::from);
                        workspace.finish_split(axis, cwd, Some(host), window, cx);
                    }
                    Err(error) => {
                        workspace.error = Some(error);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn finish_split(
        &mut self,
        axis: Axis,
        cwd: Option<PathBuf>,
        ssh: Option<rakit_core::ssh::Host>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.spawn_session(cwd, ssh, window, cx) {
            let node = self.id();
            let tab = &mut self.tabs[self.active_tab];
            tab.layout.place(tab.active, id, false, axis, node);
            tab.active = id;
            tab.maximized = false;
            self.focus(id, window, cx);
        }
    }

    pub(super) fn cycle_pane(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        let ids = tab.layout.panes();
        let Some(index) = ids.iter().position(|id| *id == tab.active) else {
            return;
        };
        let target = ids[(index as isize + delta).rem_euclid(ids.len() as isize) as usize];
        tab.active = target;
        self.focus(target, window, cx);
    }

    pub(super) fn directional(
        &mut self,
        horizontal: bool,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };
        if let Some(id) = tab.layout.adjacent(tab.active, horizontal, forward) {
            tab.active = id;
            self.focus(id, window, cx);
        }
    }
}
