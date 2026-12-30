//! Load workspace catalogs and search local or remote files.

use super::*;

fn note_item(path: Vec<String>, title: String) -> Item {
    let detail = path.join(" / ");
    let label = if title.trim().is_empty() {
        t("Untitled note").to_owned()
    } else {
        title.clone()
    };
    Item {
        category: Some(t("Notes")),
        detail: detail.clone(),
        ..item(
            format!("note:{detail}/{title}"),
            label,
            "file-text",
            Target::Choice(Choice::Note(path, title)),
        )
    }
}

pub(super) fn ssh_item(host: ssh::Host) -> Item {
    let detail = crate::workspace::ssh_endpoint(&host);
    let label = if host.label.is_empty() {
        host.address
    } else {
        host.label
    };
    Item {
        category: Some("SSH"),
        detail,
        ..item(
            format!("ssh:{}", host.id),
            label,
            "server",
            Target::Choice(Choice::Ssh(host.id)),
        )
    }
}

/// Recent projects as list rows, pinned first.
pub(super) fn project_items(cx: &App) -> Vec<Item> {
    crate::recent::list(cx)
        .iter()
        .map(|project| {
            let note = if crate::recent::is_missing(&project.path, cx) {
                Some(t("Folder not found").to_owned())
            } else {
                project.branch.clone()
            };
            let detail = [
                note,
                Some(crate::icons::short_path(&project.path.to_string_lossy())),
                Some(crate::recent::ago(crate::recent::now() - project.opened_at)),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            Item {
                alias: "Recent projects",
                detail,
                ..item(
                    format!("recent:{}", project.path.display()),
                    project.name(),
                    if project.pinned { "pin" } else { "folder" },
                    Target::Project(project.clone()),
                )
            }
        })
        .collect()
}

fn database_item(profile: database::Profile) -> Option<Item> {
    let detail = if let Some(path) = &profile.path {
        format!("SQLite · {}", path.display())
    } else {
        let target = profile.postgres.as_ref()?;
        format!(
            "{} · {}@{}:{}/{}",
            target.engine.label(),
            target.username,
            target.host,
            target.port,
            target.database
        )
    };
    Some(Item {
        category: Some(t("Database")),
        detail,
        ..item(
            format!("database:{}", profile.id),
            profile.label,
            "database",
            Target::Choice(Choice::Database(profile.id)),
        )
    })
}

impl Palette {
    /// `@query` lists files under the active folder.
    pub(super) fn search_files(&mut self, cx: &mut Context<Self>) {
        if let Some((stop, _)) = self.searching.take() {
            stop.store(true, Ordering::Release);
        }
        self.files = None;
        let query = self.query.read(cx).value();
        let (Some(query), Some(cwd)) = (query.strip_prefix('@'), self.cwd.clone()) else {
            return;
        };
        let query = query.trim().to_owned();
        if query.is_empty() {
            return;
        }
        if query.len() > 256 || query.chars().any(char::is_control) {
            self.files = Some(Err(t("Invalid Explorer search.").into()));
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        // Wait for a pause in typing before walking the folder.
        let pause = cx.background_executor().timer(Duration::from_millis(250));
        let remote = self.remote.clone();
        let job = cx.background_spawn(async move {
            pause.await;
            if flag.load(Ordering::Acquire) {
                return Err(String::new());
            }
            let found = match &remote {
                Some(remote) => {
                    rakit_terminal::explorer::palette_search_remote(remote, &query, &flag)
                }
                None => rakit_terminal::explorer::palette_search(&cwd, &query, &flag),
            }?;
            let prefix = format!("{}/", cwd.trim_end_matches('/'));
            let items = found
                .entries
                .into_iter()
                .filter(|entry| !entry.is_dir && !entry.symlink)
                .filter_map(|entry| {
                    let relative = entry.path.strip_prefix(&prefix)?.to_owned();
                    let name = relative.rsplit('/').next()?.to_owned();
                    Some(Item {
                        detail: relative,
                        ..item(
                            format!("file:{}", entry.path),
                            name,
                            "file-text",
                            Target::Choice(Choice::File(entry.path, remote.clone())),
                        )
                    })
                })
                .collect();
            Ok((items, found.limited))
        });
        let cancelled = stop.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = job.await;
            if cancelled.load(Ordering::Acquire) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.files = Some(result);
                cx.notify();
            });
        });
        self.searching = Some((stop, task));
    }

    /// Read saved commands, recents and the other catalogs again.
    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        let data = self.data.clone();
        self.loading = true;
        let local = self.cwd.clone().filter(|_| self.remote.is_none());
        let task = cx.background_spawn(async move {
            let shortcuts = keybindings::parse_overrides(keybindings::read(&data).as_deref());
            (
                local
                    .as_deref()
                    .map(rakit_terminal::completion::project_tasks)
                    .unwrap_or_default(),
                crate::workspace::projects::names(&data),
                saved::load(&data),
                saved::recents(&data),
                shortcuts.unwrap_or_default(),
                ssh::hosts(&data).map(|hosts| hosts.into_iter().map(ssh_item).collect()),
                crate::notes::palette_entries(&data)
                    .into_iter()
                    .map(|(path, title)| note_item(path, title))
                    .collect(),
                database::profiles(&data)
                    .map(|profiles| profiles.into_iter().filter_map(database_item).collect()),
            )
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let (tasks, projects, loaded, recent, shortcuts, hosts, notes, databases) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                this.error = loaded
                    .as_ref()
                    .err()
                    .copied()
                    .or(hosts.as_ref().err().copied())
                    .or(databases.as_ref().err().copied());
                this.projects = projects;
                this.tasks = tasks;
                this.saved = loaded.unwrap_or_default();
                this.hosts = hosts.unwrap_or_default();
                this.notes = notes;
                this.databases = databases.unwrap_or_default();
                this.recent = recent;
                this.shortcuts = shortcuts;
                cx.notify();
            });
        }));
    }
}
