//! The SQL editor with its toolbar and results, ported from RaKit's
//! `QueryPane.tsx` (3cab6227). A query tab holds one; so does a table's Data
//! tab, where running something else replaces the table rows with its result.

use super::{Command, Content, DatabaseView, TABS, Tab, menu::Item, result};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use gpui::{prelude::*, *};
use gpui_kit::component::input::{
    Editor, EditorState, Enter, IndentInline, InputEditsEvent, OutdentInline, RopeExt,
};
use rakit_core::{
    database::{postgres, sql, sqlite},
    i18n::{t, tf},
    theme::Theme,
};
use std::{
    cell::Cell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const LINE: f32 = 17.;
const PADDING: f32 = 12.;

enum Outcome {
    Raw(sqlite::Outcome),
    Projected(sqlite::projected::ResultPage),
}

struct ConnectionQuery {
    draft: Option<SharedString>,
    rows: Option<sqlite::Rows>,
    projected: Option<sqlite::projected::ResultPage>,
    ran: String,
    note: Option<String>,
    error: Option<&'static str>,
    grid: result::Grid,
}

pub struct Query {
    pub(super) file: Option<super::files::File>,
    pub editor: Entity<EditorState>,
    pub(super) completion: Rc<super::completion::Provider>,
    _template_edits: Subscription,
    connections: HashMap<(i64, Option<PathBuf>), ConnectionQuery>,
    pub rows: Option<sqlite::Rows>,
    pub projected: Option<sqlite::projected::ResultPage>,
    /// The statement behind `rows`, for Reload.
    ran: String,
    pub note: Option<String>,
    pub running: Option<Arc<AtomicBool>>,
    postgres_run: Option<Task<()>>,
    postgres_write: bool,
    pub grid: result::Grid,
    /// Set once the divider has been dragged.
    height: Option<f32>,
    /// The page the table's `SELECT` was last written for.
    pub synced: (u32, u32),
}

impl Query {
    pub fn new(
        sql: String,
        profile: i64,
        relation: Option<String>,
        search: bool,
        window: &mut Window,
        cx: &mut Context<DatabaseView>,
    ) -> Self {
        let completion = Rc::new(super::completion::Provider {
            profile: Cell::new(profile),
            relation,
            view: cx.entity().downgrade(),
            templates: Rc::default(),
        });
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(if search { "json" } else { "sql" })
                .line_number(true)
                .soft_wrap(true)
                .placeholder(t(if search {
                    "Write Query DSL…"
                } else {
                    "Write SQL…"
                }))
        });
        let template_edits = editor.update(cx, |editor, cx| {
            if !search {
                editor.lsp_mut().completion_provider = Some(completion.clone());
            }
            editor.set_value(sql, window, cx);
            let templates = completion.templates.clone();
            cx.subscribe_self(move |editor, event: &InputEditsEvent, cx| {
                templates.changed(editor, event, cx)
            })
        });
        Self {
            file: None,
            editor,
            completion,
            _template_edits: template_edits,
            connections: HashMap::new(),
            rows: None,
            projected: None,
            ran: String::new(),
            note: None,
            running: None,
            postgres_run: None,
            postgres_write: false,
            grid: result::Grid::new(window, cx),
            height: None,
            synced: (100, 0),
        }
    }

    pub(super) fn has_result(&self) -> bool {
        self.rows.is_some() || self.projected.is_some()
    }

    pub(super) fn clear_result(&mut self) {
        self.rows = None;
        self.projected = None;
    }

    pub(super) fn rename_relation(
        &mut self,
        old: &str,
        new: &str,
        window: &mut Window,
        cx: &mut Context<DatabaseView>,
    ) {
        self.completion = Rc::new(super::completion::Provider {
            profile: Cell::new(self.completion.profile.get()),
            relation: Some(new.to_owned()),
            view: cx.entity().downgrade(),
            templates: self.completion.templates.clone(),
        });
        self.editor.update(cx, |editor, cx| {
            editor.lsp_mut().completion_provider = Some(self.completion.clone());
            if let Some((size, offset)) = table_page(old, &editor.value().to_string()) {
                editor.set_value(table_select(new, size, offset), window, cx);
            }
        });
    }
}

/// The statement RaKit writes above a table's rows.
pub fn table_select(name: &str, size: u32, offset: u32) -> String {
    let name = format!(r#""main"."{}""#, name.replace('"', r#""""#));
    qualified_select(&name, size, offset)
}

fn qualified_select(name: &str, size: u32, offset: u32) -> String {
    let offset = if offset == 0 {
        String::new()
    } else {
        format!(" OFFSET {offset}")
    };
    format!("SELECT * FROM {name} LIMIT {size}{offset};")
}

pub(super) fn table_statement(
    engine: Option<postgres::Engine>,
    name: &str,
    size: u32,
    offset: u32,
) -> String {
    match engine {
        Some(engine) if engine.mysql_protocol() || engine == postgres::Engine::ClickHouse => {
            let name = postgres::Relation::from_qualified(name)
                .map(|relation| relation.sql_name(engine))
                .unwrap_or_default();
            qualified_select(&name, size, offset)
        }
        Some(_) => qualified_select(name, size, offset),
        None => table_select(name, size, offset),
    }
}

/// The page `text` asks of the table, if it is still that table's `SELECT`.
fn table_page(name: &str, text: &str) -> Option<(u32, u32)> {
    page_from_select(&table_select(name, 0, 0), text)
}

fn page_from_select(prefix: &str, text: &str) -> Option<(u32, u32)> {
    let rest = text
        .strip_prefix(prefix.strip_suffix("0;")?)?
        .strip_suffix(';')?;
    let (size, offset) = match rest.split_once(" OFFSET ") {
        Some((size, offset)) => (size, offset.parse().ok()?),
        None => (rest, 0),
    };
    let size = size.parse().ok()?;
    result::PAGE_SIZES.contains(&size).then_some((size, offset))
}

/// The drag payload of the editor's resize handle.
struct EditorDivider {
    tab: u64,
}

impl DatabaseView {
    pub(super) fn forget_postgres_query_cache(&mut self, profile: i64) {
        for tab in &mut self.tabs {
            if let Content::Query(query) = &mut tab.content {
                query.connections.remove(&(profile, None));
            }
        }
    }

    pub(super) fn switch_query_connection(
        &mut self,
        id: u64,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let Content::Query(query) = &tab.content else {
            return;
        };
        if tab.profile == profile
            || query.running.is_some()
            || query.file.as_ref().is_some_and(|file| file.target_pending)
        {
            return;
        }
        let path = self.path(profile);
        if path.is_none() && (query.file.is_some() || !self.postgres_query_available(profile)) {
            return;
        }
        let previous = (tab.profile, self.path(tab.profile));
        self.save_file_target(id, profile, cx);
        let Some(Tab {
            profile: target,
            content: Content::Query(query),
            error,
            ..
        }) = self.tab(id)
        else {
            return;
        };
        let restored = query
            .connections
            .remove(&(profile, path))
            .unwrap_or_else(|| ConnectionQuery {
                draft: None,
                rows: None,
                projected: None,
                ran: String::new(),
                note: None,
                error: None,
                grid: result::Grid::new(window, cx),
            });
        let state = ConnectionQuery {
            draft: query.file.is_none().then(|| query.editor.read(cx).value()),
            rows: std::mem::replace(&mut query.rows, restored.rows),
            projected: std::mem::replace(&mut query.projected, restored.projected),
            ran: std::mem::replace(&mut query.ran, restored.ran),
            note: std::mem::replace(&mut query.note, restored.note),
            error: std::mem::replace(error, restored.error),
            grid: std::mem::replace(&mut query.grid, restored.grid),
        };
        query.connections.insert(previous, state);
        *target = profile;
        query.completion.profile.set(profile);
        query.completion.templates.clear();
        query.editor.update(cx, |editor, cx| {
            if query.file.is_none() {
                editor.set_value(restored.draft.unwrap_or_default(), window, cx);
            } else {
                editor.dismiss_lsp_overlays(cx);
            }
        });
        cx.notify();
    }

    pub(super) fn query(&self, id: u64) -> Option<&Query> {
        match &self.tabs.iter().find(|tab| tab.id == id)?.content {
            Content::Table(table) => Some(&table.query),
            Content::Query(query) => Some(query),
            Content::Diagram(_) => None,
        }
    }

    pub(super) fn query_mut(&mut self, id: u64) -> Option<&mut Query> {
        match &mut self.tab(id)?.content {
            Content::Table(table) => Some(&mut table.query),
            Content::Query(query) => Some(query),
            Content::Diagram(_) => None,
        }
    }

    pub(super) fn open_query(
        &mut self,
        profile: i64,
        sql: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.server_engine(profile).is_some_and(|engine| {
            engine.key_value() || engine.search() || engine == postgres::Engine::MongoDB
        }) {
            return;
        }
        if self.tabs.len() >= TABS {
            self.error = Some("Close a tab before opening another.");
            cx.notify();
            return;
        }
        let query = Query::new(sql, profile, None, false, window, cx);
        query.editor.focus_handle(cx).focus(window, cx);
        self.push_tab(profile, Content::Query(Box::new(query)), cx);
    }

    /// Keep the table's `SELECT` in step with the pager, unless it was edited.
    pub(super) fn sync_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active;
        let engine = active.and_then(|id| self.query_engine(id));
        let Some(Tab {
            content: Content::Table(table),
            ..
        }) = self.tabs.iter_mut().find(|tab| Some(tab.id) == active)
        else {
            return;
        };
        if engine.is_some_and(postgres::Engine::search) {
            return;
        }
        if let Some(projected) = &table.query.projected {
            if table.query.editor.read(cx).value().as_ref() == table.query.ran
                && let Some(text) =
                    sqlite::projected::page_sql(&table.query.ran, projected.size, projected.offset)
            {
                table.query.ran.clone_from(&text);
                table
                    .query
                    .editor
                    .update(cx, |editor, cx| editor.set_value(text, window, cx));
            }
            return;
        }
        let now = (table.grid.size, table.grid.offset);
        if table.query.synced == now {
            return;
        }
        let (size, offset) = table.query.synced;
        table.query.synced = now;
        if table.query.editor.read(cx).value().as_ref()
            == table_statement(engine, &table.name, size, offset)
        {
            let text = table_statement(engine, &table.name, now.0, now.1);
            table
                .query
                .editor
                .update(cx, |editor, cx| editor.set_value(text, window, cx));
        }
    }

    fn fail(&mut self, id: u64, error: &'static str, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab(id) {
            tab.error = Some(error);
        }
        cx.notify();
    }

    /// Run the selection, or the statement under the cursor.
    pub(super) fn run(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.query(id) else { return };
        let editor = query.editor.read(cx);
        if self.query_engine(id).is_some_and(postgres::Engine::search) {
            let clause = editor.value().to_string();
            if let Err(error) = postgres::parse_search_clause(&clause) {
                return self.fail(id, error, cx);
            }
            if let Some(Tab {
                content: Content::Table(table),
                ..
            }) = self.tab(id)
                && !table.properties
            {
                table.search_clause = Some(clause);
                table.grid.offset = 0;
                table.grid.reset_rows();
                self.reload(id, cx);
            }
            return;
        }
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
        self.run_statement(id, statement, window, cx);
    }

    pub(super) fn rerun(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(statement) = self.query(id).map(|query| query.ran.clone()) {
            self.run_statement(id, statement, window, cx);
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
        if self.query(id).is_none_or(|query| query.running.is_some()) {
            return;
        }
        let profile = tab.profile;
        let engine = self.server_engine(profile);
        // The generated SELECT pages the table and preserves its grid controls.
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
            return self.execute_postgres(id, statement, false, flag, cx);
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

    pub(super) fn query_engine(&self, id: u64) -> Option<postgres::Engine> {
        self.server_engine(self.tabs.iter().find(|tab| tab.id == id)?.profile)
    }

    fn postgres_query_available(&self, profile: i64) -> bool {
        self.postgres_passwords.contains_key(&profile)
            && self.server_engine(profile).is_some_and(|engine| {
                !engine.key_value() && !engine.search() && engine != postgres::Engine::MongoDB
            })
    }

    pub(super) fn execute_postgres(
        &mut self,
        id: u64,
        statement: String,
        write: bool,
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
        let Some(runtime) = crate::pane::terminal_ai_runtime() else {
            return self.finish(id, &flag, Err("Unable to start the PostgreSQL worker."), cx);
        };
        let sql = statement.clone();
        let cancel = flag.clone();
        let mut job = super::PostgresJob(runtime.spawn(async move {
            if write {
                postgres::query::write(&target, &password, &sql, &cancel).await
            } else {
                postgres::query::run(&target, &password, &sql)
                    .await
                    .map(sqlite::Outcome::Rows)
            }
        }));
        let running = flag.clone();
        if let Some(tab) = self.tab(id) {
            tab.error = None;
        }
        let task = cx.spawn(async move |view, cx| {
            let outcome = (&mut job.0)
                .await
                .unwrap_or(Err(if write {
                    "The server did not confirm the change. Refresh the data before retrying."
                } else {
                    "Unable to read PostgreSQL query results."
                }))
                .map(Outcome::Raw);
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
                view.finish(id, &running, outcome, cx);
            });
        });
        if let Some(query) = self.query_mut(id) {
            query.postgres_run = Some(task);
            query.postgres_write = write;
            query.note = None;
        }
        cx.notify();
    }

    pub(super) fn execute(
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
                        return Ok(Outcome::Projected(page));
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

    /// Reuse the successful SELECT, its verified target, and current grid
    /// controls for reloads and page changes.
    pub(super) fn reload_projected(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(query) = self.query(id).filter(|query| query.projected.is_some()) else {
            return false;
        };
        if query.running.is_some() {
            return true;
        }
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return true;
        };
        let Some(path) = self.path(tab.profile) else {
            return true;
        };
        let relation = match &tab.content {
            Content::Table(table) => Some(table.name.clone()),
            _ => None,
        };
        let statement = query.ran.clone();
        let size = query.grid.size;
        let offset = query.grid.offset;
        let sort = query.grid.sort.clone();
        let filters = query.grid.filters.clone();
        let flag = Arc::new(AtomicBool::new(false));
        if let Some(query) = self.query_mut(id) {
            query.running = Some(flag.clone());
        }
        if let Some(tab) = self.tab(id) {
            tab.error = None;
        }
        cx.spawn(async move |view, cx| {
            let cancel = flag.clone();
            let outcome = cx
                .background_spawn(async move {
                    let read = |offset| {
                        sqlite::projected::read(
                            &path,
                            &statement,
                            relation.as_deref(),
                            Some((size, offset)),
                            sort.as_ref(),
                            &filters,
                            cancel.clone(),
                        )
                    };
                    let page = read(offset)?;
                    if offset > 0
                        && page
                            .as_ref()
                            .is_some_and(|page| page.page.rows.rows.is_empty())
                    {
                        read(0)
                    } else {
                        Ok(page)
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let Some(query) = view.query_mut(id) else {
                    return;
                };
                if !query
                    .running
                    .as_ref()
                    .is_some_and(|running| Arc::ptr_eq(running, &flag))
                {
                    return;
                }
                query.running = None;
                match outcome {
                    Ok(Some(page)) => {
                        query.grid.offset = page.offset;
                        query.grid.reset_rows();
                        query.projected = Some(page);
                    }
                    Ok(None) => {
                        query.clear_result();
                        view.fail(id, "Unable to read table data.", cx);
                    }
                    Err(error) => view.fail(id, error, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }

    /// Stop showing a run that was never confirmed.
    pub(super) fn abandon(&mut self, id: u64, flag: &Arc<AtomicBool>) {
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
        match outcome {
            Ok(Outcome::Projected(page)) => {
                let grid = &mut query.grid;
                grid.reset_rows();
                grid.filters.clear();
                grid.sort = None;
                grid.size = page.size;
                grid.offset = page.offset;
                query.rows = None;
                query.projected = Some(page);
            }
            Ok(Outcome::Raw(sqlite::Outcome::Rows(rows))) => {
                let grid = &mut query.grid;
                grid.reset_rows();
                grid.filters.clear();
                grid.sort = None;
                grid.offset = 0;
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

    pub(super) fn format_sql(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.query_engine(id).is_some() {
            return;
        }
        let Some(editor) = self.query(id).map(|query| query.editor.clone()) else {
            return;
        };
        let text = editor.read(cx).value();
        editor.focus_handle(cx).focus(window, cx);
        if text.trim().is_empty() {
            return;
        }
        if text.len() > 64 * 1024 {
            return self.fail(id, "Unable to format SQL.", cx);
        }
        let Some(formatted) = sql::format(&text) else {
            return self.fail(id, "Unable to format SQL.", cx);
        };
        if formatted.len() > 64 * 1024 {
            return self.fail(id, "Unable to format SQL.", cx);
        }
        if formatted != text.as_ref() {
            let end = text.encode_utf16().count();
            editor.update(cx, |editor, cx| {
                let mut position = editor.text().offset_to_position(editor.cursor());
                editor.replace_text_in_range(Some(0..end), &formatted, window, cx);
                position.line = position
                    .line
                    .min(editor.text().lines_len().saturating_sub(1) as u32);
                let offset = editor.text().position_to_offset(&position);
                editor.set_selected_range(offset..offset, cx);
            });
        }
    }

    fn query_toolbar(&self, id: u64, theme: Theme, cx: &mut Context<Self>) -> Div {
        let button = |name: &'static str, glyph: &'static str, label: &'static str| {
            icon_button(name, glyph, t(label), theme)
                .size(px(30.))
                .border_1()
                .border_color(rgb(theme.control_border))
                .bg(rgb(theme.control))
        };
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(5.))
            .px(px(8.))
            .py(px(4.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel));
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return bar;
        };
        let label = self
            .profiles
            .iter()
            .find(|profile| profile.id == tab.profile)
            .map(|profile| profile.label.clone())
            .unwrap_or_else(|| t("Choose a connection").to_owned());
        let embedded = matches!(tab.content, Content::Table(_));
        let query = match &tab.content {
            Content::Table(table) => &table.query,
            Content::Query(query) => query,
            Content::Diagram(_) => return div(),
        };
        let running = query.running.clone();
        bar = if embedded {
            bar.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.secondary))
                    .child(label),
            )
        } else {
            let busy = running.is_some();
            bar.child(
                div()
                    .id("database-target")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .h(px(28.))
                    .max_w(px(220.))
                    .min_w_0()
                    .px(px(6.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(theme.control_border))
                    .bg(rgb(theme.control))
                    .text_size(ui_text(11.))
                    .cursor_pointer()
                    .tab_index(0)
                    .when(busy, |select| select.opacity(0.35))
                    .child(div().min_w_0().truncate().child(label))
                    .child(icon("chevron-down", 12., theme.muted))
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        if busy {
                            return;
                        }
                        let items = view
                            .profiles
                            .iter()
                            .filter(|profile| {
                                profile.path.is_some()
                                    || view.query(id).is_some_and(|query| query.file.is_none())
                                        && view.postgres_query_available(profile.id)
                            })
                            .map(|profile| {
                                Item::text(profile.label.clone(), Command::Target(id, profile.id))
                            })
                            .collect();
                        view.open_menu(event.position(), items, window, cx);
                    })),
            )
        };
        if !embedded && self.writable && query.file.is_none() && self.path(tab.profile).is_some() {
            bar =
                bar.child(
                    icon_button(
                        "database-save-query",
                        "save-as",
                        t("Save query as file"),
                        theme,
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.query_save_shortcut(id, window, cx)
                    })),
                );
        }
        let mut actions = div().flex().flex_none().gap(px(5.)).ml_auto();
        actions = actions.child(match running {
            Some(running) => button("database-stop", "debug-stop", "Cancel query")
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(rgb(theme.control))
                        .child(icon("debug-stop", 15., theme.error)),
                )
                .relative()
                .on_click(cx.listener(move |view, _, _, cx| {
                    if view.query_engine(id).is_some_and(postgres::Engine::search) {
                        if let Some(tab) = view.tab(id) {
                            tab.generation += 1;
                            tab.load = None;
                        }
                        view.finish(id, &running, Err("Query canceled."), cx);
                        return;
                    }
                    if view
                        .query(id)
                        .is_some_and(|query| query.postgres_run.is_some() && !query.postgres_write)
                    {
                        view.finish(id, &running, Err("Query canceled."), cx);
                    } else {
                        running.store(true, Ordering::Release);
                        cx.notify();
                    }
                })),
            None => button(
                "database-run",
                "play",
                if self.query_engine(id).is_some_and(postgres::Engine::search) {
                    "Run search"
                } else {
                    "Run statement or selection"
                },
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(theme.control))
                    .child(icon("play", 16., theme.success)),
            )
            .relative()
            .on_click(cx.listener(move |view, _, window, cx| view.run(id, window, cx))),
        });
        if !self.query_engine(id).is_some_and(postgres::Engine::search) {
            actions = actions.child(
                button("database-snippets", "bookmark", "SQL snippets").on_click(
                    cx.listener(move |view, _, window, cx| view.open_snippets(id, window, cx)),
                ),
            );
        }
        if !embedded
            && super::Prefs::get(cx).settings.ai.enabled
            && self.path(tab.profile).is_some()
        {
            let disabled = self.tabs.iter().any(|tab| {
                self.query(tab.id)
                    .is_some_and(|query| query.running.is_some())
            });
            actions = actions.child(
                button("database-sql-ai", "sparkles", "SQL AI")
                    .when(disabled, |button| button.opacity(0.35))
                    .on_click(
                        cx.listener(move |view, _, window, cx| view.open_sql_ai(id, window, cx)),
                    ),
            );
        }
        if embedded && !query.postgres_write && (query.has_result() || query.note.is_some()) {
            actions = actions.child(
                button("database-show-table", "table", "Show table data").on_click(cx.listener(
                    move |view, _, _, cx| {
                        if let Some(query) = view.query_mut(id) {
                            if let Some(flag) = query.running.take() {
                                flag.store(true, Ordering::Relaxed);
                            }
                            query.postgres_run = None;
                            query.clear_result();
                            query.note = None;
                        }
                        view.reload(id, cx);
                    },
                )),
            );
        }
        if !embedded && self.query_engine(id).is_none() {
            actions = actions.child(
                button("database-format", "list-flat", "Format SQL").on_click(
                    cx.listener(move |view, _, window, cx| view.format_sql(id, window, cx)),
                ),
            );
        }
        bar.child(actions)
    }

    /// Toolbar, editor, resize handle, and whatever the last run left.
    fn template_tab(&self, id: u64, backwards: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.query(id) else { return };
        let handled = query.editor.update(cx, |editor, cx| {
            if !editor.focus_handle(cx).is_focused(window) {
                return false;
            }
            if !backwards && editor.completion_menu_state().open {
                return editor.route_overlay_action(
                    Box::new(Enter {
                        secondary: false,
                        shift: false,
                    }),
                    window,
                    cx,
                );
            }
            query.completion.templates.step(editor, backwards, cx)
        });
        if handled {
            cx.stop_propagation();
        }
    }

    pub(super) fn query_pane(&self, id: u64, theme: Theme, cx: &mut Context<Self>) -> Div {
        let pane = div().flex().flex_col().flex_1().min_h_0().min_w_0();
        let Some(query) = self.query(id) else {
            return pane;
        };
        let embedded = matches!(
            self.tabs.iter().find(|tab| tab.id == id),
            Some(Tab {
                content: Content::Table(_),
                ..
            })
        );
        let editor = query.editor.clone();
        let lines = editor.read(cx).value().split('\n').count().clamp(3, 10);
        let input = div()
            .flex_none()
            .min_h(px(64.))
            .font_family("Menlo")
            .text_size(ui_text(12.))
            .map(|input| match query.height {
                Some(height) => input.h(px(height)),
                None if embedded => input.h(px(lines as f32 * LINE + PADDING)).min_h_0(),
                None => input.h(relative(0.32)),
            })
            .child(
                Editor::new(&editor)
                    .appearance(false)
                    .bordered(false)
                    .h(relative(1.)),
            );
        let divider = div()
            .id("database-editor-divider")
            .flex()
            .flex_none()
            .items_center()
            .h(px(5.))
            .w_full()
            .cursor_row_resize()
            .child(div().h(px(1.)).w_full().bg(rgb(theme.line)))
            .on_drag(EditorDivider { tab: id }, |_, _, _, cx| cx.new(|_| Empty));
        let status = |text: String| {
            div()
                .mx(px(12.))
                .my(px(8.))
                .text_size(ui_text(11.))
                .text_color(rgb(theme.muted))
                .child(text)
        };
        let error = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .and_then(|tab| tab.error);
        pane.on_drag_move(
            cx.listener(move |view, event: &DragMoveEvent<EditorDivider>, _, cx| {
                if event.drag(cx).tab != id {
                    return;
                }
                // Below the 39px toolbar, leaving room for the results.
                let y = f32::from(event.event.position.y - event.bounds.top()) - 39.;
                let room = f32::from(event.bounds.size.height) - 144. - 39.;
                if let Some(query) = view.query_mut(id) {
                    query.height = Some(y.min(room).max(64.));
                    cx.notify();
                }
            }),
        )
        // Taken before the editor, so no newline is typed first.
        .capture_action(cx.listener(move |view, action: &Enter, window, cx| {
            if action.secondary {
                cx.stop_propagation();
                view.run(id, window, cx);
            }
        }))
        .capture_action(cx.listener(move |view, _: &IndentInline, window, cx| {
            view.template_tab(id, false, window, cx);
        }))
        .capture_action(cx.listener(move |view, _: &OutdentInline, window, cx| {
            view.template_tab(id, true, window, cx);
        }))
        .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            let key = &event.keystroke;
            if key.key == "escape"
                && let Some(query) = view.query(id)
            {
                query.completion.templates.clear();
            }
            if key.key == "space"
                && key.modifiers.control
                && !key.modifiers.platform
                && !key.modifiers.shift
                && !key.modifiers.alt
                && let Some(query) = view.query(id)
                && query.editor.focus_handle(cx).is_focused(window)
            {
                let editor = query.editor.clone();
                cx.stop_propagation();
                editor.update(cx, |editor, cx| editor.show_completions(window, cx));
                return;
            }
            if !embedded
                && key.key == "s"
                && key.modifiers.platform
                && !key.modifiers.shift
                && !key.modifiers.alt
                && !key.modifiers.control
            {
                cx.stop_propagation();
                view.query_save_shortcut(id, window, cx);
            }
        }))
        .child(self.query_toolbar(id, theme, cx))
        .child(input)
        .child(divider)
        .children(query.running.as_ref().map(|flag| {
            status(
                t(if flag.load(Ordering::Relaxed) {
                    "Canceling query…"
                } else {
                    "Running query…"
                })
                .to_owned(),
            )
        }))
        .children(
            error.map(|error| {
                status(rakit_core::i18n::translate(error)).text_color(rgb(theme.error))
            }),
        )
        .children(
            query
                .file
                .as_ref()
                .and_then(|file| file.error.as_ref())
                .map(|error| {
                    status(rakit_core::i18n::translate(error)).text_color(rgb(theme.error))
                }),
        )
        .children(query.note.clone().map(status))
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        database::{Command, DatabaseView, dialog::Dialog},
        prefs::Prefs,
    };
    use gpui::{AppContext, TestAppContext, VisualTestContext};
    use rakit_core::{DataDir, database, settings::Settings};

    fn settle(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn pages_and_edits_the_projected_query_source(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("rows.db");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE items(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
             WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<25)
             INSERT INTO items SELECT i, 'item ' || i FROM n;",
        )
        .unwrap();
        let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
        let profile = database::save_sqlite(&data, None, &path, Some("Query")).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Settings::default()));
        });
        let mut view = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let database = cx.new(|cx| DatabaseView::new(&data, cx));
            view = Some(database.clone());
            gpui_kit::base::Root::new(database, window, cx)
        });
        let view = view.unwrap();
        cx.executor().allow_parking();
        settle(cx);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.open_query(profile, "SELECT id, name AS title FROM items WHERE id > 3 ORDER BY id DESC LIMIT 12 OFFSET 2;".into(), window, cx);
            });
        });
        settle(cx);
        cx.simulate_keystrokes("cmd-enter");
        settle(cx);
        let id = view.read_with(cx, |view, _| view.active.unwrap());
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.command(Command::PageSize(id, 10), window, cx)
            });
        });
        settle(cx);
        assert_eq!(
            view.read_with(cx, |view, cx| {
                let grid = view.grid_view(id, cx).unwrap();
                (grid.data.rows.len(), grid.data.rows[0][0].clone())
            }),
            (10, Some("23".to_owned()))
        );
        cx.update(|_, cx| {
            view.update(cx, |view, cx| view.browse(id, cx, |grid| grid.offset = 10));
        });
        settle(cx);
        assert_eq!(
            view.read_with(cx, |view, cx| {
                let grid = view.grid_view(id, cx).unwrap();
                (grid.data.rows.len(), grid.data.rows[0][0].clone())
            }),
            (2, Some("13".to_owned()))
        );
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.command(Command::EditCell(id, 0, 1), window, cx);
                let Some(Dialog::Cell { input, name, .. }) = &view.dialog else {
                    panic!("projected cell editor did not open");
                };
                assert_eq!(name, "name");
                input.update(cx, |input, cx| input.set_value("changed", window, cx));
            });
        });
        settle(cx);
        cx.simulate_keystrokes("cmd-enter");
        settle(cx);
        let changed: String = db
            .query_row("SELECT name FROM items WHERE id=13", [], |row| row.get(0))
            .unwrap();
        assert_eq!(changed, "changed");
    }
}
