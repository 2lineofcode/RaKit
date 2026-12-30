//! Page transitions, focus and lazy initialization of workspace tools.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Terminal,
    Dashboard,
    Docker,
    Monitor,
    Database,
    Notes,
    Network,
    /// The tab and pane covered by SSH, if a terminal is open.
    Ssh(Option<(u32, EntityId)>),
}

impl Workspace {
    pub(super) fn toggle_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.ignores_shortcut(cx) {
            return;
        }
        if self.page == page {
            return self.switch_page(Page::Terminal, window, cx);
        }
        match page {
            Page::Terminal => self.switch_page(Page::Terminal, window, cx),
            Page::Dashboard => self.open_dashboard(window, cx),
            Page::Docker => self.open_docker(window, cx),
            Page::Monitor => self.open_monitor(window, cx),
            Page::Database => self.open_database(window, cx),
            Page::Notes => self.open_notes(window, cx),
            Page::Network => self.open_network(window, cx),
            Page::Ssh(_) => self.open_ssh(window, cx),
        }
    }

    pub(super) fn switch_page(&mut self, next: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == next {
            return;
        }
        let previous = std::mem::replace(&mut self.page, next);
        match previous {
            Page::Terminal => {}
            Page::Dashboard => self.dashboard = None,
            Page::Docker => self.sync_docker(window, cx),
            Page::Monitor => {
                if let Some((monitor, _)) = &self.monitor {
                    monitor.update(cx, |monitor, cx| monitor.set_visible(false, window, cx));
                }
            }
            Page::Database => {
                if let Some(database) = &self.database {
                    database.update(cx, |database, cx| database.dismiss_sql_ai(cx));
                }
            }
            Page::Notes => {
                if let Some((notes, _)) = &self.notes {
                    notes.update(cx, |notes, cx| notes.set_visible(false, window, cx));
                }
            }
            Page::Network => self
                .network
                .0
                .update(cx, |tools, cx| tools.set_visible(false, window, cx)),
            Page::Ssh(_) => {
                if let Some(vault) = &self.ssh {
                    vault.update(cx, |vault, cx| vault.set_visible(false, window, cx));
                }
            }
        }
        if next == Page::Terminal {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    /// A delayed close from a hidden view must not dismiss the current page.
    pub(super) fn close_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == page {
            self.switch_page(Page::Terminal, window, cx);
        }
    }

    /// SSH follows its anchor until the tab or pane actually changes.
    pub(super) fn show_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.page, Page::Ssh(_)) {
            self.switch_page(Page::Terminal, window, cx);
        }
    }

    pub(super) fn open_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_page(Page::Network, window, cx);
        self.network.0.update(cx, |tools, cx| {
            tools.set_visible(true, window, cx);
            tools.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn open_database(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_page(Page::Database, window, cx);
        let data = &self.data_dir;
        let database = self.database.get_or_insert_with(|| {
            let saved = self.ui_state.database.clone();
            let database = cx.new(|cx| {
                let mut view = crate::database::DatabaseView::new(data, cx);
                view.restore_view(saved);
                view
            });
            cx.observe(&database, |workspace, _, cx| workspace.persist_ui(cx))
                .detach();
            database
        });
        database.read(cx).focus_handle().clone().focus(window, cx);
        cx.notify();
    }

    /// ⌘W and ⇧⌘W over a page act on that page, never on the terminal it
    /// covers. False when the terminal is what's showing.
    pub(super) fn close_in_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.page {
            Page::Terminal | Page::Ssh(_) => return false,
            Page::Database => self.close_database_tab(window, cx),
            Page::Notes
                if self
                    .notes
                    .as_ref()
                    .is_some_and(|(notes, _)| notes.read(cx).dialog_open()) => {}
            _ => self.switch_page(Page::Terminal, window, cx),
        }
        true
    }

    /// ⌘W closes the active database tab, then leaves the empty page.
    fn close_database_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .database
            .as_ref()
            .is_some_and(|database| database.read(cx).dialog_open())
        {
            return;
        }
        let closed = self
            .database
            .as_ref()
            .is_some_and(|database| database.update(cx, |database, cx| database.close_active(cx)));
        if !closed {
            self.close_page(Page::Database, window, cx);
        }
    }

    pub(super) fn open_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_page(Page::Notes, window, cx);
        let notes = match &self.notes {
            Some((notes, _)) => notes.clone(),
            None => {
                let data = self.data_dir.clone();
                let saved = self.ui_state.notes.clone();
                let notes = cx.new(|cx| {
                    let mut view = crate::notes::NotesView::new(&data, window, cx);
                    if let Some(saved) = saved {
                        view.restore_view(saved, cx);
                    }
                    view
                });
                cx.observe(&notes, |workspace, _, cx| workspace.persist_ui(cx))
                    .detach();
                let events =
                    cx.subscribe_in(&notes, window, |this, _, event, window, cx| match event {
                        crate::notes::Event::Saved => {
                            this.closing = false;
                            this.request_quit(window, cx);
                        }
                        crate::notes::Event::Command(command) => {
                            let inserted = this
                                .tabs
                                .get(this.active_tab)
                                .and_then(|tab| this.views.get(&tab.active))
                                .is_some_and(|view| {
                                    view.pane.update(cx, |pane, cx| {
                                        pane.composer_empty(cx)
                                            && pane.insert_saved(command, true, window, cx).is_ok()
                                    })
                                });
                            if inserted {
                                this.close_page(Page::Notes, window, cx);
                            } else if let Some((notes, _)) = &this.notes {
                                notes.update(cx, |notes, cx| notes.command_unavailable(cx));
                            }
                        }
                        crate::notes::Event::SaveFailed => this.confirm_quit_unsaved(window, cx),
                    });
                self.notes = Some((notes.clone(), events));
                notes
            }
        };
        notes.update(cx, |notes, cx| {
            notes.set_visible(true, window, cx);
            notes.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_notes(window, cx);
        if let Some((notes, _)) = &self.notes {
            notes.update(cx, |notes, cx| notes.new_note(window, cx));
        }
    }

    pub(super) fn open_note(
        &mut self,
        path: Vec<String>,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_notes(window, cx);
        if let Some((notes, _)) = &self.notes {
            notes.update(cx, |notes, cx| notes.open_note(path, title, window, cx));
        }
    }

    #[cfg(target_os = "macos")]
    pub fn menu_bar_data(&self) -> DataDir {
        self.data_dir.clone()
    }

    #[cfg(target_os = "macos")]
    pub fn menu_bar_ping(&self, cx: &App) -> std::sync::Arc<rakit_network::ping::Ping> {
        self.network.0.read(cx).ping(cx)
    }

    #[cfg(target_os = "macos")]
    pub fn open_menu_bar_workspace(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index.is_some() {
            self.settings = None;
            self.palette = None;
        }
        match index {
            Some(1) => {
                self.open_network(window, cx);
                self.network
                    .0
                    .update(cx, |tools, cx| tools.show_tab(0, window, cx));
            }
            Some(2) => self.open_ssh(window, cx),
            Some(3) => self.open_notes(window, cx),
            _ => {}
        }
    }

    pub(super) fn open_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.switch_page(Page::Monitor, window, cx);
        if self.monitor.is_none() {
            let data = self.data_dir.clone();
            let sort = self.ui_state.monitor_sort;
            let monitor = cx.new(|cx| {
                let mut view = crate::system_monitor::Monitor::new(data, window, cx);
                view.restore_sort(sort);
                view
            });
            cx.observe(&monitor, |workspace, _, cx| workspace.persist_ui(cx))
                .detach();
            let events = cx.subscribe_in(
                &monitor,
                window,
                |this, _, _: &crate::system_monitor::Close, window, cx| {
                    this.close_page(Page::Monitor, window, cx);
                },
            );
            self.monitor = Some((monitor, events));
        }
        if let Some((monitor, _)) = &self.monitor {
            monitor.update(cx, |monitor, cx| {
                monitor.set_visible(true, window, cx);
                monitor.focus_page(window, cx);
            });
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{OpenDatabase, OpenNetwork, OpenNotes, Page, test_support};
    use gpui::TestAppContext;

    #[gpui::test]
    fn switching_pages_ignores_a_late_close_from_the_previous_view(cx: &mut TestAppContext) {
        let (harness, view, cx) = test_support::open(cx);
        cx.dispatch_action(OpenNetwork);
        cx.dispatch_action(OpenDatabase);
        view.update_in(cx, |ws, window, cx| {
            assert_eq!(ws.page, Page::Database);
            ws.close_page(Page::Network, window, cx);
            assert_eq!(ws.page, Page::Database);
        });
        cx.dispatch_action(OpenNotes);
        assert_eq!(view.read_with(cx, |ws, _| ws.page), Page::Notes);
        cx.dispatch_action(OpenNotes);
        assert_eq!(view.read_with(cx, |ws, _| ws.page), Page::Terminal);
        harness.close(cx);
    }
}
