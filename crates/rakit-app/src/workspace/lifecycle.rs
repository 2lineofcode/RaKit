//! Session creation, restart, retirement and shutdown.

use super::{
    notifications::{AgentSeen, notify_agent, notify_finished},
    *,
};

impl Workspace {
    pub(super) fn spawn_pane(
        &mut self,
        cwd: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        self.spawn_session(cwd, None, window, cx)
    }

    pub(super) fn spawn_session(
        &mut self,
        cwd: Option<PathBuf>,
        ssh: Option<rakit_core::ssh::Host>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        self.spawn_session_inner(cwd, ssh, false, None, window, cx)
    }

    pub(super) fn spawn_session_inner(
        &mut self,
        cwd: Option<PathBuf>,
        ssh: Option<rakit_core::ssh::Host>,
        disconnected: bool,
        program: Option<(PathBuf, Vec<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EntityId> {
        let mut sessions = self.sessions.borrow_mut();
        sessions.retired.retain(|(_, task)| !task.is_ready());
        if sessions.shutting_down || sessions.active.len() + sessions.retired.len() >= MAX_PANES {
            return None;
        }
        let runs_program = program.is_some();
        let session = match &ssh {
            Some(_) if disconnected => Terminal::disconnected_ssh(FIRST_SIZE),
            Some(host) => crate::ssh_passwords::target(host, &self.data_dir)
                .and_then(|target| target.at(cwd.as_deref()))
                .and_then(|target| Terminal::start_ssh(FIRST_SIZE, target)),
            None => match program {
                Some((program, args)) => Terminal::start_program(FIRST_SIZE, program, args),
                None => {
                    Terminal::start_local(FIRST_SIZE, cwd, Prefs::get(cx).settings.lazy_nvm, || {
                        DataDir::from_env().map(|_| ())
                    })
                }
            },
        };
        let Ok((terminal, changes, worker)) = session else {
            self.error = Some(if ssh.is_some() {
                "Unable to start SSH. Check the saved host."
            } else {
                "Unable to start a terminal."
            });
            cx.notify();
            return None;
        };
        self.error = None;
        Prefs::get(cx).configure(&terminal);
        let pane = cx.new(|cx| {
            let mut pane = Pane::new(terminal, FIRST_SIZE, window, cx);
            pane.inbox_waiting = self.inbox_waiting();
            pane.ssh_identity = ssh
                .as_ref()
                .map(|host| (host.label.clone(), ssh::endpoint(host)));
            pane
        });
        let id = pane.entity_id();
        let focus = pane.read(cx).focus.clone();
        let focus = cx.on_focus_in(&focus, window, move |workspace, window, cx| {
            if let Some(tab) = workspace.tabs.get_mut(workspace.active_tab)
                && tab.active != id
                && tab.layout.panes().contains(&id)
            {
                tab.active = id;
                workspace.sync_explorer(window, cx);
                cx.notify();
            }
        });
        let mut seen = AgentSeen::default();
        let mut folder = None;
        let mut prompt_revision = 0;
        let cwd = cx.observe_in(&pane, window, move |workspace, pane, window, cx| {
            let hidden_tab = !pane.read(cx).floating
                && workspace
                    .tabs
                    .get(workspace.active_tab)
                    .is_some_and(|tab| !tab.layout.panes().contains(&id));
            let shell = pane.read(cx).shell_context();
            let previous = std::mem::replace(&mut prompt_revision, shell.prompt_revision);
            if previous != shell.prompt_revision {
                if pane.read(cx).worktree_agent.is_some() {
                    pane.update(cx, |pane, cx| pane.launch_worktree_agent(window, cx));
                }
                workspace.persist_ui(cx);
                // Again after each command, for a branch switched in place.
                let local = workspace
                    .views
                    .get(&id)
                    .is_some_and(|view| view.ssh.is_none());
                if local && !shell.remote {
                    let moved = folder != shell.cwd;
                    folder = shell.cwd.clone();
                    if let Some(folder) = &folder {
                        crate::recent::visit(&workspace.data_dir, folder.into(), None, moved, cx);
                    }
                }
            }
            // An agent that reported during the command already announced its own end.
            let reported = previous != shell.prompt_revision && {
                let counts = [shell.agent.blocked, shell.agent.done, shell.agent.failed];
                std::mem::replace(&mut seen.at_prompt, counts) != counts
            };
            if previous != shell.prompt_revision
                && !reported
                && !window.is_window_active()
                && let (Some(duration), Some(exit)) = (shell.command_duration, shell.exit_status)
            {
                notify_finished(duration, exit, cx);
            }
            let agent = pane.read(cx).detected_agent();
            notify_agent(
                &mut seen,
                &shell.agent,
                agent,
                hidden_tab,
                Prefs::get(cx).settings.notify_codex,
                window,
                cx,
            );
            let session = agent.map(|name| (name, shell.agent.status));
            if let Some(view) = workspace.views.get_mut(&id)
                && view.agent_session != session
            {
                view.agent_session = session;
                workspace.refresh_agents(cx);
                cx.notify();
            }
            if pane.read(cx).local_restart_needed() {
                workspace.restart_local(id, window, cx);
            }

            let forgotten = pane.update(cx, |pane, _| pane.take_forgotten());
            if let Some(store) = &workspace.sessions.borrow().store {
                forgotten
                    .into_iter()
                    .for_each(|(command, host)| store.forget(command, host));
            }
            if let Some(record) = pane.update(cx, |pane, _| pane.take_record())
                && let Some(store) = &workspace.sessions.borrow().store
            {
                store.record(record);
            }
            if workspace
                .tabs
                .get(workspace.active_tab)
                .is_some_and(|tab| tab.active == id)
            {
                workspace.sync_explorer(window, cx);
            }
        });
        cx.subscribe_in(
            &pane,
            window,
            |workspace, _, event: &crate::pane::ShowInbox, window, cx| {
                workspace.open_palette("agents:", window, cx);
                if let Some((palette, _)) = &workspace.palette {
                    palette.update(cx, |palette, _| palette.inbox_anchor = Some(event.0));
                }
            },
        )
        .detach();
        let reconnect = cx.subscribe_in(
            &pane,
            window,
            move |workspace, _, _: &crate::pane::ReconnectSsh, window, cx| {
                workspace.reconnect_ssh(id, window, cx);
            },
        );
        cx.subscribe_in(
            &pane,
            window,
            |workspace, _, event: &crate::pane::OpenHost, window, cx| {
                workspace.connect_ssh(event.0.clone(), window, cx);
            },
        )
        .detach();
        cx.subscribe_in(
            &pane,
            window,
            |workspace, _, event: &crate::pane::ChooseProject, window, cx| {
                if event.menu || crate::recent::is_missing(&event.path, cx) {
                    workspace.open_project_actions(event.path.clone(), window, cx);
                } else {
                    workspace.open_project_folder(event.path.clone(), window, cx);
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &pane,
            window,
            |workspace, _, event: &crate::pane::SaveHost, window, cx| {
                workspace.save_ssh_host(event.0.clone(), event.1.clone(), window, cx);
            },
        )
        .detach();
        cx.subscribe(
            &pane,
            move |workspace, _, event: &crate::pane::Scrolled, cx| {
                workspace.forward_scroll(id, event.0, cx);
            },
        )
        .detach();
        let output = Self::watch_output(&pane, changes, cx);
        sessions.active.insert(id, worker);
        let node = self.next_id;
        self.next_id += 1;
        let preview = cx.new(crate::preview::PreviewGroup::new);
        let preview_changed = cx.observe(&preview, |this, preview, cx| {
            this.persist_ui(cx);
            if this.explorer.read(cx).preview == preview {
                this.explorer.update(cx, |_, cx| cx.notify());
                cx.notify();
            }
        });
        let preview_saved = cx.subscribe_in(
            &preview,
            window,
            |this, preview, event: &crate::preview::Event, window, cx| match event {
                crate::preview::Event::TabSelected(path) => {
                    if this.explorer.read(cx).preview == *preview {
                        this.explorer
                            .update(cx, |explorer, cx| explorer.select_file(path, cx));
                    }
                }
                crate::preview::Event::Saved => {
                    if this.explorer.read(cx).preview == *preview {
                        this.explorer
                            .update(cx, |explorer, cx| explorer.refresh_marks(cx));
                    }
                }
                crate::preview::Event::SendToAgent(host, text) => {
                    if let Err(error) = this.send_to_agent(host, text, window, cx) {
                        preview.update(cx, |preview, cx| preview.send_failed(error, cx));
                    }
                }
            },
        );
        self.views.insert(
            id,
            View {
                agent_session: None,
                id: node,
                pane,
                preview,
                _preview: [preview_changed, preview_saved],
                ssh,
                program: runs_program,
                resume: None,
                handle: cx.focus_handle(),
                _focus: focus,
                _output: output,
                _reconnect: reconnect,
                _cwd: cwd,
            },
        );
        Some(id)
    }

    fn restart_local(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let mut sessions = self.sessions.borrow_mut();
        if sessions.shutting_down {
            return;
        }
        let Some(worker) = sessions.active.remove(&id) else {
            return;
        };
        self.views[&id]
            .pane
            .update(cx, |pane, _| pane.reconnecting = true);
        let (done, joined) = async_channel::bounded(1);
        sessions.retired.push((
            id,
            cx.background_spawn(async move {
                worker.join();
                let _ = done.try_send(());
            }),
        ));
        cx.spawn_in(window, async move |workspace, cx| {
            if joined.recv().await.is_err() {
                return;
            }
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                let Some(view) = workspace.views.get_mut(&id) else {
                    return;
                };
                let mut sessions = workspace.sessions.borrow_mut();
                sessions.retired.retain(|(owner, _)| *owner != id);
                if sessions.shutting_down {
                    return;
                }
                match view.pane.update(cx, |pane, cx| {
                    pane.reconnecting = false;
                    let result = pane.restart_local(window, cx);
                    cx.notify();
                    result
                }) {
                    Ok((changes, worker)) => {
                        sessions.active.insert(id, worker);
                        view._output = Self::watch_output(&view.pane, changes, cx);
                    }
                    Err(_) => workspace.error = Some("Unable to restart the local shell."),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn confirm_quit_unsaved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.closing = true;
        self.open_notes(window, cx);
        let answer = window.prompt(
            PromptLevel::Warning,
            "Unable to save notes.",
            Some("Your draft is kept open."),
            &["Keep editing", "Retry", "Quit without saving"],
            cx,
        );
        cx.spawn_in(window, async move |workspace, cx| {
            let answer = answer.await;
            let _ = workspace.update_in(cx, |workspace, window, cx| {
                workspace.closing = false;
                match answer {
                    Ok(1) => workspace.request_quit(window, cx),
                    Ok(2) => workspace.finish_quit(cx),
                    _ => {}
                }
            });
        })
        .detach();
    }

    pub fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        // Note drafts are written before anything else is asked.
        if let Some((notes, _)) = &self.notes
            && !notes.update(cx, |notes, cx| notes.ready_to_quit(window, cx))
        {
            return;
        }
        if let Some(wait) = self.database.as_ref().and_then(|database| {
            database.update(cx, |database, cx| database.prepare_query_quit(cx))
        }) {
            self.closing = true;
            cx.spawn_in(window, async move |workspace, cx| {
                let _ = wait.recv().await;
                let _ = workspace.update_in(cx, |workspace, window, cx| {
                    workspace.closing = false;
                    workspace.request_quit(window, cx);
                });
            })
            .detach();
            return;
        }
        let has_query_drafts = self
            .database
            .as_ref()
            .is_some_and(|database| database.read(cx).has_query_drafts(cx));
        let has_resolutions = self
            .git
            .as_ref()
            .is_some_and(|git| git.read(cx).has_unsaved_resolution());
        if !has_query_drafts
            && !has_resolutions
            && !self
                .views
                .values()
                .any(|view| view.preview.read(cx).has_drafts(cx))
        {
            self.finish_quit(cx);
            return;
        }
        self.closing = true;
        let answer = crate::ui::confirm_destructive(
            window,
            "Quit with unsaved file changes?",
            "Unsaved file edits will be discarded.",
            "Discard edits and quit",
            cx,
        );
        cx.spawn(async move |workspace, cx| {
            let confirm = answer.await;
            let _ = workspace.update(cx, |workspace, cx| {
                if confirm {
                    workspace.finish_quit(cx);
                } else {
                    workspace.closing = false;
                }
            });
        })
        .detach();
    }

    fn finish_quit(&mut self, cx: &mut Context<Self>) {
        self.persist();
        self.persist_ui(cx);
        self.closing = true;
        let external = self.external.stop();
        let sessions = self.sessions.borrow_mut().shutdown(cx);
        let ssh = self
            .ssh
            .as_ref()
            .map(|vault| vault.update(cx, ssh::Vault::shutdown));
        // Start cleanup before GPUI applies its short application-quit deadline.
        let settings = crate::settings_writer::flush();
        cx.spawn(async move |_, cx| {
            settings.await;
            external.await;
            sessions.await;
            if let Some(ssh) = ssh {
                ssh.await;
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// Ask before closing sessions with running commands or unsaved file edits.
    pub(super) fn request_close(
        &mut self,
        whole_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            window.remove_window();
            return;
        };
        let pane = (!whole_tab).then_some(tab.active);
        self.request_close_in(tab.id, pane, window, cx);
    }

    /// Close one pane of a tab, or all of it, without selecting it first.
    pub(super) fn request_close_in(
        &mut self,
        tab: u32,
        pane: Option<EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing || self.rename.is_some() {
            return;
        }
        let Some(index) = self.index_of(tab) else {
            return;
        };
        let whole_tab = pane.is_none();
        let ids = pane.map_or_else(|| self.tabs[index].layout.panes(), |id| vec![id]);
        let busy = ids
            .iter()
            .any(|id| self.views[id].pane.read(cx).session_busy());
        let drafts = ids
            .iter()
            .any(|id| self.views[id].preview.read(cx).has_drafts(cx));
        if !busy && !drafts {
            self.close(&ids, whole_tab, window, cx);
            return;
        }
        self.closing = true;
        let (title, detail, action) = if drafts {
            (
                "Close with unsaved file changes?",
                if busy {
                    "Unsaved edits will be discarded and running sessions will stop."
                } else {
                    "Unsaved file edits will be discarded."
                }
                .to_owned(),
                "Discard edits and close",
            )
        } else if whole_tab {
            (
                t("Close tab with running sessions?"),
                tf(
                    "Stops {0} sessions, including commands and SSH.",
                    &[&ids.len().to_string()],
                ),
                t("Stop processes and close tab"),
            )
        } else {
            (
                t("Close running terminal session?"),
                t("Stops the running command or SSH connection.").to_owned(),
                t("Stop processes and close session"),
            )
        };
        let answer = crate::ui::confirm_destructive(window, title, &detail, action, cx);
        cx.spawn_in(window, async move |this, cx| {
            let confirmed = answer.await;
            let _ = this.update_in(cx, |workspace, window, cx| {
                workspace.closing = false;
                if !confirmed {
                    return;
                }
                // A pane added while asking is asked about again.
                let changed = whole_tab
                    && workspace
                        .index_of(tab)
                        .is_some_and(|index| workspace.tabs[index].layout.panes() != ids);
                if changed {
                    workspace.request_close_in(tab, None, window, cx);
                } else {
                    workspace.close(&ids, whole_tab, window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn retire_panes(&mut self, ids: &[EntityId], cx: &mut Context<Self>) {
        for id in ids {
            self.views.remove(id);
        }
        let mut sessions = self.sessions.borrow_mut();
        for id in ids {
            // A closed pane's grid and blocks are large.
            crate::memory::release_after(std::time::Duration::from_secs(1), cx);
            if let Some(worker) = sessions.active.remove(id) {
                worker.stop();
                sessions
                    .retired
                    .push((*id, cx.background_spawn(async move { worker.join() })));
            }
        }
    }

    pub(super) fn close(
        &mut self,
        ids: &[EntityId],
        whole_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.tabs.iter().position(|tab| {
            let panes = tab.layout.panes();
            ids.iter().all(|id| panes.contains(id)) && (!whole_tab || panes.len() == ids.len())
        }) else {
            return;
        };
        if ids.len() == self.tabs[index].layout.panes().len() {
            let snapshot = self.tab_project(index, cx);
            if self.recently_closed.len() == 16 {
                self.recently_closed.remove(0);
            }
            self.recently_closed.push(snapshot);
        }
        self.retire_panes(ids, cx);
        let tab = &mut self.tabs[index];
        if let Some(layout) = tab.layout.remove(ids) {
            if ids.contains(&tab.active) {
                tab.active = layout.panes()[0];
            }
            tab.layout = layout;
            tab.maximized = false;
            let remaining = tab.layout.panes();
            if let [only] = remaining[..] {
                self.set_scroll_linked(only, false, cx);
            }
        } else {
            self.tabs.remove(index);
            let turn = self.closed_tab.map_or(0, |(_, turn, _)| turn + 1);
            self.closed_tab = Some((index, turn, std::time::Instant::now()));
            if self.active_tab > index {
                self.active_tab -= 1;
            }
            self.active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
        }
        self.refresh_agents(cx);
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.focus(tab.active, window, cx);
        } else {
            self.explorer.update(cx, |explorer, cx| {
                explorer.timeline_pane = None;
                explorer.preview = cx.new(crate::preview::PreviewGroup::new);
            });
            self.persist();
            cx.notify();
            // Hiding the application would hide the floating terminal too.
            if self.floating_pane().is_some() {
                window.minimize_window();
            } else {
                cx.hide();
            }
        }
    }
}
