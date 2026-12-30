use super::*;

impl Explorer {
    /// The rows on screen, top to bottom.
    fn shown(&self) -> Vec<Entry> {
        fn walk(explorer: &Explorer, folder: &str, rows: &mut Vec<Entry>) {
            for entry in explorer.visible_entries(folder) {
                rows.push(entry.clone());
                if entry.is_dir && explorer.expanded.contains(&entry.path) {
                    walk(explorer, &entry.path, rows);
                }
            }
        }
        let mut rows: Vec<Entry> = self.root_entry().into_iter().collect();
        if let Some(root) = &self.root {
            walk(self, root, &mut rows);
        }
        rows
    }

    /// Arrows, Enter and Escape on the focused tree, as in RaKit.
    pub(super) fn tree_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = &event.keystroke;
        if keys.modifiers.platform {
            match keys.key.as_str() {
                "f" => {
                    cx.stop_propagation();
                    self.set_finding(true, window, cx);
                }
                "." => {
                    cx.stop_propagation();
                    if self.selected.is_some() {
                        self.menu = Some(point(px(40.), px(120.)));
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }
        if keys.modifiers.control || keys.modifiers.alt {
            return;
        }
        let rows = if self.finding && !self.find.read(cx).value().trim().is_empty() {
            self.found
                .as_ref()
                .map(|found| found.entries.clone())
                .unwrap_or_default()
        } else {
            self.shown()
        };
        let at = self
            .selected
            .as_ref()
            .and_then(|chosen| rows.iter().position(|row| row.path == chosen.path));
        let chosen = at.and_then(|at| rows.get(at)).cloned();
        let last = rows.len().saturating_sub(1);
        let to = match keys.key.as_str() {
            "down" => Some(at.map_or(0, |at| (at + 1).min(last))),
            "up" => Some(at.map_or(0, |at| at.saturating_sub(1))),
            "home" => Some(0),
            "end" => Some(last),
            "escape" => {
                cx.stop_propagation();
                if self.finding {
                    self.set_finding(false, window, cx);
                } else {
                    cx.emit(Event::Close);
                }
                return;
            }
            "enter" | "space" | "left" | "right" => None,
            _ => return,
        };
        cx.stop_propagation();
        if let Some(to) = to {
            if let Some(entry) = rows.get(to).cloned() {
                self.scroll.scroll_to_item(to);
                self.select(entry, cx);
            }
            return;
        }
        let Some(entry) = chosen else {
            return;
        };
        let root = self.root.as_deref() == Some(entry.path.as_str());
        let open = root || self.expanded.contains(&entry.path);
        match keys.key.as_str() {
            "right" if entry.is_dir && !entry.symlink && !open => {
                self.toggle_folder(entry.path, window, cx);
            }
            "right" if entry.is_dir => {
                let child = rows.get(at.unwrap_or_default() + 1).cloned();
                if let Some(child) =
                    child.filter(|child| Path::new(&child.path).starts_with(&entry.path))
                {
                    self.scroll.scroll_to_item(at.unwrap_or_default() + 1);
                    self.select(child, cx);
                }
            }
            "left" if entry.is_dir && open && !root => {
                self.toggle_folder(entry.path, window, cx);
            }
            "left" => {
                let parent = Path::new(&entry.path)
                    .parent()
                    .and_then(|parent| rows.iter().position(|row| Path::new(&row.path) == parent));
                if let Some(at) = parent {
                    self.scroll.scroll_to_item(at);
                    self.select(rows[at].clone(), cx);
                }
            }
            "enter" | "space" if entry.is_dir && !entry.symlink && !root => {
                self.toggle_folder(entry.path, window, cx);
            }
            "enter" | "space" if !entry.is_dir && !entry.symlink => {
                self.open_file(entry.path, window, cx)
            }
            _ => {}
        }
    }
}
