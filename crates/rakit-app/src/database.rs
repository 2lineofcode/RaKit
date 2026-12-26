//! The Database Vault page, ported from RaKit's `features/database` (3cab6227).
//!
//! SQLite only for now. Every file read runs on the background executor, and a
//! reply for a tab that has since been reloaded or closed is dropped.

mod ai;
mod completion;
mod diagram;
mod dialog;
mod edit;
mod explorer;
mod files;
mod grid;
mod keys;
mod menu;
mod properties;
mod query;
mod result;
mod schema;
mod search_documents;
mod snippets;
mod tabs;
mod templates;
mod wizard;

use crate::prefs::{Prefs, ui_text};
use gpui::{prelude::*, *};
use rakit_core::{
    DataDir,
    database::{self, Profile, export, postgres, sqlite},
    i18n::t,
    theme::Theme,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use zeroize::Zeroizing;

pub const CONTEXT: &str = "Database";
/// Open tabs kept in memory, as in RaKit.
const TABS: usize = 12;

actions!(
    database,
    [AddConnection, RefreshAll, FilterObjects, FormatSql]
);

/// What a menu entry or a row action does.
#[derive(Clone)]
pub enum Command {
    Open(i64),
    Close(i64),
    Query(i64),
    Files(files::FileCommand),
    Rename(i64),
    EditConnection(i64),
    Locate(i64),
    Remove(i64),
    Data(i64, String),
    Structure(i64, String),
    Diagram(i64, Option<String>),
    EditTable(i64, String),
    /// A query tab holding a `SELECT` of the relation.
    Select(i64, String),
    CollapseAll,
    CloseAll,
    CloseOthers(u64),
    CloseTabs,
    Reload(u64),
    PageSize(u64, u32),
    CopyResults(u64),
    ExportResults(u64),
    AddRow(u64),
    EditRow(u64, usize),
    DuplicateRow(u64, usize),
    /// Rows as (index, number).
    DeleteRows(u64, Vec<(usize, usize)>),
    CopyCell(u64, usize, usize),
    CopyRow(u64, usize),
    EditCell(u64, usize, usize),
    /// Chosen in the column filter dialog.
    Operator(sqlite::Operator),
    /// Move a query tab to another connection.
    Target(u64, i64),
}

enum Catalog {
    Loading,
    Ready(sqlite::Catalog),
    Postgres(postgres::Catalog),
    Failed(&'static str),
}

struct PostgresJob<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for PostgresJob<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Table {
    keys: Option<Entity<keys::Browser>>,
    postgres_relation: Option<postgres::Relation>,
    search_clause: Option<String>,
    name: String,
    page: Option<sqlite::Page>,
    grid: result::Grid,
    query: query::Query,
    structure: Option<sqlite::Structure>,
    properties: bool,
    diagram: Option<Entity<diagram::Diagram>>,
    show_diagram: bool,
    section: properties::Section,
    /// The definition was just copied.
    copied: bool,
}

enum Content {
    Table(Box<Table>),
    Query(Box<query::Query>),
    Diagram(Entity<diagram::Diagram>),
}

struct Tab {
    id: u64,
    profile: i64,
    content: Content,
    error: Option<&'static str>,
    /// Bumped for each load so an older reply cannot replace a newer one.
    generation: u64,
    load: Option<Task<()>>,
}

pub struct DatabaseView {
    data: DataDir,
    writable: bool,
    focus: FocusHandle,
    profiles: Vec<Profile>,
    catalogs: HashMap<i64, Catalog>,
    catalog_tasks: HashMap<i64, Task<()>>,
    postgres_passwords: HashMap<i64, Arc<Zeroizing<Vec<u8>>>>,
    collapsed: Vec<i64>,
    explorer: explorer::Explorer,
    documents: files::Documents,
    menu: Option<menu::Menu>,
    dialog: Option<dialog::Dialog>,
    tabs: Vec<Tab>,
    active: Option<u64>,
    next_id: u64,
    error: Option<&'static str>,
    dialog_error: Option<&'static str>,
    dialog_focus: FocusHandle,
    /// A row change is being written.
    busy: bool,
}

impl DatabaseView {
    pub fn new(data: &DataDir, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            data: data.clone(),
            writable: data.is_writable(),
            focus: cx.focus_handle(),
            profiles: Vec::new(),
            catalogs: HashMap::new(),
            catalog_tasks: HashMap::new(),
            postgres_passwords: HashMap::new(),
            collapsed: Vec::new(),
            explorer: explorer::Explorer::new(cx),
            documents: files::Documents::default(),
            menu: None,
            dialog: None,
            tabs: Vec::new(),
            active: None,
            next_id: 0,
            error: None,
            dialog_error: None,
            dialog_focus: cx.focus_handle(),
            busy: false,
        };
        view.load_profiles(None, cx);
        view
    }

    pub fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn open_profile(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.close_search(window, cx);
        if matches!(
            self.catalogs.get(&id),
            Some(Catalog::Ready(_) | Catalog::Postgres(_))
        ) {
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
                            view.profiles = profiles;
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

    /// Reload the saved profiles, then open `open` if it was just added.
    fn load_profiles(&mut self, open: Option<i64>, cx: &mut Context<Self>) {
        let data = self.data.clone();
        cx.spawn(async move |view, cx| {
            let loaded = cx
                .background_spawn(async move { database::profiles(&data) })
                .await;
            let _ = view.update(cx, |view, cx| {
                match loaded {
                    Ok(profiles) => view.profiles = profiles,
                    Err(error) => view.error = Some(error),
                }
                if let Some(id) = open {
                    view.open_catalog(id, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn server_engine(&self, profile: i64) -> Option<postgres::Engine> {
        self.profiles
            .iter()
            .find(|entry| entry.id == profile)
            .and_then(|entry| entry.postgres.as_ref())
            .map(|target| target.engine)
    }

    fn path(&self, profile: i64) -> Option<PathBuf> {
        self.profiles
            .iter()
            .find(|entry| entry.id == profile)?
            .path
            .clone()
    }

    fn open_catalog(&mut self, profile: i64, cx: &mut Context<Self>) {
        self.collapsed.retain(|id| *id != profile);
        self.refresh_catalog(profile, cx);
    }

    fn request_catalog(&mut self, profile: i64, window: &mut Window, cx: &mut Context<Self>) {
        let postgres = self
            .profiles
            .iter()
            .any(|entry| entry.id == profile && entry.postgres.is_some());
        if postgres && !self.postgres_passwords.contains_key(&profile) {
            self.open_postgres_password(profile, window, cx);
        } else {
            self.open_catalog(profile, cx);
        }
    }

    fn refresh_catalog(&mut self, profile: i64, cx: &mut Context<Self>) {
        let Some(entry) = self.profiles.iter().find(|entry| entry.id == profile) else {
            return;
        };
        let (path, postgres) = (entry.path.clone(), entry.postgres.clone());
        let password = self.postgres_passwords.get(&profile).cloned();
        if path.is_none() && (postgres.is_none() || password.is_none()) {
            return;
        }
        self.catalogs.entry(profile).or_insert(Catalog::Loading);
        let task = cx.spawn(async move |view, cx| {
            let loaded = if let Some(path) = path {
                cx.background_spawn(async move { sqlite::catalog(&path).map(Catalog::Ready) })
                    .await
            } else if let (Some(target), Some(runtime)) =
                (postgres, crate::pane::terminal_ai_runtime())
            {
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
                if loaded.is_err()
                    && (loaded
                        .as_ref()
                        .is_err_and(|error| postgres::authentication_failed(error))
                        || !matches!(view.catalogs.get(&profile), Some(Catalog::Postgres(_))))
                {
                    view.postgres_passwords.remove(&profile);
                }
                match loaded {
                    Ok(loaded) => {
                        view.catalogs.insert(profile, loaded);
                        view.explorer.forget(profile);
                        view.refresh_diagrams(profile, cx);
                    }
                    Err(error)
                        if matches!(
                            view.catalogs.get(&profile),
                            Some(Catalog::Ready(_) | Catalog::Postgres(_))
                        ) =>
                    {
                        view.error = Some(error);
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

    fn toggle_profile(&mut self, profile: i64, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(
            self.catalogs.get(&profile),
            Some(Catalog::Ready(_) | Catalog::Postgres(_))
        ) {
            self.request_catalog(profile, window, cx);
        } else if self.collapsed.contains(&profile) {
            self.collapsed.retain(|id| *id != profile);
        } else {
            self.collapsed.push(profile);
        }
        cx.notify();
    }

    fn close_connection(&mut self, profile: i64, cx: &mut Context<Self>) {
        self.postgres_passwords.remove(&profile);
        self.catalog_tasks.remove(&profile);
        self.catalogs.remove(&profile);
        self.explorer.forget(profile);
        let closing: Vec<_> = self
            .tabs
            .iter()
            .filter(|tab| {
                tab.profile == profile
                    || self
                        .query(tab.id)
                        .and_then(|query| query.file.as_ref())
                        .is_some_and(|file| file.source.owner == profile)
            })
            .map(|tab| tab.id)
            .collect();
        for id in closing {
            self.close_tab(id, cx);
        }
        cx.notify();
    }

    fn command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Open(id) => self.request_catalog(id, window, cx),
            Command::Close(id) => self.close_connection(id, cx),
            Command::Files(command) => self.file_command(command, window, cx),
            Command::Query(id) => self.open_query(id, String::new(), window, cx),
            Command::Rename(id) => self.start_rename(id, window, cx),
            Command::EditConnection(id) => self.edit_postgres_connection(id, window, cx),
            Command::Locate(id) => self.choose_file(Some(id), cx),
            Command::Remove(id) => self.confirm_remove(id, window, cx),
            Command::Data(profile, name) => self.open_relation(profile, name, false, window, cx),
            Command::Structure(profile, name) => {
                self.open_relation(profile, name, true, window, cx)
            }
            Command::EditTable(profile, name) => {
                if self.can_edit_schema(profile, &name) {
                    self.open_relation(profile, name.clone(), true, window, cx);
                    if self.current_relation() == Some((profile, name.as_str()))
                        && let Some(id) = self.active
                    {
                        self.edit_schema(id, schema::Area::Table, window, cx);
                    }
                }
            }
            Command::Diagram(profile, name) => self.open_diagram(profile, name, window, cx),
            Command::Select(profile, name) => {
                let sql = query::table_statement(self.server_engine(profile), &name, 100, 0);
                self.open_query(profile, sql, window, cx);
            }
            Command::CollapseAll => {
                self.collapsed = self.catalogs.keys().copied().collect();
            }
            Command::CloseAll => {
                let open: Vec<_> = self.catalogs.keys().copied().collect();
                for id in open {
                    self.close_connection(id, cx);
                }
            }
            Command::CloseOthers(keep) => {
                let others: Vec<_> = self.tabs.iter().map(|tab| tab.id).collect();
                for id in others.into_iter().filter(|id| *id != keep) {
                    self.close_tab(id, cx);
                }
                self.active = Some(keep);
            }
            Command::CloseTabs => {
                let all: Vec<_> = self.tabs.iter().map(|tab| tab.id).collect();
                for id in all {
                    self.close_tab(id, cx);
                }
            }
            Command::Target(id, profile) => {
                self.switch_query_connection(id, profile, window, cx);
            }
            Command::Reload(id) if self.query(id).is_some_and(|query| query.rows.is_some()) => {
                self.rerun(id, window, cx)
            }
            Command::Reload(id) => {
                if let Some(grid) = self.grid_mut(id) {
                    grid.reset_rows();
                }
                self.reload(id, cx);
            }
            Command::PageSize(id, size) => self.browse(id, cx, |grid| {
                grid.size = size;
                grid.offset = 0;
            }),
            Command::CopyResults(id) => self.open_results(id, true, window, cx),
            Command::ExportResults(id) => self.open_results(id, false, window, cx),
            Command::AddRow(id) => self.open_form(id, edit::RowAction::Add, None, window, cx),
            Command::EditRow(id, row) => {
                self.open_form(id, edit::RowAction::Edit, Some(row), window, cx)
            }
            Command::DuplicateRow(id, row) => {
                self.open_form(id, edit::RowAction::Duplicate, Some(row), window, cx)
            }
            Command::DeleteRows(id, rows) => self.open_delete(id, &rows, window, cx),
            Command::CopyCell(id, row, column) => {
                let value = self.grid_view(id, cx).and_then(|view| {
                    let value = view.data.rows.get(row)?.get(column)?;
                    Some(value.clone().unwrap_or_else(|| "NULL".into()))
                });
                if let Some(value) = value {
                    cx.write_to_clipboard(ClipboardItem::new_string(value));
                }
            }
            Command::CopyRow(id, row) => {
                let text = self
                    .grid_view(id, cx)
                    .and_then(|view| view.data.rows.get(row).map(|row| export::tsv_row(row)));
                if let Some(text) = text {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            Command::EditCell(id, row, column) => self.open_cell(id, row, column, window, cx),
            Command::Operator(chosen) => {
                if let Some(dialog::Dialog::Filter { operator, .. }) = &mut self.dialog {
                    *operator = chosen;
                }
            }
        }
        cx.notify();
    }

    fn open_relation(
        &mut self,
        profile: i64,
        name: String,
        properties: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let relation = name.clone();
        self.open_table(profile, name, window, cx);
        let shown = self.active.and_then(|id| {
            let tab = self.tabs.iter().find(|tab| tab.id == id)?;
            match &tab.content {
                Content::Table(table) if tab.profile == profile && table.name == relation => {
                    Some((id, table.properties, table.show_diagram))
                }
                _ => None,
            }
        });
        if let Some((id, shown, er)) = shown
            && (shown != properties || er)
        {
            self.change_table(id, cx, |table| {
                table.properties = properties;
                table.show_diagram = false;
            });
        }
    }

    /// The relation of the active table tab, highlighted in the tree.
    fn current_relation(&self) -> Option<(i64, &str)> {
        let tab = self.tabs.iter().find(|tab| Some(tab.id) == self.active)?;
        match &tab.content {
            Content::Table(table) => Some((tab.profile, &table.name)),
            _ => None,
        }
    }

    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        let open: Vec<_> = self.catalogs.keys().copied().collect();
        for profile in open {
            self.refresh_catalog(profile, cx);
        }
        if let Some(id) = self.active {
            self.reload(id, cx);
        }
    }

    /// Choose a SQLite file, for a new profile or to relocate `id`.
    pub fn choose_file(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        if !self.writable {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t("Choose SQLite file").into()),
        });
        let data = self.data.clone();
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let saved = cx
                .background_spawn(async move { database::save_sqlite(&data, id, &path, None) })
                .await;
            let _ = view.update(cx, |view, cx| {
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

    fn change_profile(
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

    fn tab(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    fn push_tab(&mut self, profile: i64, content: Content, cx: &mut Context<Self>) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.tabs.push(Tab {
            id,
            profile,
            content,
            error: None,
            generation: 0,
            load: None,
        });
        self.active = Some(id);
        cx.notify();
        id
    }

    fn open_table(
        &mut self,
        profile: i64,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.tabs.iter().find(|tab| {
            tab.profile == profile
                && matches!(&tab.content, Content::Table(table) if table.name == name)
        });
        if let Some(tab) = open {
            self.active = Some(tab.id);
            cx.notify();
            return;
        }
        if self.tabs.len() >= TABS {
            self.error = Some("Close a tab before opening another.");
            cx.notify();
            return;
        }
        let postgres_relation = match self.catalogs.get(&profile) {
            Some(Catalog::Postgres(catalog)) => catalog
                .relations
                .iter()
                .find(|relation| relation.qualified() == name)
                .cloned()
                .or_else(|| postgres::Relation::from_qualified(&name)),
            _ => None,
        };
        let keys = if self
            .server_engine(profile)
            .is_some_and(postgres::Engine::key_value)
        {
            let target = self
                .profiles
                .iter()
                .find(|entry| entry.id == profile)
                .and_then(|entry| entry.postgres.clone());
            let (Some(target), Some(password)) =
                (target, self.postgres_passwords.get(&profile).cloned())
            else {
                return;
            };
            Some(cx.new(|cx| keys::Browser::new(target, password, self.writable, window, cx)))
        } else {
            None
        };
        let engine = self.server_engine(profile);
        let search = engine.is_some_and(postgres::Engine::search);
        let sql = if search {
            "{\n  \"match_all\": {}\n}".to_owned()
        } else {
            query::table_statement(engine, &name, 100, 0)
        };
        let mut grid = result::Grid::new(window, cx);
        if engine == Some(postgres::Engine::MongoDB) {
            grid.size = 20;
        }
        let table = Table {
            keys,
            postgres_relation,
            search_clause: None,
            query: query::Query::new(sql, profile, Some(name.clone()), search, window, cx),
            name,
            page: None,
            grid,
            structure: None,
            properties: false,
            diagram: None,
            show_diagram: false,
            section: Default::default(),
            copied: false,
        };
        let id = self.push_tab(profile, Content::Table(Box::new(table)), cx);
        if self
            .server_engine(profile)
            .is_none_or(|engine| !engine.key_value())
        {
            self.reload(id, cx);
        }
    }

    /// Change what a table tab shows, then read it again.
    fn change_table(&mut self, id: u64, cx: &mut Context<Self>, change: impl FnOnce(&mut Table)) {
        if let Some(Tab {
            content: Content::Table(table),
            ..
        }) = self.tab(id)
        {
            change(table);
            self.reload(id, cx);
        }
    }

    fn reload(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(profile) = self.tab(id).map(|tab| tab.profile) else {
            return;
        };
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        if let Content::Table(table) = &tab.content
            && let Some(keys) = &table.keys
        {
            keys.update(cx, |keys, cx| keys.reload(cx));
            return;
        }
        let diagram = match &tab.content {
            Content::Diagram(diagram) => Some(diagram.clone()),
            Content::Table(table) if table.show_diagram => table.diagram.clone(),
            _ => None,
        };
        if let Some(diagram) = diagram {
            if let Some(source) = self.diagram_source(profile) {
                diagram.update(cx, |diagram, cx| diagram.load(source, cx));
            }
            return;
        }
        if let Some(target) = self
            .profiles
            .iter()
            .find(|entry| entry.id == profile)
            .and_then(|entry| entry.postgres.clone())
        {
            if let Some(password) = self.postgres_passwords.get(&profile).cloned() {
                self.reload_postgres(id, target, password, cx);
            }
            return;
        }
        let Some(path) = self.path(profile) else {
            return;
        };
        let properties = matches!(&tab.content, Content::Table(table) if table.properties);
        if !properties && self.reload_projected(id, cx) {
            return;
        }
        let Some(tab) = self.tab(id) else {
            return;
        };
        let Content::Table(table) = &tab.content else {
            return;
        };
        tab.generation += 1;
        let generation = tab.generation;
        let name = table.name.clone();
        let properties = table.properties;
        let (offset, size) = (table.grid.offset, table.grid.size);
        let (sort, filters) = (table.grid.sort.clone(), table.grid.filters.clone());
        cx.spawn(async move |view, cx| {
            let loaded = cx
                .background_spawn(async move {
                    if properties {
                        sqlite::structure(&path, &name).map(Err)
                    } else {
                        sqlite::preview(&path, &name, offset, size, sort.as_ref(), &filters).map(Ok)
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let Some(tab) = view.tab(id).filter(|tab| tab.generation == generation) else {
                    return;
                };
                tab.error = loaded.as_ref().err().copied();
                if let (Content::Table(table), Ok(loaded)) = (&mut tab.content, loaded) {
                    match loaded {
                        Ok(page) => {
                            // Selected indices belong to the page they were made on.
                            table.grid.reset_rows();
                            table.page = Some(page);
                        }
                        Err(structure) => table.structure = Some(structure),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reload_postgres(
        &mut self,
        id: u64,
        target: postgres::Target,
        password: Arc<Zeroizing<Vec<u8>>>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab(id) else {
            return;
        };
        let Content::Table(table) = &mut tab.content else {
            return;
        };
        let Some(relation) = table.postgres_relation.clone() else {
            return;
        };
        let Some(runtime) = crate::pane::terminal_ai_runtime() else {
            tab.error = Some("Unable to start the PostgreSQL worker.");
            cx.notify();
            return;
        };
        let properties = table.properties;
        let (offset, size) = (table.grid.offset, table.grid.size);
        let (sort, filters) = (table.grid.sort.clone(), table.grid.filters.clone());
        if properties {
            table.structure = None;
        } else {
            table.page = None;
        }
        let search = target.engine.search();
        let clause = table.search_clause.clone();
        if search {
            table.query.running = (!properties).then(|| Arc::new(AtomicBool::new(false)));
        }
        tab.error = None;
        let mut job = PostgresJob(runtime.spawn(async move {
            if properties {
                postgres::structure(&target, &password, &relation)
                    .await
                    .map(Err)
            } else if search {
                postgres::search_preview(
                    &target,
                    &password,
                    &relation,
                    offset,
                    size,
                    sort.as_ref(),
                    &filters,
                    clause.as_deref(),
                )
                .await
                .map(Ok)
            } else {
                postgres::preview(
                    &target,
                    &password,
                    &relation,
                    offset,
                    size,
                    sort.as_ref(),
                    &filters,
                )
                .await
                .map(Ok)
            }
        }));
        tab.generation += 1;
        let generation = tab.generation;
        tab.load = Some(cx.spawn(async move |view, cx| {
            let loaded = (&mut job.0)
                .await
                .unwrap_or(Err("Unable to read PostgreSQL table data."));
            let _ = view.update(cx, |view, cx| {
                let Some(tab) = view.tab(id).filter(|tab| tab.generation == generation) else {
                    return;
                };
                tab.error = loaded.as_ref().err().copied();
                if search && let Content::Table(table) = &mut tab.content {
                    table.query.running = None;
                }
                if let (Content::Table(table), Ok(loaded)) = (&mut tab.content, loaded) {
                    match loaded {
                        Ok(page) => {
                            table.grid.reset_rows();
                            table.page = Some(page);
                        }
                        Err(structure) => table.structure = Some(structure),
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn close_active(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.active else {
            return false;
        };
        self.close_tab(id, cx);
        true
    }

    fn close_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.save_query_file(id, true, cx) {
            return;
        }
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        if matches!(&self.dialog, Some(dialog::Dialog::SqlAi(dialog)) if dialog.tab == id) {
            self.dismiss_sql_ai(cx);
        }
        if matches!(&self.dialog, Some(dialog::Dialog::Write { tab, .. }) if *tab == id) {
            self.dialog = None;
            self.dialog_error = None;
        }
        if matches!(&self.dialog, Some(dialog::Dialog::SearchDocument(form)) if form.tab == id) {
            if self.busy {
                return;
            }
            self.dialog = None;
            self.dialog_error = None;
        }
        let tab = self.tabs.remove(index);
        let query = match tab.content {
            Content::Table(table) => Some(table.query),
            Content::Query(query) => Some(*query),
            Content::Diagram(_) => None,
        };
        if let Some(running) = query.and_then(|query| query.running) {
            running.store(true, Ordering::Relaxed);
        }
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index.min(self.tabs.len().saturating_sub(1)))
                .map(|tab| tab.id);
        }
        cx.notify();
    }

    /// The Data and Properties tabs above a table.
    fn detail_tabs(&self, id: u64, table: &Table, theme: Theme, cx: &mut Context<Self>) -> Div {
        let mut rail = div()
            .relative()
            .flex()
            .flex_none()
            .gap(px(4.))
            .px(px(12.))
            .pt(px(7.))
            .bg(rgb(theme.frame))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.))
                    .bg(rgb(theme.line)),
            );
        let profile = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.profile);
        let related = profile.filter(|profile| self.has_table_diagram(*profile, &table.name));
        let search = profile
            .and_then(|profile| self.server_engine(profile))
            .is_some_and(postgres::Engine::search);
        for (label, properties) in [
            (if search { "Documents" } else { "Data" }, Some(false)),
            (if search { "Mapping" } else { "Properties" }, Some(true)),
            ("ER", None),
        ] {
            if properties.is_none() && related.is_none() {
                continue;
            }
            let name = table.name.clone();
            let selected = properties.map_or(table.show_diagram, |properties| {
                !table.show_diagram && table.properties == properties
            });
            rail = rail.child(
                div()
                    .id(label)
                    .relative()
                    .px(px(12.))
                    .py(px(5.))
                    .rounded_t(px(7.))
                    .border_t_1()
                    .border_l_1()
                    .border_r_1()
                    .text_size(ui_text(12.))
                    .cursor_pointer()
                    .tab_index(0)
                    .map(|tab| {
                        if selected {
                            tab.border_color(rgb(theme.line))
                                .bg(rgb(theme.surface))
                                .text_color(rgb(theme.accent))
                        } else {
                            tab.border_color(gpui::transparent_black())
                                .text_color(rgb(theme.muted))
                                .hover(|tab| {
                                    tab.bg(rgb(theme.raised)).text_color(rgb(theme.heading))
                                })
                        }
                    })
                    .child(t(label))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(properties) = properties {
                            view.change_table(id, cx, |table| {
                                table.properties = properties;
                                table.show_diagram = false;
                            });
                        } else if let Some(profile) = related {
                            view.open_diagram(profile, Some(name.clone()), window, cx);
                        }
                    })),
            );
        }
        rail
    }

    fn table_body(&self, id: u64, table: &Table, theme: Theme, cx: &mut Context<Self>) -> Div {
        if let Some(keys) = &table.keys {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(keys.clone());
        }
        let mongo = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .and_then(|tab| self.server_engine(tab.profile))
            == Some(postgres::Engine::MongoDB);
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .when(!mongo, |body| {
                body.child(self.detail_tabs(id, table, theme, cx))
            });
        if table.show_diagram
            && let Some(diagram) = &table.diagram
        {
            return body.child(diagram.clone());
        }
        if table.properties {
            return body.child(self.properties(id, theme, cx));
        }
        let results = match self.result_view(id, theme, cx) {
            Some(result) => result.into_any_element(),
            // A change reports its count above; there are no rows to show.
            None if table.query.note.is_some() => Empty.into_any_element(),
            None => {
                let error = self
                    .tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .and_then(|tab| tab.error);
                hint(t(error.unwrap_or("Loading table data…")), theme).into_any_element()
            }
        };
        if mongo {
            return body.child(results);
        }
        body.child(self.query_pane(id, theme, cx).child(results))
    }

    fn query_body(&self, id: u64, theme: Theme, cx: &mut Context<Self>) -> Div {
        let results = self.result_view(id, theme, cx);
        self.query_pane(id, theme, cx).children(results)
    }
}

fn hint(text: &str, theme: Theme) -> Div {
    div()
        .px(px(24.))
        .py(px(4.))
        .text_color(rgb(theme.muted))
        .child(text.to_owned())
}

/// The drag payload of the explorer's resize handle.
struct Divider;

impl Render for DatabaseView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        self.sync_sql(window, cx);
        self.sync_page_size(window, cx);
        let tab = self.tabs.iter().find(|tab| Some(tab.id) == self.active);
        let body = match tab {
            Some(tab) => match &tab.content {
                Content::Table(table) => self.table_body(tab.id, table, theme, cx),
                Content::Query(_) => self.query_body(tab.id, theme, cx),
                Content::Diagram(diagram) => div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(diagram.clone()),
            },
            None => self.empty_content(theme, cx),
        };
        let explorer = div()
            .flex_none()
            .h_full()
            .min_w(px(160.))
            .map(|explorer| match self.explorer.width {
                Some(width) => explorer.w(px(width)),
                None => explorer.w(relative(0.26)),
            })
            .child(self.explorer_panel(theme, window, cx));
        let divider = div()
            .id("database-divider")
            .flex_none()
            .w(px(5.))
            .h_full()
            .flex()
            .justify_center()
            .cursor_col_resize()
            .child(div().w(px(1.)).h_full().bg(rgb(theme.line)))
            .on_drag(Divider, |_, _, _, cx| cx.new(|_| Empty));
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|view, _: &AddConnection, window, cx| view.open_wizard(window, cx)),
            )
            .on_action(cx.listener(|view, _: &RefreshAll, _, cx| view.refresh_all(cx)))
            .on_action(cx.listener(|view, _: &FormatSql, window, cx| {
                if let Some(id) = view.active {
                    view.format_sql(id, window, cx);
                }
            }))
            .on_action(
                cx.listener(|view, _: &FilterObjects, window, cx| view.filter_objects(window, cx)),
            )
            .on_drag_move(cx.listener(|view, event: &DragMoveEvent<Divider>, _, cx| {
                let available = f32::from(event.bounds.size.width) - 5.;
                let x = f32::from(event.event.position.x - event.bounds.left());
                view.explorer.width = Some(x.min(available - 200.).max(160.));
                cx.notify();
            }))
            .flex()
            .flex_1()
            .min_h_0()
            .bg(rgb(theme.surface))
            .text_size(ui_text(12.))
            .child(explorer)
            .child(divider)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(self.tab_strip(theme, cx))
                    .child(body),
            )
            .children(self.menu_layer(theme, cx))
            .children(self.dialog_layer(theme, window, cx))
    }
}
