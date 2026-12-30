use super::*;

impl Vault {
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        self.ready = false;
        self.status = None;
        let data = self.data.clone();
        let task = cx.background_spawn(async move {
            let writable = data.is_writable();
            Ok((ssh::hosts(&data)?, writable))
        });
        cx.spawn(async move |vault, cx| {
            let result = task.await;
            let _ = vault.update(cx, |vault, cx| {
                match result {
                    Ok((hosts, writable)) => {
                        vault.ready = true;
                        vault.writable = writable;
                        vault.create_pending &= writable;
                        vault.draft = vault.draft.take().filter(|_| writable);
                        vault.set_hosts(hosts, cx);
                    }
                    Err(error) => {
                        vault.create_pending = false;
                        vault.draft = None;
                        vault.status = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn set_hosts(&mut self, hosts: Vec<Host>, cx: &mut Context<Self>) {
        self.handles
            .retain(|id, _| hosts.iter().any(|host| host.id == *id));
        for host in &hosts {
            self.handles
                .entry(host.id)
                .or_insert_with(|| std::array::from_fn(|_| cx.focus_handle()));
        }
        self.sftp.update(cx, |view, cx| view.set_hosts(&hosts, cx));
        self.tunnels
            .update(cx, |view, cx| view.set_hosts(&hosts, cx));
        self.hosts = hosts;
    }

    pub(super) fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.removing.as_ref().map(|host| host.id) else {
            return;
        };
        self.write(window, cx, move |data| {
            ssh::remove(data, id, &PasswordFiles::new(data))
        });
    }

    /// Move `id` to where `target` is now.
    pub(super) fn place_host(
        &mut self,
        id: i64,
        target: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if id != target {
            self.current = Some(id);
            self.write(window, cx, move |data| ssh::place_host(data, id, target));
        }
    }

    pub(super) fn import_config(
        &mut self,
        home: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.writable || self.pending {
            return;
        }
        self.pending = true;
        self.status = None;
        let known: std::collections::HashSet<_> = self
            .hosts
            .iter()
            .map(|host| host.address.to_ascii_lowercase())
            .collect();
        let read = cx.background_spawn(async move {
            let home = home
                .or_else(std::env::home_dir)
                .ok_or("Cannot find the home directory.")?;
            let (mut aliases, options) =
                rakit_terminal::completion::ssh_import(&home.join(".ssh/config"))?;
            aliases.retain(|alias| !known.contains(&alias.to_ascii_lowercase()));
            if aliases.is_empty() {
                return Err("No new literal SSH aliases found.");
            }
            Ok((aliases, options))
        });
        cx.spawn_in(window, async move |vault, cx| {
            let result = read.await;
            let Ok(Some((aliases, answer))) = vault.update_in(cx, |vault, window, cx| {
                vault.pending = false;
                cx.notify();
                let (aliases, options) = result.map_err(|error| vault.status = Some(error)).ok()?;
                let mut preview = aliases.iter().take(12).cloned().collect::<Vec<_>>().join(", ");
                if aliases.len() > 12 { preview.push_str(" …"); }
                let detail = format!("{}\n\n{} {}", preview,
                    t("Only aliases are saved. Host patterns and included files are skipped. OpenSSH still handles these options when connecting:"),
                    options.join(", "));
                let answer = window.prompt(PromptLevel::Info,
                    &tf("Import {0} SSH aliases?", &[&aliases.len().to_string()]),
                    Some(&detail), &[t("Cancel"), t("Import")], cx);
                Some((aliases, answer))
            }) else { return };
            if answer.await == Ok(1) {
                let _ = vault.update_in(cx, |vault, window, cx| {
                    vault.write(window, cx, move |data| ssh::import_aliases(data, &aliases));
                });
            }
        }).detach();
        cx.notify();
    }

    pub(super) fn write(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        write: impl FnOnce(&DataDir) -> Result<Vec<Host>, &'static str> + Send + 'static,
    ) {
        if self.pending || !self.writable {
            return;
        }
        self.pending = true;
        self.status = None;
        let data = self.data.clone();
        let task = cx.background_spawn(async move { write(&data) });
        cx.spawn_in(window, async move |vault, cx| {
            let result = task.await;
            let _ = vault.update_in(cx, |vault, window, cx| {
                vault.pending = false;
                match result {
                    Ok(hosts) => {
                        vault.set_hosts(hosts, cx);
                        if vault.editor.is_some() || vault.removing.is_some() {
                            if vault.removing.is_some() {
                                vault.opener = None;
                            }
                            // Leave the keyboard alone if the page is closed or elsewhere.
                            if vault.focus.contains_focused(window, cx) {
                                vault.close_dialog(window, cx);
                            } else {
                                vault.editor = None;
                                vault.removing = None;
                                vault.opener = None;
                                vault.last_focus = None;
                            }
                        }
                    }
                    Err(error) => vault.status = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
