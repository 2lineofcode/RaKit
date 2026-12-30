use super::*;

impl Workspace {
    pub(in crate::workspace) fn watch_output(
        pane: &Entity<Pane>,
        changes: async_channel::Receiver<()>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        pane.update(cx, |_, cx| {
            cx.spawn(async move |pane, cx| {
                while changes.recv().await.is_ok() {
                    if pane
                        .update(cx, |pane, cx| {
                            pane.copy_for_program(cx);
                            pane.finish_command(cx);
                            pane.refresh_live_find(cx);
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
        })
    }

    pub(in crate::workspace) fn reconnect_ssh(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.views.get(&id) else {
            return;
        };
        let Some(host_id) = view.ssh.as_ref().map(|host| host.id) else {
            return;
        };
        if view.pane.read(cx).reconnecting {
            return;
        }
        let pane = view.pane.read(cx);
        let shell_cwd = pane.shell_context().remote_cwd;
        let previous = pane.ssh_identity.as_ref().map(|(_, at)| at.clone());
        view.pane.update(cx, |pane, cx| {
            pane.reconnecting = true;
            cx.notify();
        });
        // A connection that dies before its first prompt reports no folder; the
        // saved one is tried once more, so a removed folder cannot loop.
        let cwd = self.views.get_mut(&id).and_then(|view| match shell_cwd {
            Some(cwd) => {
                view.resume = Some(cwd.into());
                view.resume.clone()
            }
            None => view.resume.take(),
        });
        let data = self.data_dir.clone();
        let lookup = data.clone();
        let task = cx.background_spawn(async move { ssh::host(&lookup, host_id) });
        cx.spawn_in(window, async move |workspace, cx| {
            let host = task.await.and_then(|host| {
                let same = previous.as_deref() == Some(&endpoint(&host));
                let target = crate::ssh_passwords::target(&host, &data)
                    .and_then(|target| target.at(cwd.as_deref().filter(|_| same)))
                    .map_err(|_| "Invalid SSH endpoint.")?;
                Ok((host, target))
            });
            let joined = workspace.update_in(cx, |workspace, _, cx| {
                if !workspace.views.contains_key(&id) {
                    return None;
                }
                let mut sessions = workspace.sessions.borrow_mut();
                let (done, joined) = async_channel::bounded(1);
                if host.is_ok()
                    && let Some(worker) = sessions.active.remove(&id)
                {
                    worker.stop();
                    sessions.retired.push((
                        id,
                        cx.background_spawn(async move {
                            worker.join();
                            let _ = done.try_send(());
                        }),
                    ));
                }
                Some(joined)
            });
            let Ok(Some(joined)) = joined else { return };
            let _ = joined.recv().await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.finish_reconnect_ssh(id, host, window, cx);
            });
        })
        .detach();
    }

    fn finish_reconnect_ssh(
        &mut self,
        id: EntityId,
        host: Result<(Host, rakit_terminal::ssh::Target), &'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.views.get_mut(&id) else {
            return;
        };
        let result = view.pane.update(cx, |pane, cx| {
            pane.reconnecting = false;
            cx.notify();
            let (host, target) = host?;
            let mut sessions = self.sessions.borrow_mut();
            sessions
                .retired
                .retain(|(owner, task)| *owner != id && !task.is_ready());
            if sessions.shutting_down {
                return Err("RaKit is closing.");
            }
            if sessions.active.len() + sessions.retired.len() >= MAX_PANES {
                return Err("Close a terminal pane before reconnecting.");
            }
            let (changes, worker) = pane
                .replace_ssh(target, window, cx)
                .map_err(|_| "Unable to restart SSH.")?;
            pane.ssh_identity = Some((host.label.clone(), endpoint(&host)));
            sessions.active.insert(id, worker);
            Ok((host, changes))
        });
        match result {
            Ok((host, changes)) => {
                if let Some(tab) = self
                    .tabs
                    .iter_mut()
                    .find(|tab| tab.layout.panes().contains(&id))
                    && tab.name.as_deref() == view.ssh.as_ref().map(|old| old.label.as_str())
                {
                    tab.name = Some(host.label.clone());
                }
                view.ssh = Some(host);
                view._output = Self::watch_output(&view.pane, changes, cx);
                self.error = None;
                self.sync_explorer(window, cx);
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }

    pub(in crate::workspace) fn open_saved_ssh_at(
        &mut self,
        saved: Host,
        cwd: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let data = self.data_dir.clone();
        let read = cx.background_spawn(async move { ssh::host(&data, saved.id) });
        cx.spawn_in(window, async move |workspace, cx| {
            let host = read.await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                let host = match host {
                    Ok(host) => host,
                    Err(error) => {
                        workspace.error = Some(error);
                        cx.notify();
                        return;
                    }
                };
                let cwd = (host.address == saved.address
                    && host.username == saved.username
                    && host.port == saved.port)
                    .then_some(cwd)
                    .flatten();
                let label = host.label.clone();
                if let Some(pane) = workspace.spawn_session(cwd, Some(host), window, cx) {
                    workspace.show_new_tab(pane, Some(label), window, cx);
                }
            });
        })
        .detach();
    }

    /// What the SSH page was opened over; a change means the user moved on.
    pub(in crate::workspace) fn ssh_anchor(&self) -> Option<(u32, EntityId)> {
        self.tabs
            .get(self.active_tab)
            .map(|tab| (tab.id, tab.active))
    }

    pub(in crate::workspace) fn vault(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Vault> {
        if let Some(vault) = &self.ssh {
            return vault.clone();
        }
        let workspace = cx.entity().downgrade();
        let focus = self.ssh_focus.clone();
        let (tab, host) = (self.ui_state.ssh_tab, self.ui_state.ssh_host);
        let sftp = self.ui_state.sftp.clone();
        let vault = cx.new(|cx| {
            let mut vault = Vault::new(workspace, self.data_dir.clone(), focus, window, cx);
            vault.tab = TABS.get(tab).map_or(Tab::Hosts, |(tab, _)| *tab);
            vault.current = host;
            if let Some(sftp) = sftp {
                vault.sftp.update(cx, |view, _| view.restore_view(sftp));
            }
            vault
        });
        cx.observe(&vault, |workspace, _, cx| workspace.persist_ui(cx))
            .detach();
        cx.observe(&vault.read(cx).sftp.clone(), |workspace, _, cx| {
            workspace.persist_ui(cx)
        })
        .detach();
        self.ssh = Some(vault.clone());
        vault
    }

    /// Opens a new-host draft for an address found by a network tool.
    pub(in crate::workspace) fn offer_ssh_host(
        &mut self,
        address: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_ssh(window, cx);
        self.vault(window, cx).update(cx, |vault, cx| {
            if vault.tab != Tab::Hosts {
                vault.select_tab(0, window, cx);
            }
            vault.offered = Some(address);
            cx.notify();
        });
    }

    /// Open the host form for where a typed `ssh` command went.
    pub(in crate::workspace) fn save_ssh_host(
        &mut self,
        host: Host,
        password: Option<TypedPassword>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_ssh(window, cx);
        self.vault(window, cx).update(cx, |vault, cx| {
            if vault.tab != Tab::Hosts {
                vault.select_tab(0, window, cx);
            }
            vault.draft = Some((host, password));
            cx.notify();
        });
    }

    pub(in crate::workspace) fn open_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let vault = self.vault(window, cx);
        if self.page == Page::Ssh(self.ssh_anchor()) {
            vault.update(cx, |vault, cx| {
                if vault.tab == Tab::Hosts && vault.editor.is_none() && vault.removing.is_none() {
                    vault.focus_home(window, cx);
                }
            });
        } else {
            self.switch_page(Page::Ssh(self.ssh_anchor()), window, cx);
            self.ssh_focus.focus(window, cx);
            vault.update(cx, |vault, cx| vault.set_visible(true, window, cx));
        }
        cx.notify();
    }

    /// Command Palette entry: connect to `host`, or start a new one.
    pub(in crate::workspace) fn choose_ssh_host(
        &mut self,
        host: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_ssh(window, cx);
        let vault = self.vault(window, cx);
        vault.update(cx, |vault, cx| {
            if vault.tab != Tab::Hosts {
                vault.select_tab(0, window, cx);
            }
            match host {
                Some(id) => vault.connect(id, window, cx),
                None => {
                    vault.create_pending = true;
                    cx.notify();
                }
            }
        });
    }

    pub(in crate::workspace) fn close_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.page, Page::Ssh(_)) {
            self.switch_page(Page::Terminal, window, cx);
        }
    }

    pub(in crate::workspace) fn connect_ssh(
        &mut self,
        host: Host,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let label = host.label.clone();
        let Some(pane) = self.spawn_session(None, Some(host), window, cx) else {
            return false;
        };
        self.close_ssh(window, cx);
        self.show_new_tab(pane, Some(label), window, cx);
        true
    }
}
impl Vault {
    pub(super) fn connect(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.pending = true;
        self.status = None;
        let requested_tab = self.tab;
        let data = self.data.clone();
        let task = cx.background_spawn(async move { ssh::host(&data, id) });
        cx.spawn_in(window, async move |vault, cx| {
            let host = task.await;
            let completion = vault.clone();
            let _ = vault.update_in(cx, |view, window, cx| {
                if view.tab != requested_tab {
                    view.pending = false;
                    cx.notify();
                    return;
                }
                let workspace = view.workspace.clone();
                // A successful handoff changes the visibility of this entity.
                window.defer(cx, move |window, cx| {
                    let result = workspace.update(cx, |workspace, cx| {
                        if workspace.closing || workspace.page != Page::Ssh(workspace.ssh_anchor()) {
                            return None;
                        }
                        match host {
                            Ok(host) => (!workspace.connect_ssh(host, window, cx)).then_some(
                                "Unable to open an SSH pane. Check the host or close a terminal pane.",
                            ),
                            Err(error) => Some(error),
                        }
                    });
                    let _ = completion.update(cx, |view, cx| {
                        view.pending = false;
                        view.status = result.ok().flatten();
                        cx.notify();
                    });
                });
            });
        })
        .detach();
    }
}
