use super::*;

impl NotesView {
    pub(super) fn rows(&self, cx: &App) -> Vec<Row> {
        rows(
            &self.notes,
            &self.folders,
            &self.explorer.expanded,
            &self.search.read(cx).value(),
        )
    }

    pub(super) fn toggle_folder(&mut self, id: i64, cx: &mut Context<Self>) {
        if !self.explorer.expanded.remove(&id) {
            self.explorer.expanded.insert(id);
        }
        cx.notify();
    }

    pub(super) fn choose(
        &mut self,
        item: Item,
        command: bool,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.rows(cx);
        let index = |item: Item| rows.iter().position(|row| row.item == item);
        let range = shift
            .then(|| self.explorer.anchor.and_then(index).zip(index(item)))
            .flatten();
        if let Some((from, to)) = range {
            let picked = rows[from.min(to)..=from.max(to)].iter().map(|row| row.item);
            if command {
                for item in picked {
                    if !self.explorer.selection.contains(&item) {
                        self.explorer.selection.push(item);
                    }
                }
            } else {
                self.explorer.selection = picked.collect();
            }
        } else if command {
            if let Some(at) = self
                .explorer
                .selection
                .iter()
                .position(|other| *other == item)
            {
                self.explorer.selection.remove(at);
            } else {
                self.explorer.selection.push(item);
            }
            self.explorer.anchor = Some(item);
        } else {
            self.explorer.selection = vec![item];
            self.explorer.anchor = Some(item);
            if item.kind == Kind::Note {
                self.open(Some(item.id), window, cx);
                self.explorer.anchor = Some(item);
            }
        }
        self.explorer.focused = Some(item);
        window.focus(&self.explorer.focus, cx);
        cx.notify();
    }

    pub(in crate::notes) fn sync_tree_focus(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        if let Some(item) = self.sync_tree_selection(&rows)
            && !self.explorer.selection.contains(&item)
        {
            self.explorer.selection = vec![item];
            self.explorer.anchor = Some(item);
        }
        cx.notify();
    }

    fn sync_tree_selection(&mut self, rows: &[Row]) -> Option<Item> {
        let state = &mut self.explorer;
        let visible = |item: &Item| rows.iter().any(|row| row.item == *item);
        let focused = state
            .focused
            .filter(visible)
            .or_else(|| rows.first().map(|row| row.item));
        if state.focused != focused {
            state.selection = focused.into_iter().collect();
            state.anchor = focused;
        }
        state.focused = focused;
        state.selection.retain(visible);
        focused
    }

    pub(super) fn tree_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.dialog.is_some() {
            return;
        }
        let key = &event.keystroke;
        let rows = self.rows(cx);
        let current = self.sync_tree_selection(&rows);
        let index = current.and_then(|item| rows.iter().position(|row| row.item == item));
        let row = index.map(|index| rows[index].clone());
        let go = |view: &mut Self, at: usize, window: &mut Window, cx: &mut Context<Self>| {
            let at = at.min(rows.len().saturating_sub(1));
            if let Some(row) = rows.get(at) {
                view.explorer.scroll.scroll_to_item(at);
                view.choose(row.item, false, key.modifiers.shift, window, cx);
            }
        };
        let menu_key = key.key == "menu" || key.key == "f10" && key.modifiers.shift;
        match key.key.as_str() {
            _ if menu_key => {
                let Some(row) = row else { return };
                if !self.explorer.selection.contains(&row.item) {
                    self.explorer.selection = vec![row.item];
                }
                let parent = if row.item.kind == Kind::Folder {
                    Some(row.item.id)
                } else {
                    row.parent
                };
                self.explorer.menu = Some((
                    self.explorer.focused_at.get(),
                    Menu::Items(self.explorer.selection.clone(), parent),
                ));
            }
            "escape" => {
                if self.explorer.menu.take().is_none() {
                    cx.stop_active_drag(window);
                    self.explorer.selection = current.into_iter().collect();
                }
            }
            "space" => {
                let Some(row) = row else { return };
                self.choose(
                    row.item,
                    key.modifiers.platform,
                    key.modifiers.shift,
                    window,
                    cx,
                );
            }
            "a" if key.modifiers.platform => {
                self.explorer.selection = rows.iter().map(|row| row.item).collect();
            }
            "down" => go(self, index.map_or(0, |index| index + 1), window, cx),
            "up" => go(self, index.unwrap_or(0).saturating_sub(1), window, cx),
            "home" => go(self, 0, window, cx),
            "end" => go(self, rows.len(), window, cx),
            "right" | "left" => {
                let Some(row) = row else { return };
                let open = self.explorer.expanded.contains(&row.item.id);
                let folder = row.item.kind == Kind::Folder;
                if key.key == "right" {
                    if folder && !open {
                        self.toggle_folder(row.item.id, cx);
                    } else if folder
                        && let Some(at) = index.map(|index| index + 1)
                        && rows.get(at).is_some_and(|child| child.depth > row.depth)
                    {
                        go(self, at, window, cx);
                    }
                } else if folder && open {
                    self.toggle_folder(row.item.id, cx);
                } else if let Some(at) = row.parent.and_then(|parent| {
                    rows.iter().position(|other| {
                        other.item.kind == Kind::Folder && other.item.id == parent
                    })
                }) {
                    go(self, at, window, cx);
                }
            }
            "enter" => {
                let Some(row) = row else { return };
                if row.item.kind == Kind::Folder {
                    self.toggle_folder(row.item.id, cx);
                } else {
                    self.open(Some(row.item.id), window, cx);
                }
            }
            "f2" if self.explorer.selection.len() == 1 => {
                self.name_dialog(self.explorer.selection.first().copied(), None, window, cx)
            }
            // As in RaKit, Command+Delete moves to the trash without asking.
            "backspace" | "delete"
                if key.modifiers.platform
                    && !key.modifiers.control
                    && !key.modifiers.alt
                    && !key.modifiers.shift
                    && !event.is_held =>
            {
                if !self.explorer.selection.is_empty() {
                    let items = self.explorer.selection.clone();
                    self.delete(items, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}
