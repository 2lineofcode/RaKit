//! Opening the Command Palette and carrying out its choice.

use super::{Axis, Workspace};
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

    fn terminal_action(
        &mut self,
        action: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switch_page(super::Page::Terminal, window, cx);
        // The previous page still owns the dispatch tree until the next frame.
        action(self, window, cx);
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
                self.focus_agent(id, window, cx);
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
            Choice::NameProject => self.open_palette("workspace: ", window, cx),
            Choice::ReopenTab => self.reopen_tab(window, cx),
            Choice::AgentDashboard => self.open_dashboard(window, cx),
            Choice::AgentInbox => self.open_palette("agents:", window, cx),
            Choice::Broadcast => self.broadcast(window, cx),
            Choice::Terminal => self.switch_page(super::Page::Terminal, window, cx),
            Choice::NewTab => self.terminal_action(Self::new_tab, window, cx),
            Choice::SplitRight => self.terminal_action(
                |ws, window, cx| ws.split(Axis::Horizontal, window, cx),
                window,
                cx,
            ),
            Choice::SplitDown => self.terminal_action(
                |ws, window, cx| ws.split(Axis::Vertical, window, cx),
                window,
                cx,
            ),
            Choice::MaximizePane => {
                self.terminal_action(|ws, _, cx| ws.toggle_maximize(cx), window, cx)
            }
            Choice::ClosePane => self.terminal_action(
                |ws, window, cx| ws.request_close(false, window, cx),
                window,
                cx,
            ),
            Choice::SyncScroll => {
                self.terminal_action(|ws, _, cx| ws.toggle_scroll_sync(cx), window, cx)
            }
            Choice::Zen => self.terminal_action(Self::toggle_zen, window, cx),
            Choice::Floating => self.toggle_floating(window, cx),
            Choice::Notes => self.open_notes(window, cx),
            Choice::OpenDatabase => self.open_database(window, cx),
            Choice::NewNote => self.new_note(window, cx),
            Choice::SystemMonitor => self.open_monitor(window, cx),
            Choice::Docker => self.open_docker(window, cx),
            Choice::Network(tab) => {
                self.network
                    .0
                    .update(cx, |tools, cx| tools.show_tab(tab, window, cx));
                self.open_network(window, cx);
            }
            Choice::OpenSettings => self.open_settings(window, cx),
            Choice::GitChanges => self.toggle_git(window, cx),
            Choice::OpenSsh => self.open_ssh(window, cx),
            Choice::NewSsh => self.choose_ssh_host(None, window, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::workspace::{OpenSsh, Page, test_support};

    #[gpui::test]
    fn palette_terminal_leaves_ssh_without_changing_tabs(cx: &mut gpui::TestAppContext) {
        let (harness, view, cx) = test_support::open(cx);
        cx.dispatch_action(OpenSsh);
        let anchor = view.read_with(cx, |ws, _| ws.ssh_anchor());
        view.update_in(cx, |ws, window, cx| {
            assert_eq!(ws.page, Page::Ssh(anchor));
            ws.open_palette("Terminal", window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.read_with(cx, |ws, _| {
            assert!(ws.palette.is_none());
            assert_eq!(ws.page, Page::Terminal);
            assert_eq!(ws.ssh_anchor(), anchor);
        });
        harness.close(cx);
    }

    #[gpui::test]
    fn maximize_from_ssh_shows_the_affected_pane(cx: &mut gpui::TestAppContext) {
        let (harness, view, cx) = test_support::open(cx);
        cx.dispatch_action(crate::workspace::SplitRight);
        test_support::idle(&view, cx);
        cx.dispatch_action(OpenSsh);
        view.update_in(cx, |ws, window, cx| {
            assert!(matches!(ws.page, Page::Ssh(_)));
            ws.open_palette("Maximize Pane", window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        view.read_with(cx, |ws, _| {
            assert_eq!(ws.page, Page::Terminal);
            assert!(ws.tabs[ws.active_tab].maximized);
        });
        harness.close(cx);
    }
}
