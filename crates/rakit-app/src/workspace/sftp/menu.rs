use super::*;

impl SftpView {
    /// Open the context menu; `name` is the row under the pointer, `blank` the empty area.
    pub(super) fn open_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        name: Option<&str>,
        blank: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel_busy(index) || self.panels[index].directory.is_none() {
            return;
        }
        let panel = &mut self.panels[index];
        if let Some(name) = name {
            if !panel.selected.contains(name) {
                panel.selected = HashSet::from([name.to_owned()]);
                panel.anchor = Some(name.to_owned());
            }
            panel.cursor = Some(name.to_owned());
        } else if blank {
            panel.selected.clear();
            panel.anchor = None;
            panel.cursor = None;
        }
        let epoch = panel.epoch;
        let names = panel.items();
        panel.list.focus(window, cx);
        #[cfg(target_os = "macos")]
        let Some(native_view) = crate::notes::native_menu::view(window) else {
            return;
        };
        let revision = self.gesture_revision;
        let mut commands = Vec::new();
        let mut items = Vec::new();
        let mut add = |label, enabled, command, separate| {
            use crate::notes::native_menu::Item;
            if separate {
                items.push(Item::Separator);
            }
            items.push(Item::Action(
                SharedString::from(label),
                enabled,
                commands.len(),
            ));
            commands.push(command);
        };
        add(
            self.transfer_label(index),
            self.connected() && self.panels[index].can_transfer(&names),
            MenuCommand::Act(Action::Transfer),
            false,
        );
        add(t("New folder"), true, MenuCommand::Act(Action::Mkdir), true);
        add(
            t("Rename"),
            names.len() == 1,
            MenuCommand::Act(Action::Rename),
            false,
        );
        add(
            t("Delete"),
            !names.is_empty(),
            MenuCommand::Act(Action::Delete),
            false,
        );
        if self.is_remote(index) {
            add(t("Disconnect"), true, MenuCommand::Disconnect, true);
        }
        add(t("Refresh"), true, MenuCommand::Refresh, true);

        cx.spawn_in(window, async move |view, cx| {
            #[cfg(target_os = "macos")]
            let selected_item = crate::notes::native_menu::popup(&native_view, position, &items);
            #[cfg(target_os = "linux")]
            let selected_item = crate::notes::native_menu::popup(cx, position, &items).await;
            if let Some(choice) = selected_item {
                let _ = view.update_in(cx, |view, window, cx| {
                    if !view.visible
                        || view.modal.is_some()
                        || view.panel_busy(index)
                        || view.panels[index].epoch != epoch
                        || view.gesture_revision != revision
                    {
                        return;
                    }
                    match commands[choice] {
                        MenuCommand::Act(action) => {
                            view.act(index, action, names, None, window, cx)
                        }
                        MenuCommand::Disconnect => view.disconnect(index, cx),
                        MenuCommand::Refresh => view.refresh(index, cx),
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
}
