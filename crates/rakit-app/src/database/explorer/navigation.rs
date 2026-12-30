use super::*;

impl DatabaseView {
    fn move_cursor(&mut self, node: Node, cx: &mut Context<Self>) {
        self.explorer.cursor = Some(node);
        self.explorer.reveal.set(true);
        cx.notify();
    }

    /// From the filter box into the tree, preferring a matching relation.
    pub(super) fn enter_tree(&mut self, last: bool, window: &mut Window, cx: &mut Context<Self>) {
        let node = {
            let rows = self.explorer.rows.borrow();
            let searching = self
                .explorer
                .search
                .as_ref()
                .is_some_and(|search| !search.input.read(cx).value().trim().is_empty());
            let matches: Vec<_> = rows
                .iter()
                .filter(|row| !searching || matches!(row.node, Node::Relation(..)))
                .collect();
            let row = match (last, matches.is_empty()) {
                (false, false) => matches.first().copied(),
                (true, false) => matches.last().copied(),
                (false, true) => rows.first(),
                (true, true) => rows.last(),
            };
            row.map(|row| row.node.clone())
        };
        if let Some(node) = node {
            self.explorer.focus.focus(window, cx);
            self.move_cursor(node, cx);
        }
    }

    pub(super) fn toggle_node(&mut self, node: &Node, window: &mut Window, cx: &mut Context<Self>) {
        match node {
            Node::Profile(id) => {
                if self.profiles.iter().any(|entry| {
                    entry.id == *id && (entry.path.is_some() || entry.postgres.is_some())
                }) {
                    self.toggle_profile(*id, window, cx);
                }
            }
            Node::Group(key) => {
                if !self.explorer.flipped.remove(key) {
                    self.explorer.flipped.insert(key.clone());
                }
            }
            Node::Schema(profile, name) => {
                let key = (*profile, name.clone());
                if !self.explorer.collapsed_schemas.remove(&key) {
                    self.explorer.collapsed_schemas.insert(key);
                }
            }
            Node::Relation(profile, name) => self.toggle_relation(*profile, name.clone(), cx),
            Node::Sub(profile, name, title) => {
                let key = (*profile, name.clone(), *title);
                if !self.explorer.subgroups.remove(&key) {
                    self.explorer.subgroups.insert(key);
                }
            }
            Node::Entry(..) | Node::Queries(..) | Node::SqlFile(..) => {}
        }
        cx.notify();
    }

    fn activate_tree_branch(&mut self, node: &Node, window: &mut Window, cx: &mut Context<Self>) {
        if let Node::Queries(source, folder) = node {
            self.file_command(FileCommand::Toggle(source.clone(), *folder), window, cx);
        } else {
            self.toggle_node(node, window, cx);
        }
    }

    pub(super) fn tree_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = &event.keystroke;
        let menu = (keys.key == "f10" && keys.modifiers.shift)
            || (keys.key == "." && keys.modifiers.platform);
        if !menu && keys.modifiers.modified() {
            return;
        }
        // What the drawn rows say about the cursor, read before acting.
        let found = {
            let rows = self.explorer.rows.borrow();
            let node = |index: usize| rows.get(index).map(|row| row.node.clone());
            rows.iter()
                .position(|row| Some(&row.node) == self.explorer.cursor.as_ref())
                .map(|at| {
                    let row = &rows[at];
                    let parent = rows[..at]
                        .iter()
                        .rev()
                        .find(|above| above.depth < row.depth)
                        .map(|above| above.node.clone());
                    let child = rows
                        .get(at + 1)
                        .filter(|below| below.depth > row.depth)
                        .map(|below| below.node.clone());
                    let previous = at.checked_sub(1).and_then(node);
                    let ends = (node(0), rows.len().checked_sub(1).and_then(node));
                    let near = (previous, node(at + 1), parent, child);
                    (row.node.clone(), row.expanded, row.forced, near, ends)
                })
        };
        let Some((current, expanded, forced, near, (first, last))) = found else {
            if matches!(keys.key.as_str(), "up" | "down" | "home" | "end") {
                self.enter_tree(matches!(keys.key.as_str(), "up" | "end"), window, cx);
                cx.stop_propagation();
            }
            return;
        };
        let (previous, next, parent, child) = near;
        if menu {
            let items = match &current {
                Node::Profile(id) => self.profile_items(*id),
                Node::Relation(profile, name) => self.relation_items(*profile, name),
                Node::Queries(source, folder) => self.file_items(
                    source,
                    folder.map(|id| FileEntry {
                        id,
                        kind: FileKind::Folder,
                    }),
                ),
                Node::SqlFile(source, id) => self.file_items(
                    source,
                    Some(FileEntry {
                        id: *id,
                        kind: FileKind::Note,
                    }),
                ),
                _ => return,
            };
            let bounds = self.explorer.cursor_bounds.get();
            let position = point(bounds.left(), bounds.bottom() + px(3.));
            cx.stop_propagation();
            return self.open_menu(position, items, window, cx);
        }
        let target = match keys.key.as_str() {
            "up" => previous,
            "down" => next,
            "home" => first,
            "end" => last,
            "right" if expanded == Some(false) => {
                self.activate_tree_branch(&current, window, cx);
                None
            }
            "right" => child,
            "left" if expanded == Some(true) && !forced => {
                self.activate_tree_branch(&current, window, cx);
                None
            }
            "left" => parent,
            "enter" | "space" => {
                match &current {
                    Node::Relation(profile, name) => {
                        self.open_table(*profile, name.clone(), window, cx)
                    }
                    Node::Entry(profile, name, ..) => {
                        self.command(Command::Structure(*profile, name.clone()), window, cx)
                    }
                    Node::SqlFile(source, id) => {
                        self.file_command(FileCommand::Open(source.clone(), *id), window, cx)
                    }
                    node => self.activate_tree_branch(node, window, cx),
                }
                None
            }
            "f2" => {
                let entry = match &current {
                    Node::Queries(source, Some(id)) => Some((
                        source,
                        FileEntry {
                            id: *id,
                            kind: FileKind::Folder,
                        },
                    )),
                    Node::SqlFile(source, id) => Some((
                        source,
                        FileEntry {
                            id: *id,
                            kind: FileKind::Note,
                        },
                    )),
                    _ => None,
                };
                if let Some((source, entry)) = entry {
                    self.file_command(FileCommand::Rename(source.clone(), entry), window, cx);
                }
                None
            }
            _ => return,
        };
        cx.stop_propagation();
        if let Some(target) = target {
            self.move_cursor(target, cx);
        }
    }

    fn filter(
        &mut self,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Filter {
        let placeholder = t(placeholder).to_owned();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let events = cx.subscribe(&input, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        input.focus_handle(cx).focus(window, cx);
        Filter {
            input,
            _events: events,
        }
    }

    pub fn filter_objects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.profiles.is_empty() {
            return;
        }
        self.explorer.hidden = false;
        match &self.explorer.search {
            Some(search) => search.input.focus_handle(cx).focus(window, cx),
            None => {
                self.explorer.search = Some(self.filter("Filter database objects", window, cx));
            }
        }
        cx.notify();
    }

    pub(in crate::database) fn collapse_all(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.collapsed = self.catalogs.keys().copied().collect();
        self.explorer.filters.clear();
        self.close_search(window, cx);
    }

    pub(in crate::database) fn close_search(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.explorer.search = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn toggle_group_filter(
        &mut self,
        key: GroupKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.explorer.filters.remove(&key).is_none() {
            let text = match key.2 {
                Kind::Tables => "Filter tables",
                Kind::Views => "Filter views",
            };
            let filter = self.filter(text, window, cx);
            self.explorer.filters.insert(key.clone(), filter);
            // Opening the filter opens its group.
            if key.2 == Kind::Views {
                self.explorer.flipped.insert(key);
            } else {
                self.explorer.flipped.remove(&key);
            }
        }
        cx.notify();
    }
}
