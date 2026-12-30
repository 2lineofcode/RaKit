use super::*;

enum Outcome {
    Raw(sqlite::Outcome),
    Projected(Box<sqlite::projected::ResultPage>),
}

impl DatabaseView {
    pub(super) fn run_shortcut(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.query(id) else { return };
        let now = Instant::now();
        let selection = query.editor.read(cx).selected_range();
        let previous = query
            .last_shortcut
            .replace(Some((now, selection.start, selection.end)));
        if previous.is_some_and(|(time, from, to)| {
            now.duration_since(time) < Duration::from_millis(300) && selection == (from..to)
        }) {
            return;
        }
        self.run(id, window, cx);
    }

    /// Run the selection, or the statement under the cursor.
    pub(in crate::database) fn run(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.run_editor(id, false, window, cx);
    }

    pub(super) fn run_editor(
        &mut self,
        id: u64,
        explain: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.dialog.is_some() || self.query_in_progress() {
            return;
        }
        let Some(query) = self.query(id) else { return };
        if query.detached {
            return self.fail(id, "Choose a connection.", cx);
        }
        let editor = query.editor.read(cx);
        let selected = editor.selected_value();
        let statement = if selected.trim().is_empty() {
            let value = editor.value();
            match self.query_engine(id) {
                Some(engine) => {
                    postgres::query::statement_at(engine, &value, editor.cursor()).to_owned()
                }
                None => sql::statement_at(&value, editor.cursor()).to_owned(),
            }
        } else {
            selected.trim().to_owned()
        };
        if statement.is_empty() {
            return self.fail(id, "Enter one SQL statement.", cx);
        }
        let statement = if explain {
            let prefix = if self.query_engine(id).is_some() {
                postgres::query::PLAN_PREFIX
            } else {
                crate::database::plan::SQLITE_PREFIX
            };
            format!("{prefix}{statement}")
        } else {
            statement
        };
        self.run_statement(id, statement, window, cx);
    }

    pub(in crate::database) fn rerun(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(query) = self.query(id).filter(|query| query.running.is_none()) else {
            return;
        };
        let statement = query.ran.clone();
        let raw = query.rows.is_some();
        self.run_statement(id, statement, window, cx);
        if let Some(query) = self.query_mut(id) {
            query.reload_raw = raw && query.running.is_some();
        }
    }

    fn run_statement(
        &mut self,
        id: u64,
        statement: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        if self.busy
            || self.query(id).is_none_or(|query| {
                query.running.is_some()
                    || query.file.as_ref().is_some_and(|file| file.target_pending)
            })
        {
            return;
        }
        let profile = tab.profile;
        let engine = self.server_engine(profile);
        if engine == Some(postgres::Engine::Postgres)
            && !self.postgres_passwords.contains_key(&profile)
        {
            return self.request_catalog(profile, window, cx);
        }
        // The generated SELECT returns to the table grid at the requested page.
        if let Content::Table(table) = &tab.content
            && let Some((size, offset)) =
                page_from_select(&table_statement(engine, &table.name, 0, 0), &statement)
        {
            if let Some(Tab {
                content: Content::Table(table),
                error,
                ..
            }) = self.tab(id)
            {
                *error = None;
                table.query.clear_result();
                table.query.note = None;
                table.query.synced = (size, offset);
                table.grid.size = size;
                table.grid.offset = offset;
                if engine.is_none() || engine == Some(postgres::Engine::Postgres) {
                    table.grid.sort = None;
                    table.grid.filters.clear();
                }
                table.grid.reset_rows();
            }
            return self.reload(id, cx);
        }
        if let Some(engine) = engine {
            let write = match postgres::query::is_write(engine, &statement) {
                Ok(write) => write,
                Err(error) => return self.fail(id, error, cx),
            };
            if write && !self.writable {
                return self.fail(id, "This RaKit profile is read-only.", cx);
            }
            let flag = Arc::new(AtomicBool::new(false));
            if let Some(query) = self.query_mut(id) {
                query.running = Some(flag.clone());
            }
            if write {
                return self.confirm_write(id, None, statement, flag, window, cx);
            }
            return self.execute_postgres(id, statement, false, None, flag, cx);
        }
        let Some(path) = self.path(profile) else {
            return;
        };
        let flag = Arc::new(AtomicBool::new(false));
        if let Some(query) = self.query_mut(id) {
            query.running = Some(flag.clone());
            query.note = None;
        }
        if let Some(tab) = self.tab(id) {
            tab.error = None;
        }
        cx.spawn_in(window, async move |view, cx| {
            let check = (path.clone(), statement.clone());
            let writes = cx
                .background_spawn(async move { sqlite::writes(&check.0, &check.1) })
                .await;
            let _ = view.update_in(cx, |view, window, cx| {
                let current = view.query(id).and_then(|query| query.running.as_ref());
                if !current.is_some_and(|current| Arc::ptr_eq(current, &flag)) {
                    return;
                }
                if flag.load(Ordering::Relaxed) {
                    return view.finish(id, &flag, Err("Query canceled."), cx);
                }
                match writes {
                    Err(error) => view.finish(id, &flag, Err(error), cx),
                    Ok(false) => view.execute(id, path, statement, false, flag, cx),
                    Ok(true) if statement.starts_with(crate::database::plan::SQLITE_PREFIX) => view
                        .finish(
                            id,
                            &flag,
                            Err("Run a read-only query or one INSERT, UPDATE, or DELETE."),
                            cx,
                        ),
                    Ok(true) if !view.writable => {
                        view.finish(id, &flag, Err("This RaKit profile is read-only."), cx)
                    }
                    Ok(true) => view.confirm_write(id, Some(path), statement, flag, window, cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::database) fn query_engine(&self, id: u64) -> Option<postgres::Engine> {
        self.server_engine(self.tabs.iter().find(|tab| tab.id == id)?.profile)
    }

    pub(in crate::database) fn postgres_query_available(&self, profile: i64) -> bool {
        self.postgres_passwords.contains_key(&profile) && self.server_engine(profile).is_some()
    }

    pub(in crate::database) fn execute_postgres(
        &mut self,
        id: u64,
        statement: String,
        write: bool,
        page: Option<postgres::query::PageRequest>,
        flag: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) {
        if !self
            .query(id)
            .and_then(|query| query.running.as_ref())
            .is_some_and(|active| Arc::ptr_eq(active, &flag))
        {
            return;
        }
        if write && !self.writable {
            return self.finish(id, &flag, Err("This RaKit profile is read-only."), cx);
        }
        let Some(profile) = self.tab(id).map(|tab| tab.profile) else {
            return;
        };
        let target = self
            .profiles
            .iter()
            .find(|entry| entry.id == profile)
            .and_then(|entry| entry.postgres.clone());
        let (Some(target), Some(password)) =
            (target, self.postgres_passwords.get(&profile).cloned())
        else {
            return self.finish(
                id,
                &flag,
                Err("Open the PostgreSQL connection before running a query."),
                cx,
            );
        };
        let Some(runtime) = crate::runtime::get() else {
            return self.finish(id, &flag, Err("Unable to start the PostgreSQL worker."), cx);
        };
        let embedded = self.tabs.iter().find_map(|tab| match &tab.content {
            Content::Table(table) if tab.id == id => Some(table.name.clone()),
            _ => None,
        });
        let sql = statement.clone();
        let cancel = flag.clone();
        let paging = page.is_some();
        let mut job = crate::database::PostgresJob(runtime.spawn(async move {
            if write {
                postgres::query::write(&target, &password, &sql, &cancel)
                    .await
                    .map(Outcome::Raw)
            } else {
                postgres::query::run(&target, &password, &sql, embedded.as_deref(), page, &cancel)
                    .await
                    .map(|result| match result {
                        postgres::query::ReadResult::Raw(rows) => {
                            Outcome::Raw(sqlite::Outcome::Rows(rows))
                        }
                        postgres::query::ReadResult::Projected(page) => Outcome::Projected(page),
                    })
            }
        }));
        let running = flag.clone();
        if let Some(tab) = self.tab(id) {
            tab.error = None;
        }
        let task = cx.spawn(async move |view, cx| {
            let outcome = (&mut job.0).await.unwrap_or(Err(if write {
                "The server did not confirm the change. Refresh the data before retrying."
            } else {
                "Unable to read PostgreSQL query results."
            }));
            let _ = view.update(cx, |view, cx| {
                if !write
                    && outcome.is_ok()
                    && let Some(query) = view.query_mut(id)
                    && query
                        .running
                        .as_ref()
                        .is_some_and(|active| Arc::ptr_eq(active, &running))
                {
                    query.ran = statement;
                }
                if paging && let Ok(Outcome::Projected(page)) = outcome {
                    if let Some(query) = view.query_mut(id)
                        && query
                            .running
                            .as_ref()
                            .is_some_and(|active| Arc::ptr_eq(active, &running))
                    {
                        query.running = None;
                        query.postgres_run = None;
                        query.grid.offset = page.offset;
                        query.grid.reset_rows();
                        query.projected = Some(*page);
                        cx.notify();
                    }
                } else {
                    view.finish(id, &running, outcome, cx);
                }
            });
        });
        if let Some(query) = self.query_mut(id) {
            query.postgres_run = Some(task);
            query.postgres_write = write;
            query.note = None;
        }
        cx.notify();
    }

    pub(in crate::database) fn execute(
        &mut self,
        id: u64,
        path: PathBuf,
        statement: String,
        write: bool,
        flag: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) {
        let relation = self.tabs.iter().find_map(|tab| match &tab.content {
            Content::Table(table) if tab.id == id => Some(table.name.clone()),
            _ => None,
        });
        let own_store = self.data.root().join("rakit.sqlite3");
        cx.spawn(async move |view, cx| {
            let cancel = flag.clone();
            let sql = statement.clone();
            let outcome = cx
                .background_spawn(async move {
                    if !write
                        && let Some(page) = sqlite::projected::read(
                            &path,
                            &sql,
                            relation.as_deref(),
                            None,
                            None,
                            &[],
                            cancel.clone(),
                        )?
                    {
                        return Ok(Outcome::Projected(Box::new(page)));
                    }
                    sqlite::run(&path, &sql, write, &own_store, cancel).map(Outcome::Raw)
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let current = view.query_mut(id).filter(|query| {
                    query
                        .running
                        .as_ref()
                        .is_some_and(|running| Arc::ptr_eq(running, &flag))
                });
                if outcome.is_ok()
                    && let Some(query) = current
                {
                    query.ran = statement;
                }
                view.finish(id, &flag, outcome, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cancel_query(
        &mut self,
        id: u64,
        running: &Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) {
        if self
            .query(id)
            .is_some_and(|query| query.postgres_run.is_some() && !query.postgres_write)
            && self.query_engine(id) != Some(postgres::Engine::Postgres)
        {
            self.finish(id, running, Err("Query canceled."), cx);
        } else {
            running.store(true, Ordering::Release);
            cx.notify();
        }
    }

    pub(super) fn show_table_data(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(query) = self.query_mut(id) {
            if let Some(flag) = query.running.take() {
                flag.store(true, Ordering::Relaxed);
            }
            query.postgres_run = None;
            query.clear_result();
            query.note = None;
        }
        self.reload(id, cx);
    }

    /// Stop showing a run that was never confirmed.
    pub(in crate::database) fn abandon(&mut self, id: u64, flag: &Arc<AtomicBool>) {
        if let Some(query) = self.query_mut(id)
            && query
                .running
                .as_ref()
                .is_some_and(|running| Arc::ptr_eq(running, flag))
        {
            query.running = None;
        }
    }

    fn finish(
        &mut self,
        id: u64,
        flag: &Arc<AtomicBool>,
        outcome: Result<Outcome, &'static str>,
        cx: &mut Context<Self>,
    ) {
        let Some(query) = self.query_mut(id) else {
            return;
        };
        if !query
            .running
            .as_ref()
            .is_some_and(|running| Arc::ptr_eq(running, flag))
        {
            return;
        }
        query.running = None;
        query.postgres_run = None;
        query.postgres_write = false;
        let reload_raw = std::mem::take(&mut query.reload_raw);
        if matches!(
            outcome,
            Ok(Outcome::Projected(_) | Outcome::Raw(sqlite::Outcome::Rows(_)))
        ) {
            query.grid.show_statement(&query.ran);
        }
        match outcome {
            Ok(Outcome::Projected(page)) => {
                let grid = &mut query.grid;
                grid.reset_rows();
                grid.filters.clear();
                grid.sort = None;
                grid.size = page.size;
                grid.offset = page.offset;
                query.rows = None;
                query.projected = Some(*page);
            }
            Ok(Outcome::Raw(sqlite::Outcome::Rows(rows))) => {
                let grid = &mut query.grid;
                grid.reset_rows();
                if !reload_raw
                    || query
                        .rows
                        .as_ref()
                        .is_none_or(|previous| previous.columns != rows.columns)
                {
                    grid.filters.clear();
                    grid.sort = None;
                    grid.offset = 0;
                }
                query.rows = Some(rows);
                query.projected = None;
            }
            Ok(Outcome::Raw(
                change @ (sqlite::Outcome::Changed { .. } | sqlite::Outcome::Applied { .. }),
            )) => {
                query.clear_result();
                query.note = Some(match change {
                    sqlite::Outcome::Changed { rows, elapsed_ms } => {
                        format!(
                            "{} · {elapsed_ms} ms",
                            tf("Rows affected: {0}", &[&rows.to_string()])
                        )
                    }
                    sqlite::Outcome::Applied { elapsed_ms } => {
                        format!("{} · {elapsed_ms} ms", t("Changes applied"))
                    }
                    sqlite::Outcome::Rows(_) => unreachable!(),
                });
                // The table below shows the changed rows.
                if matches!(
                    self.tab(id),
                    Some(Tab {
                        content: Content::Table(_),
                        ..
                    })
                ) {
                    self.reload(id, cx);
                }
            }
            Err(error) => self.fail(id, error, cx),
        }
        cx.notify();
    }
}
