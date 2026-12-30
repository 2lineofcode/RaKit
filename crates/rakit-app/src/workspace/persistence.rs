//! Restore and snapshot terminal layouts and persistent view state.

use super::*;

impl Workspace {
    pub(super) fn restore(
        &mut self,
        saved: layout::Workspace,
        hosts: Vec<rakit_core::ssh::Host>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hosts = saved
            .ssh_hosts
            .into_iter()
            .map(|(pane, id)| {
                let host = hosts
                    .iter()
                    .find(|host| host.id == id)
                    .cloned()
                    .unwrap_or_else(|| rakit_core::ssh::Host {
                        id,
                        ..Default::default()
                    });
                (pane, host)
            })
            .collect();
        for tab in saved.tabs {
            let mut panes = HashMap::new();
            let Some(layout) = self.restore_node(&tab.layout, &hosts, None, &mut panes, window, cx)
            else {
                continue;
            };
            let active = panes
                .get(&tab.active_pane)
                .copied()
                .unwrap_or_else(|| layout.panes()[0]);
            if saved.active_tab == Some(tab.id) {
                self.active_tab = self.tabs.len();
            }
            self.next_id = self.next_id.max(tab.id + 1);
            self.tabs.push(Tab {
                id: tab.id,
                name: tab.name,
                pinned: tab.pinned,
                color: tab.color,
                layout,
                active,
                maximized: tab.zoomed,
            });
        }
        if let Some(tab) = self.tabs.get(self.active_tab) {
            self.focus(tab.active, window, cx);
        }
        if !self.layout_write_enabled {
            self.error = Some(t(
                "Terminal layout could not be fully restored. Changes will not be saved.",
            ));
        }
    }

    pub(super) fn restore_node(
        &mut self,
        node: &layout::Node,
        ssh_hosts: &BTreeMap<u32, rakit_core::ssh::Host>,
        copy: Option<&projects::Project>,
        panes: &mut HashMap<u32, EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Layout> {
        match node {
            layout::Node::Pane { id } => {
                let pane = if let Some(host) = ssh_hosts.get(id) {
                    self.spawn_session_inner(None, Some(host.clone()), true, None, window, cx)
                } else {
                    let cwd = copy
                        .map_or(&self.ui_state.directories, |p| &p.directories)
                        .get(id)
                        .cloned();
                    self.spawn_pane(cwd.clone(), window, cx)
                        .or_else(|| cwd.and_then(|_| self.spawn_pane(None, window, cx)))
                };
                let Some(pane) = pane else {
                    if copy.is_none() {
                        self.layout_write_enabled = false;
                    }
                    return None;
                };
                let view = self.views.get_mut(&pane)?;
                if let Some(host) = view.ssh.as_ref() {
                    view.resume = copy
                        .map_or(&self.ui_state.remote_directories, |p| &p.remote_directories)
                        .get(id)
                        .filter(|(endpoint, path)| {
                            *endpoint == ssh::endpoint(host)
                                && rakit_terminal::ssh::remote_directory(path).is_some()
                        })
                        .map(|(_, path)| path.clone());
                }
                if copy.is_none() {
                    view.id = *id;
                    self.next_id = self.next_id.max(*id + 1);
                }
                if copy.is_none()
                    && let Some(preview) = self.ui_state.previews.get(id).cloned()
                {
                    view.preview.update(cx, |preview_view, cx| {
                        preview_view.restore_view(preview, window, cx)
                    });
                }
                panes.insert(*id, pane);
                Some(Layout::Pane(pane))
            }
            layout::Node::Split {
                id,
                axis,
                ratio,
                first,
                second,
            } => {
                let split_id = if copy.is_some() {
                    self.id()
                } else {
                    self.next_id = self.next_id.max(*id + 1);
                    *id
                };
                let first = self.restore_node(first, ssh_hosts, copy, panes, window, cx);
                let second = self.restore_node(second, ssh_hosts, copy, panes, window, cx);
                match (first, second) {
                    (Some(first), Some(second)) => Some(Layout::Split(
                        if axis == "x" {
                            Axis::Horizontal
                        } else {
                            Axis::Vertical
                        },
                        split_id,
                        *ratio as f32,
                        Box::new(first),
                        Box::new(second),
                    )),
                    _ if copy.is_some() => None,
                    (first, second) => first.or(second),
                }
            }
        }
    }

    fn node(&self, layout: &Layout) -> layout::Node {
        match layout {
            Layout::Pane(id) => layout::Node::Pane {
                id: self.views[id].id,
            },
            Layout::Split(axis, id, ratio, first, second) => layout::Node::Split {
                id: *id,
                axis: match axis {
                    Axis::Horizontal => "x",
                    Axis::Vertical => "y",
                }
                .into(),
                ratio: f64::from(*ratio).clamp(0.2, 0.8),
                first: Box::new(self.node(first)),
                second: Box::new(self.node(second)),
            },
        }
    }

    pub(super) fn tab_snapshot(&self, tab: &Tab) -> layout::Tab {
        layout::Tab {
            id: tab.id,
            layout: self.node(&tab.layout),
            active_pane: self.views[&tab.active].id,
            // A program is not started again: its pane comes back as an ordinary
            // shell on this computer, which must not keep the program's name.
            name: tab.name.clone().filter(|_| {
                !tab.layout
                    .panes()
                    .iter()
                    .any(|id| self.views.get(id).is_some_and(|view| view.program))
            }),
            pinned: tab.pinned,
            color: tab.color.clone(),
            zoomed: tab.maximized,
        }
    }

    /// Queue the layout for writing when it differs from the last queued one.
    pub(super) fn persist(&mut self) {
        if !self.layout_write_enabled {
            return;
        }
        let sessions = self.sessions.borrow();
        let Some(store) = &sessions.store else {
            return;
        };
        let snapshot = layout::Workspace {
            tabs: self.tabs.iter().map(|tab| self.tab_snapshot(tab)).collect(),
            active_tab: self.tabs.get(self.active_tab).map(|tab| tab.id),
            ssh_hosts: self
                .views
                .values()
                .filter_map(|view| view.ssh.as_ref().map(|host| (view.id, host.id)))
                .collect(),
        };
        let key = format!("{snapshot:?}");
        if key != self.saved {
            self.saved = key;
            store.save(snapshot);
        }
    }

    pub(super) fn persist_ui(&mut self, cx: &App) {
        if !self.layout_write_enabled || self.sessions.borrow().store.is_none() {
            return;
        }
        let mut next = self.ui_state.clone();
        next.page = match self.page {
            Page::Notes => state::Page::Notes,
            Page::Database => state::Page::Database,
            Page::Network => state::Page::Network,
            Page::Monitor => state::Page::Monitor,
            Page::Ssh(_) => state::Page::Ssh,
            Page::Terminal | Page::Dashboard | Page::Docker => state::Page::Terminal,
        };
        next.explorer = self.explorer_visible;
        next.explorer_width = Some(f32::from(self.explorer.read(cx).width()));
        next.tab_rail_width = Some(self.rail_width);
        if let Some(tree) = self.explorer.read(cx).saved_tree() {
            next.explorer_tree = Some(tree);
        }
        if let Some((monitor, _)) = &self.monitor {
            next.monitor_sort = Some(monitor.read(cx).saved_sort());
        }
        next.network_tab = self.network.0.read(cx).saved_tab();
        if let Some(ssh) = &self.ssh {
            (next.ssh_tab, next.ssh_host) = ssh.read(cx).saved_view();
            next.sftp = Some(ssh.read(cx).saved_sftp(cx));
        }
        if let Some((notes, _)) = &self.notes {
            next.notes = Some(notes.read(cx).saved_view(cx));
        }
        if let Some(database) = &self.database
            && let Some(saved) = database.read(cx).saved_view(cx)
        {
            next.database = Some(saved);
        }
        if let Some(git) = &self.git {
            next.git = Some(git.read(cx).saved_view());
        } else if let Some(git) = &mut next.git {
            git.open = false;
        }
        if let Some((settings, _)) = &self.settings {
            next.settings = Some(settings.read(cx).saved_view());
        } else if let Some(settings) = &mut next.settings {
            settings.open = false;
        }
        next.previews = self
            .views
            .values()
            .filter_map(|view| {
                view.preview
                    .read(cx)
                    .saved_view(cx)
                    .map(|preview| (view.id, preview))
            })
            .collect();
        next.remote_directories = self
            .views
            .values()
            .filter_map(|view| Some((view.id, view.remote_directory(cx)?)))
            .collect();
        next.directories
            .retain(|id, _| self.views.values().any(|view| view.id == *id));
        let floating = self.floating_pane();
        for view in self
            .views
            .iter()
            .filter_map(|(id, view)| (Some(*id) != floating).then_some(view))
            .filter(|view| view.ssh.is_none())
        {
            if let Some(cwd) = view.local_directory(cx) {
                next.directories.insert(view.id, cwd);
            }
        }
        if self.ui_state != next {
            self.ui_state = next.clone();
            if let Some(store) = &self.sessions.borrow().store {
                store.save_ui(next);
            }
        }
    }
}
