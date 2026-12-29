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

    fn validate_startup(&self) -> Result<(), &'static str> {
        if self.drafts.is_empty() {
            return Err("Save a workspace with a Saved Command draft in each service pane first.");
        }
        if self.drafts.iter().any(|(id, command)| {
            !self.directories.contains_key(id)
                || self.hosts.contains_key(id)
                || !super::send::broadcast_command(command)
        }) {
            return Err(
                "Project Startup requires short single-line commands in existing local folders.",
            );
        }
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
            && self.open_copy(&project, window, cx).is_none()
        {
            self.recently_closed.push(project);
        }
    }

    fn open_copy(
        &mut self,
        project: &Project,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<HashMap<u32, EntityId>> {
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
            return None;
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
        Some(panes)
    }

    /// A new tab in a recent project. It only starts a shell there.
    pub(super) fn open_project_folder(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = path.clone();
        let exists = cx.background_spawn(async move { folder.is_dir() });
        cx.spawn_in(window, async move |this, cx| {
            let exists = exists.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if exists {
                    this.open_tab_at(path, window, cx);
                } else {
                    crate::recent::check(cx);
                    this.open_project_actions(path, window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn open_project_actions(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_palette("projects:", window, cx);
        if let Some((palette, _)) = &self.palette {
            palette.update(cx, |palette, cx| palette.show_project(&path, window, cx));
        }
    }

    /// Choose where a moved project folder is now.
    pub(super) fn locate_project(
        &mut self,
        from: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(to) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                crate::recent::relocate(&this.data_dir, from, to, cx);
                crate::recent::check(cx);
            });
        })
        .detach();
    }

    /// Remember which saved workspace goes with these projects.
    fn associate_projects(&self, folders: Vec<PathBuf>, workspace: &str, cx: &mut Context<Self>) {
        for folder in folders {
            crate::recent::visit(&self.data_dir, folder, Some(workspace.to_owned()), true, cx);
        }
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
        let folders: Vec<PathBuf> = project.directories.values().cloned().collect();
        let workspace = name.clone();
        let task = cx.background_spawn(async move { project.save(&data, &name) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if result.is_ok() {
                    this.associate_projects(folders, &workspace, cx);
                }
                this.error = result.err();
                cx.notify();
            });
        })
        .detach();
    }

    fn start_project(
        &mut self,
        project: Project,
        panes: HashMap<u32, EntityId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut services = Vec::new();
        for (id, command) in project.drafts {
            let Some(&pane) = panes.get(&id) else {
                self.error = Some(INVALID);
                cx.notify();
                return;
            };
            services.push((pane, project.directories[&id].clone(), command));
        }
        let tab = &self.tabs[self.active_tab];
        let tab_id = tab.id;
        let name = tab.name.clone().unwrap_or_default();
        let order = tab.layout.panes();
        services.sort_by_key(|(id, _, _)| order.iter().position(|pane| pane == id));
        let targets = move |ws: &Workspace, cx: &App| {
            let tab = ws.tabs.get(ws.active_tab)?;
            if tab.id != tab_id
                || tab.maximized
                || ws.ssh_page.is_some()
                || ws.network_visible
                || ws.notes_visible
                || ws.database_visible
                || ws.dashboard.is_some()
                || ws.monitor_visible
                || ws.docker_visible
            {
                return None;
            }
            let ids = tab.layout.panes();
            services
                .iter()
                .map(|(id, dir, command)| {
                    let view = ws.views.get(id)?;
                    let pane = view.pane.read(cx);
                    let number = ids.iter().position(|pane| pane == id)? + 1;
                    if view.preview.read(cx).covers_terminal(cx)
                        || pane.in_ssh()
                        || pane.composer_draft(cx).as_ref() != Some(command)
                        || view.local_directory(cx).as_ref() != Some(dir)
                    {
                        return None;
                    }
                    Some((number, *id, command.clone(), pane.broadcast_target()?))
                })
                .collect::<Option<Vec<_>>>()
        };
        cx.spawn_in(window, async move |this, cx| {
            // Wait for shell integration, never send input just because a timer elapsed.
            let mut attempts = 100;
            let plan = loop {
                let Ok(current) = this.update(cx, |ws, cx| {
                    if ws
                        .tabs
                        .get(ws.active_tab)
                        .is_none_or(|tab| tab.id != tab_id)
                    {
                        return Err(());
                    }
                    let ready = targets(ws, cx);
                    if ready.is_none() && attempts == 0 {
                        ws.error = Some(
                            "Project Startup stopped. Check shell readiness, folders and drafts.",
                        );
                        cx.notify();
                        return Err(());
                    }
                    Ok(ready)
                }) else {
                    return;
                };
                match current {
                    Ok(Some(plan)) => break plan,
                    Ok(None) => (),
                    Err(()) => return,
                }
                attempts -= 1;
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            };
            let detail = plan
                .iter()
                .map(|(number, _, command, (_, _, label))| {
                    let pane = tf("Pane {0}", &[&number.to_string()]);
                    format!("{pane} · {label}\n{command}")
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            let Ok(answer) = this.update_in(cx, |_, window, cx| {
                window.prompt(
                    PromptLevel::Warning,
                    &tf("Start project “{0}”?", &[&name]),
                    Some(&detail),
                    &[t("Cancel"), t("Start project")],
                    cx,
                )
            }) else {
                return;
            };
            if answer.await != Ok(1) {
                return;
            }
            let _ = this.update_in(cx, |ws, window, cx| {
                if targets(ws, cx).as_ref() != Some(&plan) {
                    ws.error = Some("Project Startup cancelled because a pane or command changed.");
                    cx.notify();
                    return;
                }
                ws.error = None;
                for (_, id, command, target) in plan {
                    if !ws.views[&id].pane.update(cx, |pane, cx| {
                        pane.broadcast_once(&command, target, true, window, cx)
                    }) {
                        ws.error =
                            Some("Project Startup stopped. Check each pane before retrying.");
                        break;
                    }
                }
                ws.focus(ws.tabs[ws.active_tab].active, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_project(
        &mut self,
        name: String,
        startup: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let data = self.data_dir.clone();
        let workspace = name.clone();
        let task = cx.background_spawn(async move {
            let project = Project::load(&data, &name)?;
            if startup {
                project.validate_startup()?;
            }
            Ok(project)
        });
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
                let Some(panes) = this.open_copy(&project, window, cx) else {
                    return;
                };
                let folders = project.directories.values().cloned().collect();
                this.associate_projects(folders, &workspace, cx);
                if startup {
                    this.error = None;
                    this.tabs[this.active_tab].maximized = false;
                    this.start_project(project, panes, window, cx);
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
pub(super) mod tests {
    use super::{DataDir, LIMIT, Project, names, saved};

    pub(in crate::workspace) fn split() -> rakit_core::layout::Workspace {
        serde_json::from_value(serde_json::json!({
            "tabs":[{"id":1,"activePane":2,"layout":{"kind":"split","id":4,"axis":"x","ratio":0.4,
                "first":{"kind":"pane","id":2},"second":{"kind":"pane","id":3}}}],
            "activeTab":1, "sshHosts":{}
        }))
        .unwrap()
    }

    pub(in crate::workspace) fn setup(cx: &mut gpui::TestAppContext, data: &DataDir) {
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

    #[test]
    fn project_startup_requires_local_folders_and_safe_drafts() {
        let mut project = Project::default();
        assert!(project.validate_startup().is_err());
        project.drafts.insert(2, "make dev".into());
        assert!(project.validate_startup().is_err());
        project.directories.insert(2, "/project".into());
        assert!(project.validate_startup().is_ok());
        project.hosts.insert(2, Default::default());
        assert!(project.validate_startup().is_err());
        project.hosts.clear();
        project.drafts.insert(2, "first\nsecond".into());
        assert!(project.validate_startup().is_err());
    }

    #[gpui::test]
    fn project_startup_confirms_distinct_saved_commands(cx: &mut gpui::TestAppContext) {
        use super::{Sessions, Workspace, state};
        use std::{
            cell::RefCell,
            rc::Rc,
            time::{Duration, Instant},
        };

        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        setup(cx, &data);
        let dirs = ["one", "two"].map(|name| root.path().canonicalize().unwrap().join(name));
        let mut project = Project {
            layout: split(),
            ..Default::default()
        };
        for (id, dir) in [2, 3].into_iter().zip(&dirs) {
            std::fs::create_dir(dir).unwrap();
            let command = format!("printf {id} >> proof");
            saved::save(
                &data,
                &saved::SavedCommand {
                    name: format!("service {id}"),
                    command: command.clone(),
                    ..Default::default()
                },
            )
            .unwrap();
            project.directories.insert(id, dir.clone());
            project.drafts.insert(id, command);
        }
        project.save(&data, "Services").unwrap();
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
        let deadline = Instant::now() + Duration::from_secs(35);
        let wait = |cx: &mut gpui::VisualTestContext| {
            cx.executor().advance_clock(Duration::from_millis(10));
            cx.run_until_parked();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        };
        for attempt in 0..3 {
            view.update_in(cx, |ws, window, cx| {
                ws.open_palette("project startup services", window, cx)
            });
            cx.run_until_parked();
            cx.simulate_keystrokes("enter");
            while !cx.has_pending_prompt() {
                wait(cx);
                view.read_with(cx, |ws, _| assert_eq!(ws.error, None));
            }
            assert!(dirs.iter().all(|d| !d.join("proof").exists()));
            if attempt == 1 {
                view.update_in(cx, |ws, window, cx| {
                    let pane = ws.tabs[ws.active_tab].layout.panes()[1];
                    ws.views[&pane]
                        .pane
                        .update(cx, |pane, cx| pane.set_draft("true", window, cx));
                });
            }
            cx.simulate_prompt_answer(if attempt == 0 {
                "Cancel"
            } else {
                "Start project"
            });
            cx.run_until_parked();
            if attempt < 2 {
                view.read_with(cx, |ws, cx| {
                    assert_eq!(ws.error.is_some(), attempt == 1);
                    let pane = ws.tabs[ws.active_tab].layout.panes()[0];
                    assert_eq!(
                        ws.views[&pane].pane.read(cx).composer_draft(cx).as_deref(),
                        Some("printf 2 >> proof")
                    );
                });
                view.update(cx, |ws, _| ws.error = None);
            }
        }
        while !dirs.iter().zip([b"2", b"3"]).all(|(dir, expected)| {
            std::fs::read(dir.join("proof")).is_ok_and(|bytes| bytes == expected)
        }) {
            wait(cx);
        }
        cx.update(|_, cx| sessions.borrow_mut().shutdown(cx).detach());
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
        let dirs = ["one", "two"].map(|name| root.path().canonicalize().unwrap().join(name));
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
            ws.open_project("Local".into(), false, window, cx)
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
                assert!(ws.open_copy(&copy, window, cx).is_some());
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
