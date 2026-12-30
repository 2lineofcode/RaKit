use super::*;

impl DatabaseView {
    pub(crate) fn connected_profile(&self) -> Option<i64> {
        self.catalogs
            .keys()
            .copied()
            .find(|id| self.catalog_usable(*id))
    }

    pub fn open_profile(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.close_search(window, cx);
        if self.catalog_usable(id) {
            self.collapsed.retain(|profile| *profile != id);
            cx.notify();
        } else if self.profiles.iter().any(|entry| entry.id == id) {
            self.request_catalog(id, window, cx);
        } else {
            let data = self.data.clone();
            cx.spawn_in(window, async move |view, cx| {
                let profiles = cx
                    .background_spawn(async move { database::profiles(&data) })
                    .await;
                let _ = view.update_in(cx, |view, window, cx| {
                    match profiles {
                        Ok(profiles) => {
                            view.install_profiles(profiles, cx);
                            view.request_catalog(id, window, cx);
                        }
                        Err(error) => view.error = Some(error),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    pub(super) fn load_profiles(&mut self, open: Option<i64>, cx: &mut Context<Self>) {
        self.load_profiles_with_password(open, None, cx);
    }

    pub(super) fn load_profiles_with_password(
        &mut self,
        open: Option<i64>,
        login: Option<(postgres::Target, Arc<Zeroizing<Vec<u8>>>)>,
        cx: &mut Context<Self>,
    ) {
        let data = self.data.clone();
        cx.spawn(async move |view, cx| {
            let loaded = cx
                .background_spawn(async move { database::profiles(&data) })
                .await;
            let _ = view.update(cx, |view, cx| {
                match loaded {
                    Ok(profiles) => {
                        view.install_profiles(profiles, cx);
                        if let Some(id) = open {
                            match login {
                                Some((expected, password)) if view.profiles.iter().any(|profile| {
                                    profile.id == id && profile.postgres.as_ref() == Some(&expected)
                                }) => view.open_catalog_with_password(id, Some(password), cx),
                                Some(_) => view.error = Some("The connection changed. Open it again with the latest settings."),
                                None => view.open_catalog(id, cx),
                            }
                        }
                    }
                    Err(error) => view.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn install_profiles(&mut self, profiles: Vec<Profile>, cx: &mut Context<Self>) {
        let changed: Vec<_> = self
            .profiles
            .iter()
            .filter(|previous| {
                !profiles.iter().any(|entry| {
                    entry.id == previous.id
                        && entry.path == previous.path
                        && entry.postgres == previous.postgres
                })
            })
            .map(|previous| previous.id)
            .collect();
        for profile in changed {
            self.close_connection(profile, cx);
        }
        self.profiles = profiles;
        self.profiles_loaded = true;
    }

    pub(super) fn server_engine(&self, profile: i64) -> Option<postgres::Engine> {
        self.profiles
            .iter()
            .find(|entry| entry.id == profile)
            .and_then(|entry| entry.postgres.as_ref())
            .map(|target| target.engine)
    }

    pub(super) fn path(&self, profile: i64) -> Option<PathBuf> {
        self.profiles
            .iter()
            .find(|entry| entry.id == profile)?
            .path
            .clone()
    }

    pub(super) fn internal_profile(&self, profile: i64) -> bool {
        matches!(self.catalogs.get(&profile), Some(Catalog::Ready(catalog)) if catalog.internal)
            || self
                .path(profile)
                .is_some_and(|path| path == self.data.root().join("rakit.sqlite3"))
    }

    pub(super) fn can_close_connection(&self, profile: i64) -> bool {
        !self.busy
            && !self
                .tabs
                .iter()
                .any(|tab| tab.profile == profile && self.tab_running(tab.id))
    }

    pub(super) fn can_switch_to(&self, keep: i64) -> bool {
        self.catalogs
            .keys()
            .all(|&id| id == keep || self.can_close_connection(id))
    }

    /// Only one connection is open at a time. Refuses while another one is
    /// still running something.
    pub(super) fn close_other_connections(&mut self, keep: i64, cx: &mut Context<Self>) -> bool {
        if !self.can_switch_to(keep) {
            self.error = Some(SWITCH_BLOCKED);
            cx.notify();
            return false;
        }
        if self.error == Some(SWITCH_BLOCKED) {
            self.error = None;
        }
        let others: Vec<i64> = self
            .catalogs
            .keys()
            .copied()
            .filter(|id| *id != keep)
            .collect();
        for id in others {
            self.close_connection(id, cx);
        }
        true
    }

    pub(super) fn close_connection(&mut self, profile: i64, cx: &mut Context<Self>) {
        self.postgres_passwords.remove(&profile);
        self.catalog_tasks.remove(&profile);
        self.catalog_refresh_errors.remove(&profile);
        self.catalogs.remove(&profile);
        self.explorer.forget(profile);
        let mut closing = Vec::new();
        for tab in &mut self.tabs {
            if let Content::Query(query) = &mut tab.content {
                query.clear_connection_results(profile);
                if tab.profile == profile {
                    query.detach();
                    tab.error = None;
                }
            } else if tab.profile == profile {
                closing.push(tab.id);
            }
        }
        for id in closing {
            self.close_tab(id, cx);
        }
        cx.notify();
    }

    /// Choose a SQLite file, for a new profile or to relocate `id`.
    pub fn choose_file(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        if !self.writable || self.busy || self.query_in_progress() {
            return;
        }
        self.busy = true;
        cx.notify();
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t("Choose SQLite file").into()),
        });
        let data = self.data.clone();
        cx.spawn(async move |view, cx| {
            let saved = match picked.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => Some(
                        cx.background_spawn(async move {
                            database::save_sqlite(&data, id, &path, None)
                        })
                        .await,
                    ),
                    None => None,
                },
                _ => None,
            };
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                let Some(saved) = saved else {
                    cx.notify();
                    return;
                };
                match saved {
                    Ok(saved) => {
                        view.error = None;
                        if id.is_some() {
                            view.close_connection(saved, cx);
                        }
                        view.load_profiles(Some(saved), cx);
                    }
                    Err(error) => view.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn change_profile(
        &mut self,
        change: impl FnOnce(&DataDir) -> Result<(), &'static str> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let data = self.data.clone();
        cx.spawn(async move |view, cx| {
            let changed = cx.background_spawn(async move { change(&data) }).await;
            let _ = view.update(cx, |view, cx| {
                view.error = changed.err();
                view.load_profiles(None, cx);
            });
        })
        .detach();
    }
}
