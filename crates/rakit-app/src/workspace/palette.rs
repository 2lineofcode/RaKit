//! Opening the Command Palette and carrying out its choice.

use super::{ClosePane, Maximize, NewTab, SplitDown, SplitRight, Workspace};
use crate::palette::{Choice, Event, Palette};
use gpui::{prelude::*, *};

impl Workspace {
    pub(super) fn open_palette(
        &mut self,
        prefix: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self
            .tabs
            .get(self.active_tab)
            .and_then(|tab| self.views.get(&tab.active))
            .map(|view| view.pane.read(cx));
        let remote = pane.and_then(|pane| pane.remote_tools());
        let cwd = remote
            .as_ref()
            .map(|target| target.cwd().to_owned())
            .or_else(|| pane.filter(|pane| !pane.in_ssh())?.shell_context().cwd);
        let palette =
            cx.new(|cx| Palette::new(self.data_dir.clone(), prefix, cwd, remote, window, cx));
        let events = cx.subscribe_in(&palette, window, |this, _, event, window, cx| {
            let choice = match event {
                Event::Choose(choice) => Some(choice.clone()),
                Event::Close => None,
            };
            this.palette = None;
            if let Some(dashboard) = &this.dashboard {
                dashboard.focus(window, cx);
            } else if let Some(tab) = this.tabs.get(this.active_tab) {
                this.focus(tab.active, window, cx);
            }
            if let Some(choice) = choice {
                this.run_choice(choice, window, cx);
            }
        });
        self.palette = Some((palette, events));
        self.refresh_agents(cx);
        cx.notify();
    }

    pub(super) fn run_choice(
        &mut self,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = self
            .tabs
            .get(self.active_tab)
            .map(|tab| self.views[&tab.active].pane.clone());
        match choice {
            Choice::SaveProject(name) => self.save_project(name, cx),
            Choice::OpenProject(name) => self.open_project(name, false, window, cx),
            Choice::StartProject(name) => self.open_project(name, true, window, cx),
            Choice::ProjectFolder(path) => self.open_project_folder(path, window, cx),
            Choice::LocateProject(path) => self.locate_project(path, window, cx),
            Choice::AgentPane(id) => {
                if let Some(index) = self
                    .tabs
                    .iter()
                    .position(|tab| tab.layout.panes().contains(&id))
                {
                    self.hide_ssh(window, cx);
                    self.tabs[index].active = id;
                    self.views[&id]
                        .preview
                        .update(cx, |preview, cx| preview.restore(cx));
                    self.select_tab(index, window, cx);
                }
            }
            Choice::Ssh(id) => self.choose_ssh_host(Some(id), window, cx),
            Choice::Database(id) => {
                self.open_database(window, cx);
                if let Some(database) = &self.database {
                    database.update(cx, |database, cx| database.open_profile(id, window, cx));
                }
            }
            Choice::Note(path, title) => self.open_note(path, title, window, cx),
            Choice::Insert(command, standalone) => {
                if let Some(pane) = pane {
                    self.error = pane
                        .update(cx, |pane, cx| {
                            pane.insert_saved(&command, standalone, window, cx)
                        })
                        .err();
                }
            }
            // As in RaKit, only the preview opens; the Explorer stays as it was.
            Choice::File(path, Some(remote)) => {
                if remote.idle()
                    && pane
                        .as_ref()
                        .and_then(|pane| pane.read(cx).remote_tools())
                        .as_ref()
                        == Some(&remote)
                {
                    let preview = self.explorer.read(cx).preview.clone();
                    preview.update(cx, |preview, cx| {
                        preview.open_remote(remote, path, window, cx)
                    });
                }
            }
            Choice::File(path, None) => {
                let root = self
                    .current_cwd(cx)
                    .and_then(|cwd| cwd.into_os_string().into_string().ok());
                if let Some(root) = root {
                    let preview = self.explorer.read(cx).preview.clone();
                    preview.update(cx, |preview, cx| preview.open(root, path, window, cx));
                }
            }
            Choice::Settings(destination, tab, label) => {
                self.open_settings(window, cx);
                if let Some((panel, _)) = &self.settings {
                    panel.update(cx, |panel, cx| panel.show(destination, tab, label, cx));
                }
            }
            // The drawers open on their own, over the workspace.
            Choice::Themes => {
                self.open_settings(window, cx);
                if let Some((panel, _)) = &self.settings {
                    panel.update(cx, |panel, cx| panel.show_themes(window, cx));
                }
            }
            Choice::Background => {
                self.open_settings(window, cx);
                if let Some((panel, _)) = &self.settings {
                    panel.update(cx, |panel, cx| panel.show_background(window, cx));
                }
            }
            Choice::Action(name) => match name {
                "name-project" => self.open_palette("workspace: ", window, cx),
                "reopen-tab" => self.reopen_tab(window, cx),
                "agent-dashboard" => self.open_dashboard(window, cx),
                "agent-inbox" => self.open_palette("agents:", window, cx),
                "broadcast" => self.broadcast(window, cx),
                "terminal" => {
                    self.close_dashboard(window, cx);
                    self.close_network(window, cx);
                    self.close_notes(window, cx);
                    self.close_database(window, cx);
                    self.close_monitor(window, cx);
                    self.close_docker(window, cx);
                }
                "new-tab" | "split-right" | "split-down" | "maximize-pane" | "close-pane"
                | "sync-scroll" | "zen" => {
                    self.close_dashboard(window, cx);
                    // These act on the terminal, so bring it to the front.
                    self.close_network(window, cx);
                    self.close_notes(window, cx);
                    self.close_database(window, cx);
                    self.close_monitor(window, cx);
                    self.close_docker(window, cx);
                    let action: Box<dyn Action> = match name {
                        "new-tab" => Box::new(NewTab),
                        "split-right" => Box::new(SplitRight),
                        "split-down" => Box::new(SplitDown),
                        "maximize-pane" => Box::new(Maximize),
                        "sync-scroll" => Box::new(super::SyncScroll),
                        "zen" => Box::new(super::ToggleZen),
                        _ => Box::new(ClosePane),
                    };
                    window.dispatch_action(action, cx);
                }
                "floating" => self.toggle_floating(window, cx),
                "notes" => self.open_notes(window, cx),
                "database" => self.open_database(window, cx),
                "new-note" => self.new_note(window, cx),
                "system-monitor" => self.open_monitor(window, cx),
                "docker" => self.open_docker(window, cx),
                "ping" | "trace" | "scan" | "ipscan" | "ports" => {
                    let tab = ["ping", "trace", "scan", "ipscan", "ports"]
                        .iter()
                        .position(|key| *key == name)
                        .unwrap_or(0);
                    self.network
                        .0
                        .clone()
                        .update(cx, |tools, cx| tools.show_tab(tab, window, cx));
                    self.open_network(window, cx);
                }
                "settings" => self.open_settings(window, cx),
                "git-changes" => self.toggle_git(window, cx),
                "ssh" => self.open_ssh(window, cx),
                "new-ssh" => self.choose_ssh_host(None, window, cx),
                _ => {}
            },
        }
    }
}
