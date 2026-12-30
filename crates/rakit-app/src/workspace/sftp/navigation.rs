use super::*;

impl SftpView {
    pub(super) fn toggle_filter(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &mut self.panels[index];
        panel.filtering = !panel.filtering;
        if panel.filtering {
            panel.query.focus_handle(cx).focus(window, cx);
        } else {
            panel
                .query
                .update(cx, |query, cx| query.set_value("", window, cx));
            panel.filter_toggle.focus(window, cx);
        }
        self.arrange(index, cx);
    }

    pub(super) fn open_filter(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_some() {
            return;
        }
        if !self.panels[index].filtering {
            self.toggle_filter(index, window, cx);
        } else {
            self.panels[index].query.focus_handle(cx).focus(window, cx);
        }
    }

    pub(super) fn toggle_hidden(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.panels[index].directory.is_some() {
            self.panels[index].hidden ^= true;
            self.arrange(index, cx);
        }
    }

    pub(super) fn sort_by(&mut self, index: usize, sort: Sort, cx: &mut Context<Self>) {
        let panel = &mut self.panels[index];
        if panel.sort == sort {
            panel.descending ^= true;
        } else {
            panel.sort = sort;
            panel.descending = false;
        }
        self.arrange(index, cx);
    }

    /// Apply a click or selection key on `name`.
    pub(super) fn choose(&mut self, index: usize, name: &str, toggle: bool, range: bool) {
        let panel = &mut self.panels[index];
        let next = model::selection(
            &panel.names(),
            &panel.selected,
            name,
            panel.anchor.as_deref(),
            toggle,
            range,
        );
        panel.selected = next;
        panel.cursor = Some(name.to_owned());
        if !range {
            panel.anchor = Some(name.to_owned());
        }
    }

    /// Enter or double click: open a folder, or prepare a file transfer.
    pub(super) fn open_entry(
        &mut self,
        index: usize,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &self.panels[index];
        let Some(directory) = panel.directory.clone() else {
            return;
        };
        let Some(entry) = directory.entries.iter().find(|entry| entry.name == name) else {
            return;
        };
        match entry.kind.as_str() {
            "folder" => self.navigate(index, model::join(&directory.path, name), cx),
            "file" => {
                let names = if panel.selected.contains(name) {
                    panel.items()
                } else {
                    vec![name.to_owned()]
                };
                self.act(index, Action::Transfer, names, None, window, cx);
            }
            _ => {}
        }
    }

    pub(super) fn list_key(
        &mut self,
        index: usize,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel_busy(index) || self.modal.is_some() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let command = modifiers.platform || modifiers.control;
        let panel = &self.panels[index];
        let cursor = panel.cursor.clone();
        if command && key == "a" {
            let names: HashSet<String> = panel.names().into_iter().map(str::to_owned).collect();
            self.panels[index].selected = names;
        } else if (!modifiers.modified() && key == "f2")
            || (modifiers.platform
                && !modifiers.alt
                && !modifiers.control
                && !modifiers.shift
                && matches!(key, "backspace" | "delete"))
        {
            let action = if key == "f2" {
                Action::Rename
            } else {
                Action::Delete
            };
            let items = panel.items();
            self.act(index, action, items, None, window, cx);
        } else if key == "enter" && !modifiers.modified() {
            let Some(name) = cursor else { return };
            self.open_entry(index, &name, window, cx);
        } else if key == "space" {
            let Some(name) = cursor else { return };
            self.choose(index, &name, true, false);
        } else {
            let names = panel.names();
            if names.is_empty() {
                return;
            }
            let at = cursor
                .as_ref()
                .and_then(|cursor| names.iter().position(|name| name == cursor));
            let next = match key {
                "up" => at.map_or(0, |at| at.saturating_sub(1)),
                "down" => at.map_or(0, |at| (at + 1).min(names.len() - 1)),
                "home" => 0,
                "end" => names.len() - 1,
                _ => return,
            };
            let name = names[next].to_owned();
            if panel.anchor.is_none() {
                self.panels[index].anchor = Some(cursor.unwrap_or_else(|| name.clone()));
            }
            self.choose(index, &name, command, modifiers.shift);
            self.panels[index]
                .scroll
                .scroll_to_item(next, ScrollStrategy::Nearest);
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// F6 moves the keyboard to the other panel without touching its selection.
    pub(super) fn switch_panel(
        &mut self,
        from: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let other = &mut self.panels[1 - from];
        if other.rows.is_empty() || other.loading {
            if other.filtering {
                other.filter_toggle.focus(window, cx);
            } else {
                other.identity.focus(window, cx);
            }
        } else {
            let names = other.names();
            let previous = other
                .cursor
                .as_deref()
                .and_then(|cursor| names.iter().position(|name| *name == cursor));
            let row = previous
                .filter(|&row| other.selected.contains(names[row]))
                .or_else(|| {
                    names
                        .iter()
                        .rposition(|name| other.selected.contains(*name))
                })
                .or(previous)
                .unwrap_or(0);
            other.cursor = Some(names[row].to_owned());
            other.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            other.list.focus(window, cx);
        }
        cx.notify();
    }
}
