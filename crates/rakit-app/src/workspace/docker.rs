//! The Docker page inside the workspace.

use super::Workspace;
use gpui::*;
use std::path::PathBuf;

impl Workspace {
    /// Docker is polled only while the page is on a visible window.
    pub(super) fn sync_docker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((docker, _)) = &self.docker {
            let (open, visible) = (self.docker_visible, window.is_visible());
            docker.update(cx, |docker, cx| docker.set_state(open, visible, cx));
        }
    }

    fn create_docker(
        &mut self,
        program: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.docker.is_some() {
            return;
        }
        let view = cx.new(|cx| crate::docker::DockerView::new(program, cx));
        let closed = cx.subscribe_in(
            &view,
            window,
            |this, _, _: &crate::docker::Close, window, cx| this.close_docker(window, cx),
        );
        let shell = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &crate::docker::OpenShell, window, cx| {
                this.open_program_tab(event, window, cx);
            },
        );
        self.docker = Some((view, [closed, shell]));
    }

    pub(super) fn open_docker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dashboard(window, cx);
        self.close_monitor(window, cx);
        self.close_network(window, cx);
        self.close_notes(window, cx);
        self.close_database(window, cx);
        self.hide_ssh(window, cx);
        self.create_docker(None, window, cx);
        self.docker_visible = true;
        self.sync_docker(window, cx);
        if let Some((docker, _)) = &self.docker {
            let focus = docker.read(cx).focus_handle();
            focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn close_docker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.docker_visible {
            self.docker_visible = false;
            self.sync_docker(window, cx);
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// A terminal tab that runs one program with its argv, such as a container shell.
    fn open_program_tab(
        &mut self,
        shell: &crate::docker::OpenShell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let program = (shell.program.clone(), shell.args.clone());
        if let Some(pane) = self.spawn_session_inner(None, None, false, Some(program), window, cx) {
            self.show_new_tab(pane, Some(shell.title.clone()), window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Sessions, Workspace, state};
    use crate::{
        docker::tests::{fake, setup, wait},
        workspace::OpenNetwork,
    };
    use rakit_core::DataDir;
    use std::{cell::RefCell, rc::Rc};

    #[gpui::test]
    fn the_page_opens_a_container_shell_tab_and_pauses_when_hidden(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        setup(cx);
        let program = fake(root.path());
        let sessions = Rc::new(RefCell::new(Sessions::default()));
        let (workspace, cx) = cx.add_window_view(|window, cx| {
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
        workspace.update_in(cx, |ws, window, cx| {
            ws.create_docker(Some(program), window, cx);
            ws.open_docker(window, cx);
        });
        cx.run_until_parked();
        let docker = workspace.read_with(cx, |ws, _| {
            assert!(ws.docker_visible);
            ws.docker.as_ref().unwrap().0.clone()
        });

        cx.dispatch_action(OpenNetwork);
        workspace.read_with(cx, |ws, _| {
            assert!(!ws.docker_visible && ws.network_visible);
        });
        workspace.update_in(cx, |ws, window, cx| ws.open_docker(window, cx));
        cx.run_until_parked();

        let tabs = workspace.read_with(cx, |ws, _| ws.tabs.len());
        docker.update(cx, |_, cx| {
            cx.emit(crate::docker::OpenShell {
                program: root.path().join("docker"),
                args: ["--context", "test", "exec", "x"].map(String::from).into(),
                title: "web · test".into(),
            });
        });
        cx.run_until_parked();
        let pane = workspace.read_with(cx, |ws, _| {
            assert!(!ws.docker_visible);
            assert_eq!(ws.tabs.len(), tabs + 1);
            let tab = &ws.tabs[ws.active_tab];
            assert_eq!(tab.name.as_deref(), Some("web · test"));
            ws.views[&tab.active].pane.clone()
        });
        wait(cx, |cx| {
            pane.read_with(cx, |pane, _| !pane.session_busy())
                && std::fs::read_to_string(root.path().join("calls"))
                    .unwrap()
                    .contains("--context test exec x")
        });
        cx.update(|_, cx| sessions.borrow_mut().shutdown(cx).detach());
    }
}
