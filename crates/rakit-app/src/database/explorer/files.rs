use super::*;

impl DatabaseView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn query_branch(
        &self,
        source: &Source,
        folder: Option<i64>,
        title: &str,
        depth: usize,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.documents.open.contains(&(source.clone(), folder));
        let branch_id = SharedString::from(format!(
            "database-query-{}-{:?}-{folder:?}",
            source.owner, source.link
        ));
        let toggle = source.clone();
        let menu = source.clone();
        let create = source.clone();
        let new_folder = source.clone();
        let owner = source.owner;
        let can_link = self.writable
            && source.link.is_none()
            && folder.is_none()
            && !self.documents.links.contains_key(&owner);
        let file_icon = mix(0xffc21a, theme.warning, 0.58);
        let entry = folder.map(|id| FileEntry {
            id,
            kind: FileKind::Folder,
        });
        let line = self
            .tree_row(
                branch_id.clone(),
                Node::Queries(source.clone(), folder),
                depth,
                Some(open),
                theme,
                window,
                cx,
            )
            .pr(px(if can_link {
                73.
            } else if folder.is_none() {
                50.
            } else {
                27.
            }))
            .child(chevron(open, theme))
            .child(icon(
                if folder.is_some() {
                    "folder"
                } else if source.link.is_some() {
                    "link-external"
                } else {
                    "database"
                },
                14.,
                if folder.is_none() && source.link.is_none() {
                    file_icon
                } else {
                    theme.secondary
                },
            ))
            .child(label(title.to_owned()))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.file_command(FileCommand::Toggle(toggle.clone(), folder), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    let items = view.file_items(&menu, entry);
                    view.open_menu(event.position, items, window, cx);
                }),
            );
        let menu = source.clone();
        let action_id = |action: &str| SharedString::from(format!("{branch_id}-{action}"));
        let mut actions = hover_actions(branch_id.clone(), false);
        if can_link {
            actions = actions.child(
                action(
                    action_id("link"),
                    "link-external",
                    t("Link folder…").into(),
                    theme,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.file_command(FileCommand::Link(owner), window, cx);
                })),
            );
        }
        if self.writable && folder.is_none() {
            actions = actions
                .child(
                    action(
                        action_id("new-folder"),
                        "new-folder",
                        t("New folder").into(),
                        theme,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        cx.stop_propagation();
                        view.file_command(
                            FileCommand::NewFolder(new_folder.clone(), folder),
                            window,
                            cx,
                        );
                    })),
                )
                .child(
                    action(action_id("add"), "plus", t("New query").into(), theme).on_click(
                        cx.listener(move |view, _, window, cx| {
                            cx.stop_propagation();
                            view.file_command(
                                FileCommand::Create(create.clone(), folder, None),
                                window,
                                cx,
                            );
                        }),
                    ),
                );
        } else {
            actions = actions.child(
                action(
                    action_id("menu"),
                    "ellipsis",
                    tf("Actions for {0}", &[title]),
                    theme,
                )
                .on_click(cx.listener(
                    move |view, event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let items = view.file_items(&menu, entry);
                        view.open_menu(event.position(), items, window, cx);
                    },
                )),
            );
        }
        let row = div().relative().group(branch_id).child(line).child(actions);
        let mut node = div().flex().flex_col().child(row);
        if !open {
            return node;
        }
        let mut children = branch(theme);
        if let Some(workspace) = self.documents.snapshots.get(source) {
            for child in workspace
                .folders
                .iter()
                .filter(|child| child.parent_id == folder)
            {
                children = children.child(self.query_branch(
                    source,
                    Some(child.id),
                    &child.name,
                    depth + 1,
                    theme,
                    window,
                    cx,
                ));
            }
            for file in workspace
                .notes
                .iter()
                .filter(|file| file.folder_id == folder)
            {
                let id = file.id;
                let open_file = source.clone();
                let menu = source.clone();
                let entry = Some(FileEntry {
                    id,
                    kind: FileKind::Note,
                });
                let row = SharedString::from(format!(
                    "database-file-{}-{:?}-{id}",
                    source.owner, source.link
                ));
                let extra = source.clone();
                let selected = self
                    .active
                    .and_then(|tab| self.query(tab))
                    .and_then(|query| query.file.as_ref())
                    .is_some_and(|file| file.source == *source && file.note.id == id);
                let line = self
                    .tree_row(
                        row.clone(),
                        Node::SqlFile(source.clone(), id),
                        depth + 1,
                        None,
                        theme,
                        window,
                        cx,
                    )
                    .pl(px(ICON_START))
                    .pr(px(27.))
                    .when(selected, |line| {
                        line.bg(rgb(theme.accent_soft))
                            .text_color(rgb(theme.accent))
                    })
                    .child(icon("database", 14., file_icon))
                    .child(label(file.title.clone()))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.file_command(FileCommand::Open(open_file.clone(), id), window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                            let items = view.file_items(&menu, entry);
                            view.open_menu(event.position, items, window, cx);
                        }),
                    );
                let actions = hover_actions(row.clone(), false).child(
                    action(
                        SharedString::from(format!("{row}-actions")),
                        "ellipsis",
                        tf("Actions for {0}", &[&file.title]),
                        theme,
                    )
                    .on_click(cx.listener(
                        move |view, event: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            let items = view.file_items(&extra, entry);
                            view.open_menu(event.position(), items, window, cx);
                        },
                    )),
                );
                children = children.child(div().relative().group(row).child(line).child(actions));
            }
        }
        if source.link.is_none() && folder.is_none() {
            if let Some(link) = self.documents.links.get(&source.owner) {
                let source = Source {
                    owner: source.owner,
                    link: Some(link.id.clone()),
                };
                children = children.child(self.query_branch(
                    &source,
                    None,
                    link.name(),
                    depth + 1,
                    theme,
                    window,
                    cx,
                ));
            }
            if let Some(error) = &self.documents.error {
                node = node.child(
                    empty(&rakit_core::i18n::translate(error), theme).text_color(rgb(theme.error)),
                );
            }
        }
        if folder.is_none() && self.documents.error.is_none() {
            if self.documents.busy && !self.documents.snapshots.contains_key(source) {
                children = children.child(empty(t("Loading…"), theme));
            } else if self
                .documents
                .snapshots
                .get(source)
                .is_some_and(|workspace| workspace.notes.is_empty() && workspace.folders.is_empty())
                && (source.link.is_some() || !self.documents.links.contains_key(&source.owner))
            {
                children = children.child(empty(t("No query files"), theme));
            }
        }
        node.child(children)
    }
}
