use super::*;

impl DatabaseView {
    pub(in crate::database) fn file_command(
        &mut self,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.documents.busy {
            return;
        }
        if !self.writable
            && !matches!(
                command,
                FileCommand::Toggle(..) | FileCommand::Open(..) | FileCommand::Refresh(..)
            )
        {
            return;
        }
        match command {
            FileCommand::Toggle(source, folder) => {
                if !self.documents.open.remove(&(source.clone(), folder)) {
                    self.documents.open.insert((source.clone(), folder));
                    if !self.documents.snapshots.contains_key(&source) {
                        self.access_files(source, Action::List, window, cx);
                    }
                }
                cx.notify();
            }
            FileCommand::Open(source, file) => self.open_document(source, file, window, cx),
            FileCommand::Create(source, folder, tab) => {
                self.file_form(
                    source,
                    Change::Create { folder, tab },
                    ("New query", None),
                    Some(String::new()),
                    window,
                    cx,
                );
            }
            FileCommand::NewFolder(source, parent) => {
                self.file_form(
                    source,
                    Change::Folder(parent),
                    ("New folder", None),
                    Some(String::new()),
                    window,
                    cx,
                );
            }
            FileCommand::Rename(source, entry) => {
                let Some(name) = self.entry_name(&source, entry).map(str::to_owned) else {
                    return;
                };
                self.file_form(
                    source,
                    Change::Rename(entry),
                    ("Rename", None),
                    Some(name),
                    window,
                    cx,
                );
            }
            FileCommand::Move(source, item) => {
                self.file_form(
                    source,
                    Change::Move(item),
                    ("Move to…", None),
                    None,
                    window,
                    cx,
                );
            }
            FileCommand::Trash(source, entry) => {
                let Some(name) = self.entry_name(&source, entry) else {
                    return;
                };
                let description = tf("Move {0} to Trash?", &[name]);
                self.file_form(
                    source,
                    Change::Trash(entry),
                    ("Move to Trash", Some(description)),
                    None,
                    window,
                    cx,
                );
            }
            FileCommand::Refresh(source) => {
                if self.source_tabs(&source).is_empty() {
                    self.documents.open.insert((source.clone(), None));
                    self.access_files(source, Action::List, window, cx);
                } else {
                    self.documents.error = Some(
                        t("Close open query files for this connection before refreshing.").into(),
                    );
                    cx.notify();
                }
            }
            FileCommand::Link(owner) => self.link_queries(owner, window, cx),
            FileCommand::Unlink(source) => {
                self.file_form(
                    source,
                    Change::Unlink,
                    ("Unlink folder", None),
                    None,
                    window,
                    cx,
                );
            }
        }
    }

    fn entry_name(&self, source: &Source, entry: Entry) -> Option<&str> {
        let workspace = self.documents.snapshots.get(source)?;
        match entry.kind {
            Kind::Note => workspace
                .notes
                .iter()
                .find(|note| note.id == entry.id)
                .map(|note| note.title.as_str()),
            Kind::Folder => workspace
                .folders
                .iter()
                .find(|folder| folder.id == entry.id)
                .map(|folder| folder.name.as_str()),
        }
    }

    fn link_queries(&mut self, owner: i64, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t("Link folder…").into()),
        });
        let data = self.data.clone();
        let files = self.documents.files.clone();
        self.documents.busy = true;
        self.documents.error = None;
        cx.spawn_in(window, async move |view, cx| {
            let result = match picked.await {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        cx.background_spawn(async move {
                            files
                                .lock()
                                .map_err(|_| ACCESS)?
                                .link_folder(&data, owner, &path)
                                .map(Some)
                        })
                        .await
                    } else {
                        Ok(None)
                    }
                }
                _ => Ok(None),
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.documents.busy = false;
                match result {
                    Ok(Some(link)) => {
                        let source = Source {
                            owner,
                            link: Some(link.id.clone()),
                        };
                        view.documents.links.insert(owner, link);
                        view.documents.open.insert((Source::local(owner), None));
                        view.documents.open.insert((source.clone(), None));
                        view.access_files(source, Action::List, window, cx);
                    }
                    Ok(None) => {}
                    Err(error) => view.documents.error = Some(error),
                }
                view.settle_query_quit(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::database) fn file_items(
        &self,
        source: &Source,
        entry: Option<Entry>,
    ) -> Vec<Item> {
        let command = |command| Command::Files(command);
        let mut items = Vec::new();
        let folder = entry
            .filter(|entry| entry.kind == Kind::Folder)
            .map(|entry| entry.id);
        if entry.is_none() || folder.is_some() {
            items.push(
                Item::new(
                    "New query",
                    command(FileCommand::Create(source.clone(), folder, None)),
                )
                .disabled(!self.writable),
            );
            items.push(
                Item::new(
                    "New folder",
                    command(FileCommand::NewFolder(source.clone(), folder)),
                )
                .disabled(!self.writable),
            );
        }
        if let Some(entry) = entry {
            items.push(
                Item::new(
                    "Rename",
                    command(FileCommand::Rename(source.clone(), entry)),
                )
                .disabled(!self.writable),
            );
            items.push(
                Item::new(
                    "Move to…",
                    command(FileCommand::Move(source.clone(), entry)),
                )
                .disabled(!self.writable),
            );
            items.push(
                Item::new(
                    "Move to Trash",
                    command(FileCommand::Trash(source.clone(), entry)),
                )
                .disabled(!self.writable)
                .separated(),
            );
        } else {
            items.push(Item::new(
                "Refresh",
                command(FileCommand::Refresh(source.clone())),
            ));
            if source.link.is_some() {
                items.push(
                    Item::new(
                        "Unlink folder",
                        command(FileCommand::Unlink(source.clone())),
                    )
                    .disabled(!self.writable),
                );
            } else {
                items.push(
                    Item::new("Link folder…", command(FileCommand::Link(source.owner))).disabled(
                        !self.writable || self.documents.links.contains_key(&source.owner),
                    ),
                );
            }
        }
        items
    }
}
