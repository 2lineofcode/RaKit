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
        let tabs = self
            .tabs
            .iter()
            .map(|tab| (tab.id, self.title(tab, cx)))
            .collect();
        let cwd = self
            .current_cwd(cx)
            .and_then(|cwd| cwd.into_os_string().into_string().ok());
        let palette = cx.new(|cx| Palette::new(prefix, tabs, cwd, window, cx));
        let events = cx.subscribe_in(&palette, window, |this, _, event, window, cx| {
            let choice = match event {
                Event::Choose(choice) => Some(choice.clone()),
                Event::Close => None,
            };
            this.palette = None;
            if let Some(tab) = this.tabs.get(this.active_tab) {
                this.focus(tab.active, window, cx);
            }
            if let Some(choice) = choice {
                this.run_choice(choice, window, cx);
            }
        });
        self.palette = Some((palette, events));
        cx.notify();
    }

    fn run_choice(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self
            .tabs
            .get(self.active_tab)
            .map(|tab| self.views[&tab.active].pane.clone());
        match choice {
            Choice::Tab(id) => {
                if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
                    self.select_tab(index, window, cx);
                }
            }
            Choice::Insert(command) => {
                if let Some(pane) = pane {
                    pane.update(cx, |pane, cx| pane.insert_command(&command, window, cx));
                }
            }
            // As in RaKit, only the preview opens; the Explorer stays as it was.
            Choice::File(path) => {
                let root = self
                    .current_cwd(cx)
                    .and_then(|cwd| cwd.into_os_string().into_string().ok());
                if let Some(root) = root {
                    let preview = self.explorer.read(cx).preview.clone();
                    preview.update(cx, |preview, cx| preview.open(root, path, window, cx));
                }
            }
            Choice::Settings(destination, tab) => {
                self.open_settings(window, cx);
                if let Some((panel, _)) = &self.settings {
                    panel.update(cx, |panel, cx| panel.show(destination, tab, cx));
                }
            }
            Choice::Action(name) => match name {
                "settings" => self.open_settings(window, cx),
                "new-tab" => self.new_tab(window, cx),
                "split-right" => self.split(Axis::Horizontal, window, cx),
                "split-down" => self.split(Axis::Vertical, window, cx),
                "maximize" => self.toggle_maximize(cx),
                "explorer" => self.toggle_explorer(window, cx),
                "git-changes" => self.toggle_git(window, cx),
                "ssh" => self.open_ssh(window, cx),
                "find" => {
                    if let Some(pane) = pane {
                        pane.update(cx, |pane, cx| pane.toggle_find(window, cx));
                    }
                }
                "clear" => {
                    if let Some(pane) = pane {
                        pane.update(cx, |pane, cx| pane.clear(cx));
                    }
                }
                _ => {}
            },
        }
    }
}
