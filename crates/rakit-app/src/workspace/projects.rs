//! Copy a terminal tab without retaining its grid, process or authentication state.

use super::*;
use rakit_core::{saved, ssh::Host};
use serde::{Deserialize, Serialize};
use std::io::Write;

const INVALID: &str = "Invalid project workspace.";
const LIMIT: u64 = 128 * 1024;

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Project {
    layout: layout::Workspace,
    pub(super) directories: BTreeMap<u32, PathBuf>,
    pub(super) remote_directories: BTreeMap<u32, (String, PathBuf)>,
    commands: BTreeMap<u32, i64>,
    tunnels: Vec<i64>,
    database: Option<i64>,
    #[serde(skip)]
    hosts: BTreeMap<u32, Host>,
    #[serde(skip)]
    drafts: BTreeMap<u32, String>,
}

pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 80
        && name.trim() == name
        && !name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
}

pub(crate) fn names(data: &DataDir) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(data.root())
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let file = entry.ok()?.file_name();
            let name = file
                .to_str()?
                .strip_prefix("workspace-")?
                .strip_suffix(".json")?;
            valid_name(name).then(|| name.to_owned())
        })
        .take(256)
        .collect();
    names.sort();
    names
}

impl Project {
    fn save(mut self, data: &DataDir, name: &str) -> Result<(), &'static str> {
        const FAILED: &str = "Unable to save project workspace.";
        if !valid_name(name) || !data.is_writable() {
            return Err(FAILED);
        }
        self.layout.validate()?;
        // Only link an existing Saved Command. Never persist arbitrary composer text.
        if !self.drafts.is_empty() {
            let commands = saved::load(data)?;
            for (pane, draft) in std::mem::take(&mut self.drafts) {
                if let Some(id) = commands
                    .iter()
                    .find(|c| !c.template && c.command == draft)
                    .and_then(|c| c.id)
                {
                    self.commands.insert(pane, id);
                }
            }
        }
        let bytes = serde_json::to_vec(&self).map_err(|_| FAILED)?;
        if bytes.len() as u64 > LIMIT {
            return Err(FAILED);
        }
        let mut file = tempfile::NamedTempFile::new_in(data.root()).map_err(|_| FAILED)?;
        file.write_all(&bytes).map_err(|_| FAILED)?;
        file.persist_noclobber(data.root().join(format!("workspace-{name}.json")))
            .map_err(|err| {
                if err.error.kind() == std::io::ErrorKind::AlreadyExists {
                    "Workspace name already exists."
                } else {
                    FAILED
                }
            })?;
        Ok(())
    }

    fn load(data: &DataDir, name: &str) -> Result<Self, &'static str> {
        if !valid_name(name) {
            return Err(INVALID);
        }
        let text = data
            .read_small(&format!("workspace-{name}.json"), LIMIT)
            .ok_or(INVALID)?;
        let mut project: Self = serde_json::from_str(&text).map_err(|_| INVALID)?;
        project.layout.validate()?;
        if project.layout.tabs.len() != 1
            || project.tunnels.len() > 16
            || project.tunnels.iter().any(|id| *id <= 0)
            || project.database.is_some_and(|id| id <= 0)
            || project.commands.len() > MAX_PER_TAB
            || project.directories.len() > MAX_PER_TAB
            || project.remote_directories.len() > MAX_PER_TAB
        {
            return Err(INVALID);
        }
        project
            .directories
            .retain(|_, dir| dir.is_absolute() && dir.is_dir());
        for (&pane, &id) in &project.layout.ssh_hosts {
            project.hosts.insert(pane, rakit_core::ssh::host(data, id)?);
        }
        if !project.commands.is_empty() {
            let commands = saved::load(data)?;
            for (&pane, &id) in &project.commands {
                let command = commands
                    .iter()
                    .find(|c| c.id == Some(id) && !c.template)
                    .ok_or("Workspace command no longer exists.")?;
                command.validate()?;
                project.drafts.insert(pane, command.command.clone());
            }
        }
        project.layout.tabs[0].name = Some(name.into());
        Ok(project)
    }
}

impl View {
    pub(super) fn local_directory(&self, cx: &App) -> Option<PathBuf> {
        let shell = self.pane.read(cx).shell_context();
        let cwd = if shell.remote {
            shell.local_cwd
        } else {
            shell.cwd.or(shell.local_cwd)
        };
        cwd.map(PathBuf::from).filter(|path| path.is_absolute())
    }

    pub(super) fn remote_directory(&self, cx: &App) -> Option<(String, PathBuf)> {
        let host = self.ssh.as_ref()?;
        let path = self
            .pane
            .read(cx)
            .shell_context()
            .remote_cwd
            .map(PathBuf::from)
            .or_else(|| self.resume.clone())?;
        rakit_terminal::ssh::remote_directory(&path)?;
        Some((ssh::endpoint(host), path))
    }
}

impl Workspace {
    pub(super) fn tab_project(&self, index: usize, cx: &App) -> Project {
        let tab = &self.tabs[index];
        let mut project = Project::default();
        project.layout.active_tab = Some(tab.id);
        project.layout.tabs.push(self.tab_snapshot(tab));
        for pane in tab.layout.panes() {
            let view = &self.views[&pane];
            let id = view.id;
            if let Some(host) = &view.ssh {
                project.layout.ssh_hosts.insert(id, host.id);
                project.hosts.insert(id, host.clone());
                if let Some(cwd) = view.remote_directory(cx) {
                    project.remote_directories.insert(id, cwd);
                }
            } else {
                if let Some(cwd) = view
                    .local_directory(cx)
                    .or_else(|| self.ui_state.directories.get(&id).cloned())
                {
                    project.directories.insert(id, cwd);
                }
            }
            if let Some(draft) = view.pane.read(cx).composer_draft(cx) {
                project.drafts.insert(id, draft);
            }
        }
        project
    }

    pub(super) fn reopen_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(project) = self.recently_closed.pop()
            && !self.open_copy(&project, window, cx)
        {
            self.recently_closed.push(project);
        }
    }

    fn open_copy(
        &mut self,
        project: &Project,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let tab = &project.layout.tabs[0];
        let mut panes = HashMap::new();
        let layout = self.restore_node(
            &tab.layout,
            &project.hosts,
            Some(project),
            &mut panes,
            window,
            cx,
        );
        let Some(layout) = layout else {
            self.retire_panes(&panes.values().copied().collect::<Vec<_>>(), cx);
            self.error = Some("Unable to restore all panes. Close a pane or try again.");
            cx.notify();
            return false;
        };
        for (id, draft) in &project.drafts {
            if let Some(pane) = panes.get(id) {
                self.views[pane]
                    .pane
                    .update(cx, |view, cx| view.set_draft(draft, window, cx));
            }
        }
        let index = if tab.pinned {
            self.tabs.partition_point(|t| t.pinned)
        } else {
            self.tabs.len()
        };
        let id = self.id();
        self.tabs.insert(
            index,
            Tab {
                id,
                name: tab.name.clone(),
                pinned: tab.pinned,
                color: tab.color.clone(),
                layout,
                active: panes[&tab.active_pane],
                maximized: tab.zoomed,
            },
        );
        self.born_tab = Some((id, Instant::now()));
        self.select_tab(index, window, cx);
        true
    }

    pub(super) fn save_project(&mut self, name: String, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        let mut project = self.tab_project(self.active_tab, cx);
        if let Some(vault) = &self.ssh {
            project.tunnels = vault.read(cx).tunnels.read(cx).running_ids();
        }
        project.database = self
            .database
            .as_ref()
            .and_then(|db| db.read(cx).connected_profile());
        let data = self.data_dir.clone();
        let task = cx.background_spawn(async move { project.save(&data, &name) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.error = result.err();
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_project(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let data = self.data_dir.clone();
        let task = cx.background_spawn(async move { Project::load(&data, &name) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let project = match result {
                    Ok(project) => project,
                    Err(error) => {
                        this.error = Some(error);
                        cx.notify();
                        return;
                    }
                };
                if !this.open_copy(&project, window, cx) {
                    return;
                }
                if !project.tunnels.is_empty() {
                    let tunnels = this.vault(window, cx).read(cx).tunnels.clone();
                    tunnels.update(cx, |view, cx| {
                        view.start_project(project.tunnels, window, cx)
                    });
                }
                if let Some(id) = project.database {
                    this.open_database(window, cx);
                    if let Some(database) = &this.database {
                        database.update(cx, |db, cx| db.open_profile(id, window, cx));
                    }
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{DataDir, LIMIT, Project, names, saved};

    fn split() -> rakit_core::layout::Workspace {
        serde_json::from_value(serde_json::json!({
            "tabs":[{"id":1,"activePane":2,"layout":{"kind":"split","id":4,"axis":"x","ratio":0.4,
                "first":{"kind":"pane","id":2},"second":{"kind":"pane","id":3}}}],
            "activeTab":1, "sshHosts":{}
        }))
        .unwrap()
    }

    fn setup(cx: &mut gpui::TestAppContext, data: &DataDir) {
        use super::Prefs;
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::pane::bind_composer(cx);
            cx.set_global(Prefs::new(Default::default()));
            cx.set_global(crate::history::History::default());
            cx.bind_keys(crate::workspace::bindings(
                &rakit_core::keybindings::load(data),
                cx,
            ));
        });
    }

    #[gpui::test]
    fn local_project_broadcast_requires_confirmation_and_runs_once_per_cwd(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::{Sessions, Workspace, state};
        use std::{
            cell::RefCell,
            rc::Rc,
            time::{Duration, Instant},
        };
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        setup(cx, &data);
        let dirs = ["one", "two"].map(|name| root.path().join(name));
        for dir in &dirs {
            std::fs::create_dir(dir).unwrap();
        }
        Project {
            layout: split(),
            directories: [(2, dirs[0].clone()), (3, dirs[1].clone())].into(),
            ..Default::default()
        }
        .save(&data, "Local")
        .unwrap();
        let sessions = Rc::new(RefCell::new(Sessions::default()));
        cx.executor().allow_parking();
        let (view, cx) = cx.add_window_view(|window, cx| {
            Workspace::new(
                sessions.clone(),
                data,
                (Some(Default::default()), vec![]),
                state::State::default(),
                None,
                window,
                cx,
            )
        });
        view.update_in(cx, |ws, window, cx| {
            ws.open_project("Local".into(), window, cx)
        });
        let deadline = Instant::now() + Duration::from_secs(12);
        let wait = |cx: &mut gpui::VisualTestContext| {
            cx.run_until_parked();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        };
        while !view.read_with(cx, |ws, cx| {
            ws.tabs.get(ws.active_tab).is_some_and(|tab| {
                let ids = tab.layout.panes();
                ids.len() == 2
                    && ids
                        .iter()
                        .all(|id| ws.views[id].pane.read(cx).broadcast_target().is_some())
            })
        }) {
            wait(cx);
        }
        view.update_in(cx, |ws, window, cx| {
            let ids = ws.tabs[ws.active_tab].layout.panes();
            for (id, dir) in ids.iter().zip(&dirs) {
                assert_eq!(ws.views[id].local_directory(cx).as_ref(), Some(dir));
            }
            ws.views[&ids[0]].pane.update(cx, |pane, cx| {
                pane.set_draft("printf x >> proof", window, cx)
            });
            ws.broadcast(window, cx);
        });
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert!(dirs.iter().all(|d| !d.join("proof").exists()));
        view.update_in(cx, |ws, window, cx| ws.broadcast(window, cx));
        cx.simulate_prompt_answer("Broadcast once");
        while !dirs
            .iter()
            .all(|d| std::fs::read(d.join("proof")).is_ok_and(|bytes| bytes == b"x"))
        {
            wait(cx);
        }
        cx.update(|_, cx| sessions.borrow_mut().shutdown(cx).detach());
    }

    #[gpui::test]
    fn reopen_shortcut_restores_a_split_without_reusing_sessions(cx: &mut gpui::TestAppContext) {
        use super::{Sessions, Workspace, state};
        use std::{cell::RefCell, rc::Rc};
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        setup(cx, &data);
        let mut layout = split();
        layout.ssh_hosts = [(2, 1), (3, 1)].into();
        let host = super::Host {
            id: 1,
            address: "example.test".into(),
            ..Default::default()
        };
        let state = state::State {
            remote_directories: [
                (2, ("example.test".into(), "/srv/project".into())),
                (3, ("example.test".into(), "/srv/../secret".into())),
            ]
            .into(),
            ..Default::default()
        };
        let sessions = Rc::new(RefCell::new(Sessions::default()));
        cx.executor().allow_parking();
        let (view, cx) = cx.add_window_view(|window, cx| {
            Workspace::new(
                sessions.clone(),
                data,
                (Some(layout), vec![host]),
                state,
                None,
                window,
                cx,
            )
        });
        cx.run_until_parked();
        let original = cx.update(|window, cx| {
            view.update(cx, |ws, cx| {
                let ids = ws.tabs[0].layout.panes();
                assert!(ws.views[&ids[1]].resume.is_none());
                ws.views[&ids[0]]
                    .pane
                    .update(cx, |pane, cx| pane.set_draft("make build", window, cx));
                let copy = ws.tab_project(0, cx);
                assert!(ws.open_copy(&copy, window, cx));
                ws.close(&ids, true, window, cx);
                ids
            })
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("cmd-shift-t");
        cx.run_until_parked();
        view.read_with(cx, |ws, cx| {
            assert_eq!(ws.tabs.len(), 2);
            let tab = &ws.tabs[ws.active_tab];
            let ids = tab.layout.panes();
            assert_eq!(ids.len(), 2);
            assert!(ids.iter().all(|id| !original.contains(id)));
            assert_eq!(ids[0], tab.active);
            let active = &ws.views[&tab.active];
            assert_eq!(
                active.resume.as_deref(),
                Some(std::path::Path::new("/srv/project"))
            );
            assert_eq!(
                active.pane.read(cx).composer_draft(cx).as_deref(),
                Some("make build")
            );
        });
        let destination = view.update_in(cx, |ws, window, cx| {
            let destination = ws.tabs[0].layout.panes()[1];
            ws.open_palette("agents: codex", window, cx);
            ws.palette.as_ref().unwrap().0.update(cx, |palette, cx| {
                palette.set_agents(vec![(destination, "Codex · Done".into(), "terminal")], cx)
            });
            destination
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.read_with(cx, |ws, _| {
            assert!(ws.palette.is_none());
            assert_eq!(ws.tabs[ws.active_tab].active, destination);
        });
        cx.update(|_, cx| sessions.borrow_mut().shutdown(cx).detach());
    }

    #[test]
    fn named_project_round_trips_only_saved_command_references() {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        saved::save(
            &data,
            &saved::SavedCommand {
                name: "Build".into(),
                command: "make build".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let make = || Project {
            layout: split(),
            directories: [(2, root.path().to_owned())].into(),
            drafts: [(2, "make build".into()), (3, "private draft".into())].into(),
            tunnels: vec![13],
            database: Some(5),
            ..Default::default()
        };
        assert!(make().save(&data, "../outside").is_err());
        make().save(&data, "Backend").unwrap();
        assert!(make().save(&data, "Backend").is_err());
        assert_eq!(names(&data), ["Backend"]);
        let text = data.read_small("workspace-Backend.json", LIMIT).unwrap();
        assert!(!text.contains("private draft") && !text.contains("make build"));
        let project = Project::load(&data, "Backend").unwrap();
        assert_eq!(project.drafts, [(2, "make build".into())].into());
        assert_eq!(project.directories[&2], root.path());
        assert_eq!(project.tunnels, [13]);
        assert_eq!(project.database, Some(5));
        assert_eq!(project.layout.tabs[0].name.as_deref(), Some("Backend"));
    }
}
