//! The SQL editor with its toolbar and results, ported from RaKit's
//! `QueryPane.tsx` (3cab6227). A query tab holds one; so does a table's Data
//! tab, where running something else replaces the table rows with its result.

use super::{Command, Content, DatabaseView, Tab, menu::Item, result};
use crate::icons::{icon, icon_button};
use crate::prefs::ui_text;
use crate::ui::{HandleLine, resize_handle};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{
    DeleteToBeginningOfLine, DeleteToEndOfLine, Editor, EditorState, Enter, IndentInline,
    InputEditsEvent, OutdentInline, Paste, RopeExt,
};
use rakit_core::{
    database::{postgres, sql, sqlite},
    i18n::{t, tf},
    theme::Theme,
};
use std::{
    cell::Cell,
    collections::{BTreeSet, HashMap},
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub(super) const MAX_QUERY_BYTES: usize = 64 * 1024;
const LINE: f32 = 17.;
const PADDING: f32 = 12.;
/// What the editor leaves for the result below it.
const RESULT: f32 = 230.;

enum Outcome {
    Raw(sqlite::Outcome),
    Projected(Box<sqlite::projected::ResultPage>),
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
    pub(super) detached: bool,
    pub(super) number: u64,
    pub(super) completion: Rc<super::completion::Provider>,
    _template_edits: Subscription,
    last_shortcut: Rc<Cell<Option<(Instant, usize, usize)>>>,
    tab_moves_focus: bool,
    connections: HashMap<(i64, Option<PathBuf>), ConnectionQuery>,
    pub rows: Option<sqlite::Rows>,
    pub projected: Option<sqlite::projected::ResultPage>,
    /// The statement behind `rows`, for Reload.
    pub(super) ran: String,
    pub note: Option<String>,
    pub running: Option<Arc<AtomicBool>>,
    postgres_run: Option<Task<()>>,
    postgres_write: bool,
    reload_raw: bool,
    pub grid: result::Grid,
    /// Set once the divider has been dragged.
    height: Option<f32>,
    divider_focus: FocusHandle,
    pane_height: Rc<Cell<f32>>,
    /// The page the table's `SELECT` was last written for.
    pub synced: (u32, u32),
}

fn selected_lines(sql: &str, selection: &Range<usize>) -> Range<usize> {
    let start = sql[..selection.start].rfind('\n').map_or(0, |at| at + 1);
    // A selection ending at the start of a line does not include that line.
    let last = if selection.is_empty() {
        selection.end
    } else {
        sql.floor_char_boundary(selection.end - 1)
    };
    let end = sql[last..].find('\n').map_or(sql.len(), |at| last + at + 1);
    start..end
}

fn split_line_end(text: &str) -> (&str, &str) {
    if let Some(body) = text.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = text.strip_suffix('\n') {
        (body, "\n")
    } else {
        (text, "")
    }
}

fn line_comments(
    sql: &str,
    selections: &[(Range<usize>, bool)],
) -> Vec<(Range<usize>, &'static str)> {
    let lines: BTreeSet<_> = selections
        .iter()
        .flat_map(|(selection, _)| {
            let range = selected_lines(sql, selection);
            let mut start = range.start;
            sql[range].split_inclusive('\n').filter_map(move |line| {
                let at = start;
                start += line.len();
                let trimmed = line.trim_start_matches([' ', '\t']);
                (!trimmed.trim().is_empty()).then_some((at, line.len() - trimmed.len()))
            })
        })
        .collect();
    let remove = lines
        .iter()
        .all(|(start, indent)| sql[start + indent..].starts_with("--"));
    let common = lines.iter().map(|(_, indent)| *indent).min().unwrap_or(0);
    lines
        .into_iter()
        .map(|(start, indent)| {
            if remove {
                let at = start + indent;
                let len = if sql[at..].starts_with("-- ") { 3 } else { 2 };
                (at..at + len, "")
            } else {
                let at = start + common;
                (at..at, "-- ")
            }
        })
        .collect()
}

impl Query {
    pub fn new(
        sql: String,
        profile: i64,
        relation: Option<String>,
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
                .language("sql")
                .line_number(true)
                .soft_wrap(true)
                .searchable(true)
                .placeholder("SELECT * FROM orders LIMIT 10;")
        });
        let last_shortcut = Rc::new(Cell::new(None));
        let template_edits = editor.update(cx, |editor, cx| {
            editor.lsp_mut().completion_provider = Some(completion.clone());
            editor.set_value(sql, window, cx);
            let templates = completion.templates.clone();
            let last_shortcut = last_shortcut.clone();
            cx.subscribe_self(move |editor, event: &InputEditsEvent, cx| {
                last_shortcut.set(None);
                templates.changed(editor, event, cx)
            })
        });
        Self {
            file: None,
            editor,
            detached: false,
            number: 0,
            completion,
            _template_edits: template_edits,
            last_shortcut,
            tab_moves_focus: false,
            connections: HashMap::new(),
            rows: None,
            projected: None,
            ran: String::new(),
            note: None,
            running: None,
            postgres_run: None,
            postgres_write: false,
            reload_raw: false,
            grid: result::Grid::new(window, cx),
            height: None,
            divider_focus: cx.focus_handle(),
            pane_height: Rc::default(),
            synced: (100, 0),
        }
    }

    pub(super) fn has_result(&self) -> bool {
        self.rows.is_some() || self.projected.is_some()
    }

    pub(super) fn clear_connection_results(&mut self, profile: i64) {
        for ((id, _), state) in &mut self.connections {
            if *id == profile {
                state.rows = None;
                state.projected = None;
                state.ran.clear();
                state.note = None;
                state.error = None;
                state.grid.reset_rows();
            }
        }
    }

    pub(super) fn detach(&mut self) {
        if let Some(running) = self.running.take() {
            running.store(true, Ordering::Release);
        }
        self.postgres_run = None;
        self.postgres_write = false;
        self.reload_raw = false;
        self.clear_result();
        self.note = None;
        self.ran.clear();
        self.last_shortcut.set(None);
        self.detached = true;
    }

    pub(super) fn clear_result(&mut self) {
        self.rows = None;
        self.projected = None;
    }

    pub(super) fn rename_relation(
        &mut self,
        engine: Option<postgres::Engine>,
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
            if let Some((size, offset)) =
                page_from_select(&table_statement(engine, old, 0, 0), editor.value().as_ref())
            {
                editor.set_value(table_statement(engine, new, size, offset), window, cx);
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
        Some(_) => qualified_select(name, size, offset),
        None => table_select(name, size, offset),
    }
}

fn page_from_select(prefix: &str, text: &str) -> Option<(u32, u32)> {
    let rest = text.trim_end().strip_prefix(prefix.strip_suffix("0;")?)?;
    let rest = rest.strip_suffix(';').unwrap_or(rest);
    let mut words = rest.split_ascii_whitespace();
    let size = words.next()?;
    let size = result::PAGE_SIZES
        .into_iter()
        .find(|option| option.to_string() == size)?;
    let offset = match words.next() {
        Some(keyword) if keyword.eq_ignore_ascii_case("OFFSET") => {
            let value = words.next()?;
            if !value.bytes().all(|digit| digit.is_ascii_digit()) {
                return None;
            }
            value.parse().ok()?
        }
        None => 0,
        _ => return None,
    };
    words.next().is_none().then_some((size, offset))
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
        if (tab.profile == profile && !query.detached)
            || query.running.is_some()
            || query.file.as_ref().is_some_and(|file| file.target_pending)
        {
            return;
        }
        if !self.supports_query_files(profile)
            && (query.file.is_some() || !self.postgres_query_available(profile))
        {
            return;
        }
        if tab.profile == profile {
            if let Some(query) = self.query_mut(id) {
                query.detached = false;
                query.last_shortcut.set(None);
                cx.notify();
            }
            return;
        }
        if self.save_file_target(id, profile, window, cx) {
            return;
        }
        self.apply_query_connection(id, profile, window, cx);
    }

    pub(super) fn apply_query_connection(
        &mut self,
        id: u64,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(previous) = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.profile)
        else {
            return;
        };
        let previous = (previous, self.path(previous));
        let path = self.path(profile);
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
        query.detached = false;
        query.completion.profile.set(profile);
        query.last_shortcut.set(None);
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
        if !self.can_open_tab(cx) {
            return;
        }
        self.next_query_number += 1;
        let mut query = Query::new(sql, profile, None, window, cx);
        query.number = self.next_query_number;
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
        if let Some(projected) = &table.query.projected {
            let editor = table.query.editor.read(cx);
            let draft = editor.value();
            let statement = if draft.as_ref() == table.query.ran {
                draft.as_ref()
            } else if let Some(engine) = engine {
                postgres::query::statement_at(engine, &draft, editor.cursor())
            } else {
                sql::statement_at(&draft, editor.cursor())
            };
            if statement == table.query.ran
                && let Some(text) =
                    sqlite::projected::page_sql(statement, projected.size, projected.offset)
                && draft.len() - statement.len() + text.len() <= MAX_QUERY_BYTES
            {
                let start = statement.as_ptr() as usize - draft.as_ptr() as usize;
                let start = draft[..start].encode_utf16().count();
                let end = start + statement.encode_utf16().count();
                table.query.ran.clone_from(&text);
                table.query.editor.update(cx, |editor, cx| {
                    editor.replace_text_in_range(Some(start..end), &text, window, cx);
                });
            }
            return;
        }
        let now = (table.grid.size, table.grid.offset);
        if table.query.synced == now {
            return;
        }
        let (size, offset) = table.query.synced;
        table.query.synced = now;
        let prefix = table_statement(engine, &table.name, 0, 0);
        let draft = table.query.editor.read(cx).value();
        if page_from_select(&prefix, &draft) == Some((size, offset)) {
            let text = table_statement(engine, &table.name, now.0, now.1);
            let end = draft.encode_utf16().count();
            table.query.editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(Some(0..end), &text, window, cx);
            });
        }
    }

    pub(super) fn fail(&mut self, id: u64, error: &'static str, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab(id) {
            tab.error = Some(error);
        }
        cx.notify();
    }

    pub(super) fn query_in_progress(&self) -> bool {
        self.tabs.iter().any(|tab| self.tab_running(tab.id))
    }

    pub(super) fn find_in_sql_editor(&self, window: &Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.active else {
            return false;
        };
        let Some(query) = self.query(id) else {
            return false;
        };
        if !query.editor.focus_handle(cx).contains_focused(window, cx) {
            return false;
        }
        query
            .editor
            .update(cx, |editor, cx| editor.open_search(false, cx));
        true
    }

    fn run_shortcut(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn run(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.run_editor(id, false, window, cx);
    }

    fn run_editor(&mut self, id: u64, explain: bool, window: &mut Window, cx: &mut Context<Self>) {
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
                super::plan::SQLITE_PREFIX
            };
            format!("{prefix}{statement}")
        } else {
            statement
        };
        self.run_statement(id, statement, window, cx);
    }

    pub(super) fn rerun(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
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
                    Ok(true) if statement.starts_with(super::plan::SQLITE_PREFIX) => view.finish(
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

    pub(super) fn query_engine(&self, id: u64) -> Option<postgres::Engine> {
        self.server_engine(self.tabs.iter().find(|tab| tab.id == id)?.profile)
    }

    pub(super) fn postgres_query_available(&self, profile: i64) -> bool {
        self.postgres_passwords.contains_key(&profile) && self.server_engine(profile).is_some()
    }

    pub(super) fn execute_postgres(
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
        let Some(runtime) = crate::pane::terminal_ai_runtime() else {
            return self.finish(id, &flag, Err("Unable to start the PostgreSQL worker."), cx);
        };
        let embedded = self.tabs.iter().find_map(|tab| match &tab.content {
            Content::Table(table) if tab.id == id => Some(table.name.clone()),
            _ => None,
        });
        let sql = statement.clone();
        let cancel = flag.clone();
        let paging = page.is_some();
        let mut job = super::PostgresJob(runtime.spawn(async move {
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

    /// Reuse the successful SELECT, its verified target, and current grid
    /// controls for reloads and page changes.
    pub(super) fn reload_projected(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(query) = self.query(id).filter(|query| query.projected.is_some()) else {
            return false;
        };
        if query.running.is_some() || query.file.as_ref().is_some_and(|file| file.target_pending) {
            return true;
        }
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return true;
        };
        if query
            .projected
            .as_ref()
            .is_some_and(|result| result.postgres)
        {
            let statement = query.ran.clone();
            let page = postgres::query::PageRequest {
                size: query.grid.size,
                offset: query.grid.offset,
                filters: query.grid.filters.clone(),
                sort: query.grid.sort.clone(),
            };
            let flag = Arc::new(AtomicBool::new(false));
            if let Some(query) = self.query_mut(id) {
                query.running = Some(flag.clone());
            }
            self.execute_postgres(id, statement, false, Some(page), flag, cx);
            return true;
        }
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

    pub(super) fn format_sql(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let format = match self.query_engine(id) {
            None => sql::format,
            Some(postgres::Engine::Postgres) => sql::format_postgres,
        };
        let Some(editor) = self.query(id).map(|query| query.editor.clone()) else {
            return;
        };
        let text = editor.read(cx).value();
        editor.focus_handle(cx).focus(window, cx);
        if text.trim().is_empty() {
            return;
        }
        if text.len() > MAX_QUERY_BYTES {
            return self.fail(id, "Unable to format SQL.", cx);
        }
        let Some(formatted) = format(&text) else {
            return self.fail(id, "Unable to format SQL.", cx);
        };
        if formatted.len() > MAX_QUERY_BYTES {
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

    pub(super) fn query_toolbar(&self, id: u64, theme: Theme, cx: &mut Context<Self>) -> Div {
        let button = |name: &'static str, glyph: &'static str, label: &'static str| {
            icon_button(name, glyph, t(label), theme).size(px(26.))
        };
        let bar = div().flex().flex_none().items_center().gap(px(6.));
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return bar;
        };
        let embedded = matches!(tab.content, Content::Table(_));
        let query = match &tab.content {
            Content::Table(table) => &table.query,
            Content::Query(query) => query,
            Content::Diagram(_) => return div(),
        };
        let label = self
            .profiles
            .iter()
            .find(|profile| !query.detached && profile.id == tab.profile)
            .map(|profile| profile.label.clone())
            .unwrap_or_else(|| t("Choose a connection").to_owned());
        let running = query.running.clone();
        let target_pending = query.file.as_ref().is_some_and(|file| file.target_pending);
        let run_blocked = self.busy || target_pending || self.query_in_progress();
        let mut bar = bar.when(!embedded, |bar| {
            bar.px(px(8.))
                .py(px(6.))
                .border_b_1()
                .border_color(rgb(theme.line))
        });
        bar = if embedded {
            bar.child(
                div()
                    .flex_1()
                    .text_right()
                    .min_w_0()
                    .truncate()
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.secondary))
                    .child(label),
            )
        } else {
            let busy = running.is_some() || target_pending || self.busy;
            bar.child(
                div()
                    .id("database-target")
                    .aria_label(t("Choose a connection"))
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
                    .child(div().min_w_0().truncate().child(if target_pending {
                        t("Saving…").to_owned()
                    } else {
                        label
                    }))
                    .child(icon("chevron-down", 12., theme.muted))
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        if busy {
                            return;
                        }
                        let items = view
                            .profiles
                            .iter()
                            .filter(|profile| {
                                view.supports_query_files(profile.id)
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
        if !embedded
            && self.writable
            && !query.detached
            && query.file.is_none()
            && self.supports_query_files(tab.profile)
        {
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
            Some(running) => crate::ui::action_button(
                "database-stop",
                "debug-stop",
                t("Cancel query"),
                theme.error,
                theme,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                if view
                    .query(id)
                    .is_some_and(|query| query.postgres_run.is_some() && !query.postgres_write)
                    && view.query_engine(id) != Some(postgres::Engine::Postgres)
                {
                    view.finish(id, &running, Err("Query canceled."), cx);
                } else {
                    running.store(true, Ordering::Release);
                    cx.notify();
                }
            })),
            None => {
                crate::ui::action_button("database-run", "play", t("Run"), theme.success, theme)
                    .bg(rgb(theme.control))
                    .tooltip({
                        let hint = "Run statement or selection";
                        move |window, cx| {
                            crate::ui::tooltip(format!(
                                "{} {}",
                                t(hint),
                                if cfg!(target_os = "linux") {
                                    "Ctrl+Enter"
                                } else {
                                    "⌘↩"
                                }
                            ))
                            .build(window, cx)
                        }
                    })
                    .when(run_blocked, |button| button.opacity(0.35))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !run_blocked {
                            view.run(id, window, cx);
                        }
                    }))
            }
        });
        actions = actions.child(
            button("database-plan", "list-tree", "Explain query plan")
                .tab_index(0)
                .when(run_blocked, |button| button.opacity(0.35))
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !run_blocked {
                        view.run_editor(id, true, window, cx);
                    }
                })),
        );
        if self.snippet_dialect(id).is_some() {
            actions = actions.child(
                button("database-snippets", "bookmark", "SQL snippets").on_click(
                    cx.listener(move |view, _, window, cx| view.open_snippets(id, window, cx)),
                ),
            );
        }
        if !embedded
            && !query.detached
            && super::Prefs::get(cx).settings.ai.enabled
            && super::Prefs::get(cx).settings.ai_features.sql
            && (self.path(tab.profile).is_some()
                || self.server_engine(tab.profile) == Some(postgres::Engine::Postgres))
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
        if embedded
            && !query.postgres_write
            && (query.running.is_none()
                || self.query_engine(id) != Some(postgres::Engine::Postgres))
            && (query.has_result() || query.note.is_some())
        {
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
        if !embedded
            && matches!(
                self.query_engine(id),
                None | Some(postgres::Engine::Postgres)
            )
        {
            actions = actions.child(
                button("database-format", "list-flat", "Format SQL").on_click(
                    cx.listener(move |view, _, window, cx| view.format_sql(id, window, cx)),
                ),
            );
        }
        bar.child(actions)
    }

    fn delete_sql_to_line_edge(
        &self,
        id: u64,
        end: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(query) = self.query(id) else {
            return false;
        };
        let editor = query.editor.read(cx);
        if !editor.focus_handle(cx).is_focused(window)
            || editor.is_composing()
            || !editor.is_editable()
        {
            return false;
        }
        let text = editor.value();
        let selections: Vec<_> = editor
            .selections()
            .into_iter()
            .map(|(range, reversed)| {
                if !range.is_empty() {
                    return (range, reversed);
                }
                let cursor = range.start;
                if end {
                    let tail = &text[cursor..];
                    let length = tail.find('\n').unwrap_or(tail.len());
                    let line = &tail[..length];
                    let end = line.strip_suffix('\r').unwrap_or(line).len();
                    (cursor..cursor + end, false)
                } else {
                    let start = text[..cursor].rfind('\n').map_or(0, |newline| newline + 1);
                    (start..cursor, true)
                }
            })
            .collect();
        if selections.iter().any(|(range, _)| !range.is_empty()) {
            query.editor.clone().update(cx, |editor, cx| {
                editor.begin_undo_group();
                editor.set_selections(selections, cx);
                editor.replace("", window, cx);
                editor.end_undo_group();
            });
        }
        true
    }

    fn rearrange_sql_lines(
        &self,
        id: u64,
        down: bool,
        duplicate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(query) = self.query(id) else {
            return false;
        };
        let editor = query.editor.read(cx);
        if !editor.focus_handle(cx).is_focused(window)
            || editor.is_composing()
            || !editor.is_editable()
        {
            return false;
        }
        let selections = editor.selections();
        let [(selection, reversed)] = selections.as_slice() else {
            return false;
        };
        let sql = editor.value();
        let lines = selected_lines(&sql, selection);
        let (before, after, move_to) = if duplicate {
            let (body, ending) = split_line_end(&sql[lines.clone()]);
            let separator = if ending.is_empty() {
                if sql[..lines.start].ends_with("\r\n") {
                    "\r\n"
                } else {
                    "\n"
                }
            } else {
                ending
            };
            let replacement = format!("{body}{separator}{body}{ending}");
            let move_to = if down {
                lines.start + body.len() + separator.len()
            } else {
                lines.start
            };
            (lines.clone(), replacement, move_to)
        } else {
            let (left, right) = if down {
                if lines.end == sql.len() {
                    return true;
                }
                let next = selected_lines(&sql, &(lines.end..lines.end));
                (lines.clone(), next)
            } else {
                if lines.start == 0 {
                    return true;
                }
                let previous = sql[..lines.start].rfind('\n').unwrap_or(0);
                let previous = selected_lines(&sql, &(previous..previous));
                (previous, lines.clone())
            };
            let (left_body, separator) = split_line_end(&sql[left.clone()]);
            let (right_body, ending) = split_line_end(&sql[right.clone()]);
            let replacement = format!("{right_body}{separator}{left_body}{ending}");
            let move_to = if down {
                left.start + right_body.len() + separator.len()
            } else {
                left.start
            };
            (left.start..right.end, replacement, move_to)
        };
        if duplicate && sql.len() - before.len() + after.len() > MAX_QUERY_BYTES {
            return true;
        }
        let range =
            sql[..before.start].encode_utf16().count()..sql[..before.end].encode_utf16().count();
        let limit = before.start + after.len();
        let span = (move_to + selection.start - lines.start).min(limit)
            ..(move_to + selection.end - lines.start).min(limit);
        query.editor.clone().update(cx, |editor, cx| {
            editor.begin_undo_group();
            editor.replace_text_in_range(Some(range), &after, window, cx);
            editor.set_selected_range_with_direction(span, *reversed, cx);
            editor.end_undo_group();
        });
        true
    }

    fn edit_sql_lines(
        &self,
        id: u64,
        comment: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(query) = self.query(id) else {
            return false;
        };
        let editor = query.editor.read(cx);
        if !editor.focus_handle(cx).is_focused(window)
            || editor.is_composing()
            || !editor.is_editable()
        {
            return false;
        }
        let sql = editor.value();
        let mut selections = editor.selections();
        if !comment {
            for (selection, _) in &mut selections {
                let mut range = selected_lines(&sql, selection);
                if range.end == sql.len() && !sql[range.clone()].ends_with('\n') && range.start > 0
                {
                    range.start -= if sql[..range.start].ends_with("\r\n") {
                        2
                    } else {
                        1
                    };
                }
                *selection = range;
            }
            if selections.iter().any(|(range, _)| !range.is_empty()) {
                query.editor.clone().update(cx, |editor, cx| {
                    editor.begin_undo_group();
                    editor.set_selections(selections, cx);
                    editor.replace("", window, cx);
                    editor.end_undo_group();
                });
            }
            return true;
        }
        let edits = line_comments(&sql, &selections);
        if edits.is_empty() {
            return true;
        }
        let mut changed = String::new();
        let mut copied = 0;
        for (range, replacement) in &edits {
            changed.push_str(&sql[copied..range.start]);
            changed.push_str(replacement);
            copied = range.end;
        }
        changed.push_str(&sql[copied..]);
        if changed.len() > MAX_QUERY_BYTES && changed.len() > sql.len() {
            return true;
        }
        let translate = |offset: usize| {
            let mut updated = offset;
            for (range, replacement) in edits.iter().take_while(|(range, _)| range.start <= offset)
            {
                updated += replacement.len();
                updated -= offset.min(range.end) - range.start;
            }
            updated
        };
        for (selection, _) in &mut selections {
            *selection = translate(selection.start)..translate(selection.end);
        }
        query.editor.clone().update(cx, |editor, cx| {
            editor.begin_undo_group();
            editor.replace_text_in_range(Some(0..sql.encode_utf16().count()), &changed, window, cx);
            editor.set_selections(selections, cx);
            editor.end_undo_group();
        });
        true
    }

    fn toggle_sql_tab_focus(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(query) = self.query_mut(id) else {
            return false;
        };
        if !query.editor.focus_handle(cx).is_focused(window) || query.editor.read(cx).is_composing()
        {
            return false;
        }
        query.tab_moves_focus = !query.tab_moves_focus;
        query.completion.templates.clear();
        query
            .editor
            .update(cx, |editor, cx| editor.dismiss_lsp_overlays(cx));
        let message = if query.tab_moves_focus {
            "Tab moves focus"
        } else {
            "Tab indents SQL"
        };
        self.toast(message, window, cx);
        true
    }

    /// Toolbar, editor, resize handle, and whatever the last run left.
    fn template_tab(&self, id: u64, backwards: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.query(id) else { return };
        if query.tab_moves_focus
            && query.editor.focus_handle(cx).is_focused(window)
            && !query.editor.read(cx).is_composing()
        {
            cx.stop_propagation();
            if backwards {
                window.focus_prev(cx);
            } else {
                window.focus_next(cx);
            }
            return;
        }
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
        let pane = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0();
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
        let state = editor.read(cx);
        let lines = state.value().split('\n').count().clamp(1, 10);
        let line = state.line_height().map_or(LINE, f32::from);
        let min = if embedded { line + PADDING } else { 64. };
        let room = query.pane_height.get();
        // Below the 39px toolbar, keep the result's header and some rows.
        let max = (room - RESULT - 39.).max(min);
        let max = if embedded {
            max.min(line * 10. + PADDING)
        } else {
            max
        };
        let automatic = if embedded {
            (state.content_height_f64() as f32).max(lines as f32 * line + PADDING)
        } else {
            room * 0.32
        };
        let preferred = query.height.unwrap_or(automatic).clamp(min, max);
        let pane_height = query.pane_height.clone();
        let measure = canvas(
            move |bounds, window, _| {
                let height = f32::from(bounds.size.height);
                if pane_height.replace(height) != height {
                    window.request_animation_frame();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        let pane = pane.child(measure);
        let measure_editor = editor.clone();
        let input = div()
            .flex_none()
            .min_h(px(min.min(64.)))
            .font_family("Menlo")
            .text_size(ui_text(12.))
            .h(px(preferred))
            .child(crate::ui::scale_rem(
                // GPUI Kit uses 0.875 rem for its completion rows.
                12. / 14.,
                Editor::new(&editor)
                    .appearance(false)
                    .bordered(false)
                    .h(relative(1.)),
            ))
            .when(embedded && query.height.is_none(), |input| {
                input.on_children_prepainted(move |_, window, cx| {
                    let measured = measure_editor.read(cx).content_height_f64() as f32;
                    let next = measured.max(lines as f32 * line + PADDING).clamp(min, max);
                    if (next - preferred).abs() > 0.5 {
                        window.request_animation_frame();
                    }
                })
            });
        let divider = resize_handle(
            "database-editor-divider",
            Axis::Vertical,
            HandleLine::Middle,
            false,
            theme,
        )
        .track_focus(&query.divider_focus)
        .tab_index(0)
        .aria_label(t("Resize SQL editor"))
        .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
            if let Some(query) = view.query_mut(id) {
                query.divider_focus.focus(window, cx);
                if event.click_count() == 2 {
                    query.height = None;
                    cx.notify();
                }
            }
        }))
        .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
            let key = &event.keystroke;
            if key.modifiers.platform || key.modifiers.alt || key.modifiers.control {
                return;
            }
            let height = match key.key.as_str() {
                "up" => preferred - 10.,
                "down" => preferred + 10.,
                "home" => min,
                "end" => max,
                _ => return,
            };
            if let Some(query) = view.query_mut(id) {
                query.height = Some(height.clamp(min, max));
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .w_full()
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
                if let Some(query) = view.query_mut(id) {
                    query.height = Some(y.clamp(min, max));
                    cx.notify();
                }
            }),
        )
        .capture_action(cx.listener(move |view, _: &Paste, window, cx| {
            let Some(query) = view.query(id) else {
                return;
            };
            let editor = query.editor.read(cx);
            if !query.editor.focus_handle(cx).is_focused(window) {
                return;
            }
            let Some(text) = cx
                .read_from_clipboard()
                .and_then(|clipboard| clipboard.text())
            else {
                return;
            };
            let selections = editor.selections();
            let removed: usize = selections.iter().map(|(range, _)| range.len()).sum();
            let lines = text.split_terminator('\n');
            let inserted = if selections.len() > 1 && lines.clone().count() == selections.len() {
                lines
                    .map(|line| line.strip_suffix('\r').unwrap_or(line).len())
                    .sum()
            } else {
                text.len().saturating_mul(selections.len())
            };
            if inserted >= removed
                && editor.text().len().saturating_add(inserted - removed) > MAX_QUERY_BYTES
            {
                cx.stop_propagation();
            }
        }))
        // Taken before the editor, so no newline is typed first.
        .capture_action(cx.listener(move |view, action: &Enter, window, cx| {
            if action.secondary
                && !action.shift
                && view
                    .query(id)
                    .is_some_and(|query| query.editor.focus_handle(cx).is_focused(window))
            {
                cx.stop_propagation();
                view.run_shortcut(id, window, cx);
            }
        }))
        .capture_action(
            cx.listener(move |view, _: &DeleteToBeginningOfLine, window, cx| {
                if view.delete_sql_to_line_edge(id, false, window, cx) {
                    cx.stop_propagation();
                }
            }),
        )
        .capture_action(cx.listener(move |view, _: &DeleteToEndOfLine, window, cx| {
            if view.delete_sql_to_line_edge(id, true, window, cx) {
                cx.stop_propagation();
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
            if key.key.eq_ignore_ascii_case("m")
                && key.modifiers.control
                && key.modifiers.shift
                && !key.modifiers.alt
                && !key.modifiers.platform
                && !event.is_held
                && view.toggle_sql_tab_focus(id, window, cx)
            {
                cx.stop_propagation();
                return;
            }
            if key.modifiers.alt
                && !key.modifiers.platform
                && !key.modifiers.control
                && matches!(key.key.as_str(), "up" | "down")
                && view.rearrange_sql_lines(id, key.key == "down", key.modifiers.shift, window, cx)
            {
                cx.stop_propagation();
                return;
            }
            if key.modifiers.platform && !key.modifiers.alt && !key.modifiers.control {
                let comment = key.key == "/" && !key.modifiers.shift;
                let delete_line = key.key == "k" && key.modifiers.shift;
                if (comment || delete_line) && view.edit_sql_lines(id, comment, window, cx) {
                    cx.stop_propagation();
                    return;
                }
            }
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
        // A table tab shows these actions in its header row.
        .children((!embedded).then(|| self.query_toolbar(id, theme, cx)))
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
    use gpui::{AppContext, Modifiers, TestAppContext, VisualTestContext, point, px};
    use rakit_core::{DataDir, database, settings::Settings};

    fn settle(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    }

    #[gpui::test]
    fn startup_restores_database_tab_order_and_active_table(cx: &mut TestAppContext) {
        use crate::workspace::state::{Database, DatabaseContent, DatabaseTab};
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        let path = root.path().join("items.sqlite");
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE items(id INTEGER PRIMARY KEY)")
            .unwrap();
        let profile = database::save_sqlite(&data, None, &path, Some("Items")).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Settings::default()));
        });
        let (view, cx) = cx.add_window_view(|_, cx| {
            let mut view = DatabaseView::new(&data, cx);
            view.restore_view(Some(Database {
                width: Some(280.),
                tabs: vec![
                    DatabaseTab {
                        profile,
                        content: DatabaseContent::Query,
                        table: None,
                        diagram: None,
                    },
                    DatabaseTab {
                        profile,
                        content: DatabaseContent::Table {
                            name: "items".into(),
                            properties: true,
                            diagram: false,
                        },
                        table: None,
                        diagram: None,
                    },
                ],
                active: Some(1),
                ..Default::default()
            }));
            view
        });
        cx.executor().allow_parking();
        settle(cx);
        view.read_with(cx, |view, cx| {
            let saved = view.saved_view(cx).unwrap();
            assert_eq!(saved.width, Some(280.));
            assert_eq!(saved.active, Some(1));
            assert_eq!(saved.tabs[0].content, DatabaseContent::Query);
            assert!(matches!(&saved.tabs[1].content,
                DatabaseContent::Table { name, properties: true, .. } if name == "items"));
        });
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
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                let id = view.active.unwrap();
                view.run_editor(id, true, window, cx);
            })
        });
        settle(cx);
        view.read_with(cx, |view, _| {
            let query = view.query(view.active.unwrap()).unwrap();
            assert!(query.ran.starts_with(super::super::plan::SQLITE_PREFIX));
            assert!(
                query.rows.as_ref().unwrap().rows[0][3]
                    .as_deref()
                    .unwrap()
                    .starts_with("SEARCH")
            );
        });
        cx.simulate_keystrokes(if cfg!(target_os = "linux") {
            "ctrl-enter"
        } else {
            "cmd-enter"
        });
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
                view.command(Command::EditCell(id, 0, 1), window, cx)
            });
        });
        settle(cx);
        let dialog = cx.debug_bounds("database-dialog").unwrap();
        cx.simulate_click(dialog.center(), Modifiers::default());
        assert!(view.read_with(cx, |view, _| matches!(
            view.dialog,
            Some(Dialog::Cell { .. })
        )));
        cx.simulate_click(point(px(4.), px(4.)), Modifiers::default());
        assert!(view.read_with(cx, |view, _| view.dialog.is_none()));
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
        cx.simulate_keystrokes(if cfg!(target_os = "linux") {
            "ctrl-enter"
        } else {
            "cmd-enter"
        });
        settle(cx);
        let changed: String = db
            .query_row("SELECT name FROM items WHERE id=13", [], |row| row.get(0))
            .unwrap();
        assert_eq!(changed, "changed");
    }
}
