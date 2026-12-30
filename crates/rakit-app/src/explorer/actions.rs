use super::*;

impl Explorer {
    /// Copy what was dropped on a folder into it.
    pub(super) fn import(
        &mut self,
        folder: String,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ssh_context {
            return self.upload(folder, paths, window, cx);
        }
        self.run(
            window,
            cx,
            move |root, _, stop| explorer::import(root, &folder, &paths, stop),
            |this, (), window, cx| this.reload_keeping(window, cx),
        );
    }

    /// Send dropped files to the server. A finished command or a `cd` must not
    /// cancel this, so it has a stop flag of its own; closing the window does.
    pub(super) fn upload(
        &mut self,
        folder: String,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(remote) = self.remote.clone() else {
            return;
        };
        if self.uploading.is_some() {
            self.error = Some("Another upload is running.".into());
            cx.notify();
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let target = remote.clone();
        let job = cx.background_spawn(async move {
            rakit_ssh::sftp::upload_dropped(&target, &folder, &paths, flag)
        });
        self.uploading = Some(stop);
        self.error = None;
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.uploading = None;
                if this
                    .remote
                    .as_ref()
                    .is_some_and(|now| now.same_connection(&remote))
                {
                    this.reload_keeping(window, cx);
                }
                if let Err(error) = result {
                    this.error = Some(error);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Files from Finder need a folder to land in, here or on the server.
    pub(super) fn accepts_drops(&self) -> bool {
        !self.ssh_context || self.remote.is_some()
    }

    pub(super) fn start_naming(
        &mut self,
        naming: Naming,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.root.is_none() || self.selected.as_ref().is_some_and(|entry| entry.symlink) {
            return;
        }
        self.renaming = None;
        match naming {
            Naming::New => {
                if let Some(entry) = &self.selected {
                    self.folder = if entry.is_dir {
                        Some(entry.path.clone())
                    } else {
                        Path::new(&entry.path)
                            .parent()
                            .map(|parent| parent.to_string_lossy().into_owned())
                    };
                }
                self.show_name_input(naming, String::new(), window, cx);
            }
            Naming::Rename => {
                let Some(entry) = self.selected.clone() else {
                    return;
                };
                self.naming = None;
                self.identify(entry, window, cx, |this, entry, stamp, window, cx| {
                    let name = entry.name.clone();
                    this.renaming = Some((entry, stamp));
                    this.show_name_input(Naming::Rename, name, window, cx);
                });
            }
        }
    }

    fn show_name_input(
        &mut self,
        naming: Naming,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.naming = Some(naming);
        self.name.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.insert(initial, window, cx);
        });
        self.name.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Record what the entry is now, so the action that follows can refuse a changed one.
    fn identify(
        &mut self,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Entry, String, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let path = entry.path.clone();
        self.run(
            window,
            cx,
            move |root, remote, stop| match remote {
                Some(remote) => remote.prepare_file_action(&path, stop),
                None => explorer::identity(root, &path),
            },
            move |this, (stamp, is_dir), window, cx| {
                if is_dir != entry.is_dir {
                    this.error =
                        Some("File or folder changed. Refresh Explorer and try again.".into());
                    return;
                }
                then(this, entry, stamp, window, cx);
            },
        );
    }

    pub(super) fn apply_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        let Some(naming) = self.naming.take() else {
            return;
        };
        let folder = self.folder.clone();
        let target = self.renaming.take().filter(|_| naming == Naming::Rename);
        let renamed = target.as_ref().map(|(entry, _)| entry.path.clone());
        if let Some(path) = &renamed
            && self
                .preview
                .read(cx)
                .has_edits_under(self.remote.as_ref(), path, cx)
        {
            self.error = Some("Save or discard preview edits before renaming.".into());
            cx.notify();
            return;
        }
        self.run(
            window,
            cx,
            move |root, remote, stop| match (naming, folder, target) {
                (Naming::New, Some(folder), _) => {
                    let (action, name) = name
                        .strip_suffix('/')
                        .map_or(("create", name.as_str()), |name| ("mkdir", name));
                    match remote {
                        Some(remote) => {
                            let (stamp, _) = remote.prepare_file_action(&folder, stop)?;
                            remote.mutate_file(action, &folder, &stamp, name, stop)
                        }
                        None if action == "mkdir" => {
                            explorer::create(root, &folder, &format!("{name}/"))
                        }
                        None => explorer::create(root, &folder, name),
                    }
                }
                (Naming::Rename, _, Some((entry, stamp))) => match remote {
                    Some(remote) => remote.mutate_file("rename", &entry.path, &stamp, &name, stop),
                    None => explorer::rename(root, &entry.path, &name, &stamp),
                },
                _ => Err("Nothing is selected.".into()),
            },
            move |this, (), window, cx| {
                if let Some(path) = renamed {
                    this.preview.update(cx, |preview, cx| {
                        preview.forget(this.remote.as_ref(), &path, window, cx)
                    });
                }
                this.reload(window, cx);
            },
        );
    }

    pub(super) fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self
            .selected
            .clone()
            .filter(|entry| !entry.symlink && self.root.as_deref() != Some(&entry.path))
        else {
            return;
        };
        if self
            .preview
            .read(cx)
            .has_edits_under(self.remote.as_ref(), &entry.path, cx)
        {
            self.error = Some("Save or discard preview edits before deleting.".into());
            cx.notify();
            return;
        }
        self.identify(entry, window, cx, Self::confirm_delete);
    }

    fn confirm_delete(
        &mut self,
        entry: Entry,
        stamp: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, button) = if self.remote.is_some() {
            (
                "Permanently delete this remote entry?",
                t("Delete Permanently"),
            )
        } else {
            (
                t("Move to Trash. Restore manually from Trash if needed."),
                t("Move to Trash"),
            )
        };
        let answer = crate::ui::confirm_destructive(window, title, &entry.path, button, cx);
        let scope = self.scope.clone();
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if scope.load(Ordering::Acquire) {
                    return;
                }
                if this
                    .preview
                    .read(cx)
                    .has_edits_under(this.remote.as_ref(), &entry.path, cx)
                {
                    this.error = Some("Save or discard preview edits before deleting.".into());
                    cx.notify();
                    return;
                }
                let path = entry.path.clone();
                this.run(
                    window,
                    cx,
                    move |root, remote, stop| match remote {
                        Some(remote) => remote.mutate_file("delete", &path, &stamp, "", stop),
                        None => explorer::trash(root, &path, &stamp, stop),
                    },
                    move |this, (), window, cx| {
                        this.preview.update(cx, |preview, cx| {
                            preview.forget(this.remote.as_ref(), &entry.path, window, cx)
                        });
                        this.reload(window, cx);
                    },
                );
            });
        })
        .detach();
    }
}
