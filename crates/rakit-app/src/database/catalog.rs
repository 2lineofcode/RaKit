use super::*;

impl DatabaseView {
    pub(super) fn open_catalog(&mut self, profile: i64, cx: &mut Context<Self>) {
        self.open_catalog_with_password(profile, None, cx);
    }

    pub(super) fn open_catalog_with_password(
        &mut self,
        profile: i64,
        password: Option<Arc<Zeroizing<Vec<u8>>>>,
        cx: &mut Context<Self>,
    ) {
        self.collapsed.retain(|id| *id != profile);
        self.refresh_catalog_with_password(profile, password, cx);
    }

    pub(super) fn request_catalog(
        &mut self,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let postgres = self
            .profiles
            .iter()
            .any(|entry| entry.id == profile && entry.postgres.is_some());
        if postgres && !self.postgres_passwords.contains_key(&profile) {
            if !self.catalog_tasks.contains_key(&profile) {
                self.connect_remembered(profile, window, cx);
            }
        } else {
            self.open_catalog(profile, cx);
        }
    }

    /// Connect with the remembered password, or ask for one.
    fn connect_remembered(&mut self, profile: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self
            .profiles
            .iter()
            .find(|entry| entry.id == profile)
            .and_then(|entry| entry.postgres.clone())
        else {
            return;
        };
        let data = self.data.clone();
        cx.spawn_in(window, async move |view, cx| {
            let saved = cx
                .background_spawn(async move { passwords::get(&data, profile, &target) })
                .await;
            let _ = view.update_in(cx, |view, window, cx| match saved {
                Some(password) => view.open_catalog_with_password(profile, Some(password), cx),
                None => view.open_postgres_password(profile, window, cx),
            });
        })
        .detach();
    }

    /// Save or forget a profile's password without blocking the window.
    pub(super) fn remember_password(
        &self,
        profile: i64,
        entry: Option<(postgres::Target, Arc<Zeroizing<Vec<u8>>>)>,
        cx: &mut Context<Self>,
    ) {
        let data = self.data.clone();
        cx.spawn(async move |view, cx| {
            let saved = cx
                .background_spawn(async move {
                    let entry = entry
                        .as_ref()
                        .map(|(target, password)| (target, password.as_slice()));
                    passwords::set(&data, profile, entry)
                })
                .await;
            if let Err(error) = saved {
                let _ = view.update(cx, |view, cx| {
                    view.error = Some(error);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn refresh_catalog(&mut self, profile: i64, cx: &mut Context<Self>) {
        self.refresh_catalog_with_password(profile, None, cx);
    }

    fn refresh_catalog_with_password(
        &mut self,
        profile: i64,
        candidate: Option<Arc<Zeroizing<Vec<u8>>>>,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.profiles.iter().find(|entry| entry.id == profile) else {
            return;
        };
        let (path, postgres) = (entry.path.clone(), entry.postgres.clone());
        let password = candidate
            .clone()
            .or_else(|| self.postgres_passwords.get(&profile).cloned());
        if path.is_none() && (postgres.is_none() || password.is_none()) {
            return;
        }
        if !self.catalogs.contains_key(&profile) && !self.close_other_connections(profile, cx) {
            return;
        }
        self.catalogs.entry(profile).or_insert(Catalog::Loading);
        let expected_path = path.clone();
        let expected_target = postgres.clone();
        let own_store = self.data.root().join("rakit.sqlite3");
        let task = cx.spawn(async move |view, cx| {
            let loaded = if let Some(path) = path {
                cx.background_spawn(async move {
                    sqlite::catalog_with_store(&path, &own_store).map(Catalog::Ready)
                })
                .await
            } else if let (Some(target), Some(runtime)) = (postgres, crate::runtime::get()) {
                let mut job = PostgresJob(runtime.spawn(async move {
                    postgres::catalog(
                        &target,
                        password
                            .as_deref()
                            .map(|value| value.as_slice())
                            .filter(|value| !value.is_empty()),
                    )
                    .await
                }));
                (&mut job.0)
                    .await
                    .unwrap_or(Err("Unable to read the PostgreSQL schema."))
                    .map(Catalog::Postgres)
            } else {
                Err("Unable to start PostgreSQL connection.")
            };
            let _ = view.update(cx, |view, cx| {
                view.catalog_tasks.remove(&profile);
                if !view.profiles.iter().any(|entry| {
                    entry.id == profile
                        && entry.path == expected_path
                        && entry.postgres == expected_target
                }) {
                    return;
                }
                if loaded.is_err()
                    && (loaded
                        .as_ref()
                        .is_err_and(|error| postgres::authentication_failed(error))
                        || !matches!(view.catalogs.get(&profile), Some(Catalog::Postgres(_))))
                {
                    view.postgres_passwords.remove(&profile);
                }
                // A rejected password must not be tried again by itself.
                if loaded
                    .as_ref()
                    .is_err_and(|error| postgres::authentication_failed(error))
                {
                    view.remember_password(profile, None, cx);
                }
                match loaded {
                    Ok(loaded) => {
                        if let Some(password) = candidate
                            && matches!(&loaded, Catalog::Postgres(_))
                        {
                            view.postgres_passwords.insert(profile, password);
                        }
                        view.install_catalog(profile, loaded, cx);
                    }
                    Err(error)
                        if matches!(
                            view.catalogs.get(&profile),
                            Some(Catalog::Ready(_) | Catalog::Postgres(_))
                        ) =>
                    {
                        view.catalog_refresh_errors.insert(profile, error);
                    }
                    Err(error) => {
                        view.catalogs.insert(profile, Catalog::Failed(error));
                    }
                }
                cx.notify();
            });
        });
        self.catalog_tasks.insert(profile, task);
        cx.notify();
    }

    pub(super) fn install_catalog(
        &mut self,
        profile: i64,
        loaded: Catalog,
        cx: &mut Context<Self>,
    ) {
        self.error = None;
        self.catalog_refresh_errors.remove(&profile);
        let expanded: Vec<_> = self
            .explorer
            .expanded_relations(profile)
            .filter(|&name| match &loaded {
                Catalog::Ready(catalog) => catalog
                    .relations
                    .iter()
                    .any(|relation| relation.name == name),
                Catalog::Postgres(catalog) => catalog
                    .relations
                    .iter()
                    .any(|relation| relation.qualified() == name),
                _ => false,
            })
            .map(str::to_owned)
            .collect();
        self.catalogs.insert(profile, loaded);
        self.explorer.forget(profile);
        for name in expanded {
            self.toggle_relation(profile, name, cx);
        }
        self.refresh_diagrams(profile, cx);
        cx.notify();
    }

    pub(super) fn catalog_usable(&self, profile: i64) -> bool {
        self.catalogs
            .get(&profile)
            .is_some_and(|catalog| match catalog {
                Catalog::Ready(_) => true,
                Catalog::Postgres(_) => self.postgres_passwords.contains_key(&profile),
                _ => false,
            })
    }

    pub(super) fn toggle_profile(
        &mut self,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.catalog_usable(profile) {
            self.request_catalog(profile, window, cx);
        } else if self.collapsed.contains(&profile) {
            self.collapsed.retain(|id| *id != profile);
        } else {
            self.collapsed.push(profile);
        }
        cx.notify();
    }

    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        let open: Vec<_> = self
            .catalogs
            .iter()
            .filter_map(|(&id, catalog)| catalog.is_open().then_some(id))
            .collect();
        for profile in open {
            if !self.catalog_tasks.contains_key(&profile) {
                self.refresh_catalog(profile, cx);
            }
        }
        if let Some(id) = self.active {
            self.reload(id, cx);
        }
    }
}
