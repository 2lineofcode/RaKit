use super::*;

impl DatabaseView {
    pub fn schema_back(&mut self, cx: &mut Context<Self>) {
        if let Some(Dialog::Schema(form)) = &mut self.dialog
            && let Form::Edit(edit) = &mut form.form
        {
            edit.preview = None;
            self.dialog_error = None;
            cx.notify();
        }
    }

    pub fn submit_schema(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Schema(form)) = &mut self.dialog else {
            return;
        };
        if self.busy || !self.writable {
            return;
        }
        if !form.ready(cx) {
            self.dialog_error = Some("Check the schema change fields.");
            cx.notify();
            return;
        }
        let request = form.request(cx);
        let confirmation = match &form.form {
            Form::Edit(edit) => edit.preview.clone(),
            _ => None,
        };
        let (profile, destination, table) =
            (form.profile, form.destination.clone(), form.table.clone());
        let relation = self.postgres_schema_table(profile, &table).cloned();
        let data = self.data.clone();
        let password = self.postgres_passwords.get(&profile).cloned();
        self.busy = true;
        self.dialog_error = None;
        cx.spawn_in(window, async move |view, cx| {
            let (result, request, table) = match destination {
                Destination::Sqlite(path) => cx
                    .background_spawn(async move {
                        let result = database::profiles(&data).and_then(|profiles| {
                            if !profiles.iter().any(|entry| entry.id == profile && entry.path.as_ref() == Some(&path)) {
                                return Err("This connection changed. Reopen it before running SQL.");
                            }
                            let confirmation = match confirmation.as_ref() {
                                Some(Preview::Sqlite(value)) => Some(value),
                                _ => None,
                            };
                            schema::change(&path, &data.root().join("rakit.sqlite3"), &table, &request, confirmation)
                                .map(|preview| preview.map(Preview::Sqlite))
                        });
                        (result, Some(request), table)
                    }).await,
                Destination::Postgres { target, schema } => {
                    let expected = target.clone();
                    let valid = cx.background_spawn(async move {
                        database::profiles(&data).and_then(|profiles| {
                            profiles.iter().any(|entry| entry.id == profile && entry.postgres.as_ref() == Some(&expected))
                                .then_some(())
                                .ok_or("This connection changed. Reopen it before running SQL.")
                        })
                    }).await;
                    let (result, request) = match (valid, password, crate::runtime::get()) {
                        (Err(error), _, _) => (Err(error), None),
                        (Ok(()), Some(password), Some(runtime)) => {
                            let mut job = crate::database::PostgresJob(runtime.spawn(async move {
                                let result = if let Some(relation) = relation {
                                    let confirmation = match confirmation.as_ref() {
                                        Some(Preview::Postgres(value)) => Some(value),
                                        _ => None,
                                    };
                                    postgres::query::alter_relation(&target, &password, &relation, &request, confirmation).await
                                        .map(|preview| preview.map(Preview::Postgres))
                                } else {
                                    postgres::query::create_relation(&target, &password, &schema, &request).await.map(|()| None)
                                };
                                let request = match request {
                                    Change::RenameTable(name) => Change::RenameTable(format!(
                                        "{}.{}", target.engine.quote(&schema), target.engine.quote(&name)
                                    )),
                                    request => request,
                                };
                                (result, Some(request))
                            }));
                            (&mut job.0).await.unwrap_or((Err(
                                "PostgreSQL did not confirm the change. Refresh the catalog before retrying.",
                            ), None))
                        }
                        _ => (Err("Open the PostgreSQL connection before running a query."), None),
                    };
                    (result, request, table)
                }
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                match result {
                    Err(error) => view.dialog_error = Some(error),
                    Ok(Some(preview)) => {
                        if let Some(Dialog::Schema(form)) = &mut view.dialog
                            && let Form::Edit(edit) = &mut form.form
                        {
                            edit.preview = Some(preview);
                            view.dialog_focus.focus(window, cx);
                        }
                    }
                    Ok(None) => {
                        view.close_dialog(window, cx);
                        view.explorer.forget(profile);
                        view.open_catalog(profile, cx);
                        let engine = view.server_engine(profile);
                        match request {
                            None | Some(Change::CreateTable { .. } | Change::CreateView { .. }) => {}
                            Some(request) => {
                                let mut reload = Vec::new();
                                for tab in &mut view.tabs {
                                    if tab.profile == profile
                                        && let Content::Table(value) = &mut tab.content
                                        && value.name == table
                                    {
                                        match &request {
                                            Change::RenameTable(name) => {
                                                value
                                                    .query
                                                    .rename_relation(engine, &table, name, window, cx);
                                                value.name = name.clone();
                                                if engine == Some(postgres::Engine::Postgres) {
                                                    value.postgres_relation = postgres::Relation::from_qualified(name);
                                                }
                                            }
                                            Change::RenameColumn { column, name } => {
                                                for filter in &mut value.grid.filters {
                                                    if filter.column == *column {
                                                        filter.column = name.clone();
                                                    }
                                                }
                                                if let Some(sort) = &mut value.grid.sort
                                                    && sort.column == *column
                                                {
                                                    sort.column = name.clone();
                                                }
                                            }
                                            Change::DropColumn(column) => {
                                                value
                                                    .grid
                                                    .filters
                                                    .retain(|filter| filter.column != *column);
                                                if value
                                                    .grid
                                                    .sort
                                                    .as_ref()
                                                    .is_some_and(|sort| sort.column == *column)
                                                {
                                                    value.grid.sort = None;
                                                }
                                            }
                                            _ => {}
                                        }
                                        value.grid.reset_rows();
                                        value.page = None;
                                        value.structure = None;
                                        value.query.clear_result();
                                        value.query.note = None;
                                        if let Some(query) = value.query.running.take() {
                                            query.store(true, std::sync::atomic::Ordering::Relaxed);
                                        }
                                        reload.push(tab.id);
                                    }
                                }
                                for id in reload {
                                    view.reload(id, cx);
                                }
                            }
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
