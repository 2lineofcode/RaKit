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
mod menu;
pub(crate) mod passwords;
mod plan;
mod properties;
mod query;
mod result;
mod schema;
mod snippets;
mod tabs;
mod templates;
mod wizard;

use crate::motion::Motion;
use crate::prefs::{Prefs, ui_text};
use crate::ui::{HandleLine, resize_handle};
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
    sync::{Arc, atomic::Ordering},
};
use zeroize::Zeroizing;

pub const CONTEXT: &str = "Database";
/// Open tabs kept in memory, as in RaKit.
const TABS: usize = 12;
const TAB_LIMIT: &str = "Close a tab before opening another. The workspace supports up to 12 tabs.";

actions!(
    database,
    [
        AddConnection,
        RefreshAll,
        ToggleSidebar,
        FilterObjects,
        FormatSql
    ]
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

const SWITCH_BLOCKED: &str = "Wait for the running task before switching connections.";

impl Catalog {
    fn is_open(&self) -> bool {
        matches!(self, Self::Ready(_) | Self::Postgres(_))
    }
}

struct PostgresJob<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for PostgresJob<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Table {
    postgres_relation: Option<postgres::Relation>,
    name: String,
    page: Option<sqlite::Page>,
    page_offset: u32,
    grid: result::Grid,
    query: query::Query,
    structure: Option<sqlite::Structure>,
    properties: bool,
    diagram: Option<Entity<diagram::Diagram>>,
    show_diagram: bool,
    er_focus: FocusHandle,
    section: properties::Section,
    property_focus: [FocusHandle; properties::SECTIONS.len()],
    property_scroll: ScrollHandle,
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
    focus: FocusHandle,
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
    profiles_loaded: bool,
    pending_view: Option<crate::workspace::state::Database>,
    restoring_view: bool,
    catalogs: HashMap<i64, Catalog>,
    catalog_tasks: HashMap<i64, Task<()>>,
    catalog_refresh_errors: HashMap<i64, &'static str>,
    postgres_passwords: HashMap<i64, Arc<Zeroizing<Vec<u8>>>>,
    collapsed: Vec<i64>,
    explorer: explorer::Explorer,
    documents: files::Documents,
    menu: Option<menu::Menu>,
    dialog: Option<dialog::Dialog>,
    tabs: Vec<Tab>,
    tab_scroll: ScrollHandle,
    result_export: Option<Task<()>>,
    last_visible_tab: Option<u64>,
    last_relation_tab: Option<u64>,
    new_tab_focus: FocusHandle,
    focus_after_tab_close: bool,
    active: Option<u64>,
    next_id: u64,
    next_query_number: u64,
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
            profiles_loaded: false,
            pending_view: None,
            restoring_view: false,
            catalogs: HashMap::new(),
            catalog_tasks: HashMap::new(),
            catalog_refresh_errors: HashMap::new(),
            postgres_passwords: HashMap::new(),
            collapsed: Vec::new(),
            explorer: explorer::Explorer::new(cx),
            documents: files::Documents::default(),
            menu: None,
            dialog: None,
            tabs: Vec::new(),
            tab_scroll: ScrollHandle::new(),
            result_export: None,
            last_visible_tab: None,
            last_relation_tab: None,
            new_tab_focus: cx.focus_handle(),
            focus_after_tab_close: false,
            active: None,
            next_id: 0,
            next_query_number: 0,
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

    /// Reload the saved profiles, then open `open` if it was just added.
    pub(crate) fn restore_view(&mut self, state: Option<crate::workspace::state::Database>) {
        self.pending_view = state;
    }

    pub(crate) fn saved_view(&self, cx: &App) -> Option<crate::workspace::state::Database> {
        use crate::workspace::state::{Database, DatabaseContent, DatabaseTab};
        if !self.profiles_loaded || self.pending_view.is_some() || self.restoring_view {
            return None;
        }
        let tabs = self
            .tabs
            .iter()
            .map(|tab| {
                let content = match &tab.content {
                    Content::Table(table) => DatabaseContent::Table {
                        name: table.name.clone(),
                        properties: table.properties,
                        diagram: table.show_diagram,
                    },
                    Content::Query(query) => {
                        query.file.as_ref().map_or(DatabaseContent::Query, |file| {
                            DatabaseContent::File {
                                owner: file.source.owner,
                                link: file.source.link.clone(),
                                id: file.note.id,
                            }
                        })
                    }
                    Content::Diagram(_) => DatabaseContent::Diagram,
                };
                let (table, diagram) = match &tab.content {
                    Content::Table(table) => (
                        Some(crate::workspace::state::Table {
                            section: properties::SECTIONS
                                .iter()
                                .position(|(section, ..)| *section == table.section)
                                .unwrap_or(1),
                            size: table.grid.size,
                            offset: table.grid.offset,
                        }),
                        table
                            .diagram
                            .as_ref()
                            .map(|diagram| diagram.read(cx).saved_view()),
                    ),
                    Content::Diagram(diagram) => (None, Some(diagram.read(cx).saved_view())),
                    Content::Query(_) => (None, None),
                };
                DatabaseTab {
                    profile: tab.profile,
                    content,
                    table,
                    diagram,
                }
            })
            .collect();
        Some(Database {
            width: self.explorer.width,
            explorer_hidden: self.explorer.hidden,
            collapsed: self.collapsed.iter().copied().take(256).collect(),
            tabs,
            active: self.tabs.iter().position(|tab| Some(tab.id) == self.active),
        })
    }

    fn load_profiles(&mut self, open: Option<i64>, cx: &mut Context<Self>) {
        self.load_profiles_with_password(open, None, cx);
    }

    fn load_profiles_with_password(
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

    fn internal_profile(&self, profile: i64) -> bool {
        matches!(self.catalogs.get(&profile), Some(Catalog::Ready(catalog)) if catalog.internal)
            || self
                .path(profile)
                .is_some_and(|path| path == self.data.root().join("rakit.sqlite3"))
    }

    fn open_catalog(&mut self, profile: i64, cx: &mut Context<Self>) {
        self.open_catalog_with_password(profile, None, cx);
    }

    fn open_catalog_with_password(
        &mut self,
        profile: i64,
        password: Option<Arc<Zeroizing<Vec<u8>>>>,
        cx: &mut Context<Self>,
    ) {
        self.collapsed.retain(|id| *id != profile);
        self.refresh_catalog_with_password(profile, password, cx);
    }

    fn request_catalog(&mut self, profile: i64, window: &mut Window, cx: &mut Context<Self>) {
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
    fn remember_password(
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

    fn install_catalog(&mut self, profile: i64, loaded: Catalog, cx: &mut Context<Self>) {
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

    fn catalog_usable(&self, profile: i64) -> bool {
        self.catalogs
            .get(&profile)
            .is_some_and(|catalog| match catalog {
                Catalog::Ready(_) => true,
                Catalog::Postgres(_) => self.postgres_passwords.contains_key(&profile),
                _ => false,
            })
    }

    fn toggle_profile(&mut self, profile: i64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.catalog_usable(profile) {
            self.request_catalog(profile, window, cx);
        } else if self.collapsed.contains(&profile) {
            self.collapsed.retain(|id| *id != profile);
        } else {
            self.collapsed.push(profile);
        }
        cx.notify();
    }

    fn can_close_connection(&self, profile: i64) -> bool {
        !self.busy
            && !self
                .tabs
                .iter()
                .any(|tab| tab.profile == profile && self.tab_running(tab.id))
    }

    fn can_switch_to(&self, keep: i64) -> bool {
        self.catalogs
            .keys()
            .all(|&id| id == keep || self.can_close_connection(id))
    }

    /// Only one connection is open at a time. Refuses while another one is
    /// still running something.
    fn close_other_connections(&mut self, keep: i64, cx: &mut Context<Self>) -> bool {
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

    fn close_connection(&mut self, profile: i64, cx: &mut Context<Self>) {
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

    fn command(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Open(id) => self.request_catalog(id, window, cx),
            Command::Close(id) => {
                if self.can_close_connection(id) {
                    self.close_connection(id, cx);
                }
            }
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
                    if self.relation_at(self.active) == Some((profile, name.as_str()))
                        && let Some(id) = self.active
                    {
                        self.edit_schema(id, schema::Area::Table, window, cx);
                    }
                }
            }
            Command::Diagram(profile, name) => self.open_diagram(profile, name, window, cx),
            Command::Select(profile, name) => {
                let sql = query::table_statement(self.server_engine(profile), &name, 100, 0);
                let length = sql.len();
                let previous = self.next_id;
                self.open_query(profile, sql, window, cx);
                if self.next_id != previous
                    && let Some(query) = self.active.and_then(|id| self.query(id))
                {
                    query
                        .editor
                        .update(cx, |editor, cx| editor.set_selected_range(0..length, cx));
                }
            }
            Command::CollapseAll => {
                self.collapsed = self.catalogs.keys().copied().collect();
                self.close_search(window, cx);
            }
            Command::CloseAll => {
                if self.busy || self.query_in_progress() {
                    return;
                }
                let open: Vec<_> = self.catalogs.keys().copied().collect();
                for id in open {
                    self.close_connection(id, cx);
                }
            }
            Command::CloseOthers(keep) => self.request_close_tabs(Some(keep), cx),
            Command::CloseTabs => self.request_close_tabs(None, cx),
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
            Command::CopyCell(id, row, _) | Command::CopyRow(id, row) => {
                let Some(view) = self.grid_view(id, cx) else {
                    return;
                };
                let column = match command {
                    Command::CopyCell(_, _, column) => Some(column),
                    _ => None,
                };
                if !view.data.complete(row, column) {
                    self.fail(id, edit::INCOMPLETE, cx);
                    return;
                }
                let Some(values) = view.data.rows.get(row) else {
                    return;
                };
                let text = match column {
                    Some(index) => {
                        let Some(value) = values.get(index) else {
                            return;
                        };
                        value.clone().unwrap_or_else(|| "NULL".into())
                    }
                    None => export::tsv_row(values),
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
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

    fn relation_at(&self, id: Option<u64>) -> Option<(i64, &str)> {
        let tab = self.tabs.iter().find(|tab| Some(tab.id) == id)?;
        match &tab.content {
            Content::Table(table) => Some((tab.profile, &table.name)),
            _ => None,
        }
    }

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.explorer.hidden = !self.explorer.hidden;
        // Never leave the keyboard in a hidden tree.
        if self.explorer.hidden {
            self.focus.focus(window, cx);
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

    fn can_open_tab(&mut self, cx: &mut Context<Self>) -> bool {
        if self.tabs.len() < TABS {
            return true;
        }
        self.error = Some(TAB_LIMIT);
        cx.notify();
        false
    }

    fn push_tab(&mut self, profile: i64, content: Content, cx: &mut Context<Self>) -> u64 {
        if self.error == Some(TAB_LIMIT) {
            self.error = None;
        }
        self.next_id += 1;
        let id = self.next_id;
        self.tabs.push(Tab {
            id,
            focus: cx.focus_handle(),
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
        if !self.can_open_tab(cx) {
            return;
        }
        let postgres_relation = match self.catalogs.get(&profile) {
            Some(Catalog::Postgres(catalog)) => catalog
                .relations
                .iter()
                .find(|relation| relation.qualified() == name)
                .cloned()
                .or_else(|| postgres::Relation::from_qualified(&name)),
            _ if self.server_engine(profile).is_some() => postgres::Relation::from_qualified(&name),
            _ => None,
        };
        let engine = self.server_engine(profile);
        let sql = query::table_statement(engine, &name, 100, 0);
        let grid = result::Grid::new(window, cx);
        let table = Table {
            postgres_relation,
            query: query::Query::new(sql, profile, Some(name.clone()), window, cx),
            name,
            page: None,
            page_offset: 0,
            grid,
            structure: None,
            properties: false,
            diagram: None,
            show_diagram: false,
            er_focus: cx.focus_handle(),
            section: Default::default(),
            property_focus: std::array::from_fn(|_| cx.focus_handle()),
            property_scroll: ScrollHandle::new(),
            copied: false,
        };
        let id = self.push_tab(profile, Content::Table(Box::new(table)), cx);
        self.reload(id, cx);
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
        let properties = matches!(&tab.content, Content::Table(table) if table.properties);
        if !properties && self.reload_projected(id, cx) {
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
        let Some(tab) = self.tab(id) else {
            return;
        };
        let Content::Table(table) = &mut tab.content else {
            return;
        };
        tab.generation += 1;
        let generation = tab.generation;
        let name = table.name.clone();
        let properties = table.properties;
        let (offset, size) = (table.grid.offset, table.grid.size);
        let (sort, filters) = (table.grid.sort.clone(), table.grid.filters.clone());
        tab.error = None;
        tab.load = Some(cx.spawn(async move |view, cx| {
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
                tab.load = None;
                tab.error = loaded.as_ref().err().copied();
                // The last page stays, with its toolbar.
                if tab.error.is_some()
                    && properties
                    && let Content::Table(table) = &mut tab.content
                {
                    table.structure = None;
                }
                if let (Content::Table(table), Ok(loaded)) = (&mut tab.content, loaded) {
                    match loaded {
                        Ok(page) if offset > 0 && page.rows.rows.is_empty() => {
                            table.grid.offset = 0;
                            table.grid.reset_rows();
                            view.reload(id, cx);
                            return;
                        }
                        Ok(page) => {
                            // Selected indices belong to the page they were made on.
                            table.grid.reset_rows();
                            table.page = Some(page);
                            table.page_offset = offset;
                        }
                        Err(structure) => table.structure = Some(structure),
                    }
                }
                cx.notify();
            });
        }));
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
        let postgres = target.engine == postgres::Engine::Postgres;
        let properties = table.properties;
        let (offset, size) = (table.grid.offset, table.grid.size);
        let (sort, filters) = (table.grid.sort.clone(), table.grid.filters.clone());
        if !postgres {
            if properties {
                table.structure = None;
            } else {
                table.page = None;
            }
        }
        tab.error = None;
        let mut job = PostgresJob(runtime.spawn(async move {
            if properties {
                postgres::structure(&target, &password, &relation)
                    .await
                    .map(Err)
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
                tab.load = None;
                tab.error = loaded.as_ref().err().copied();
                // The last page stays, with its toolbar.
                if tab.error.is_some()
                    && properties
                    && let Content::Table(table) = &mut tab.content
                {
                    table.structure = None;
                }
                if let (Content::Table(table), Ok(loaded)) = (&mut tab.content, loaded) {
                    match loaded {
                        Ok(page) if postgres && offset > 0 && page.rows.rows.is_empty() => {
                            table.grid.offset = 0;
                            view.reload(id, cx);
                            return;
                        }
                        Ok(page) => {
                            table.grid.reset_rows();
                            table.page = Some(page);
                            table.page_offset = offset;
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
        self.request_close_tab(id, cx);
        true
    }

    fn tab_running(&self, id: u64) -> bool {
        self.query(id).is_some_and(|query| query.running.is_some())
    }

    fn can_close_tabs(&self, keep: Option<u64>) -> bool {
        !self.busy
            && !self
                .tabs
                .iter()
                .any(|tab| Some(tab.id) != keep && self.tab_running(tab.id))
    }

    fn request_close_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.busy && !self.tab_running(id) {
            self.close_tab(id, cx);
        }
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
        let tab = self.tabs.remove(index);
        if self.error == Some(TAB_LIMIT) {
            self.error = None;
        }
        self.focus_after_tab_close = true;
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
        let mut rail = crate::ui::segmented(theme);
        let profile = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.profile);
        let related = profile.filter(|profile| self.has_table_diagram(*profile, &table.name));
        for (label, properties) in [
            ("Data", Some(false)),
            ("Properties", Some(true)),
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
                crate::ui::segment(label, t(label), selected, theme)
                    .tab_index(0)
                    .when(properties.is_none(), |tab| tab.track_focus(&table.er_focus))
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
        let data = !table.show_diagram && !table.properties;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .min_h(px(40.))
            .px(px(8.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(rail)
            .when(data, |row| {
                row.child(self.query_toolbar(id, theme, cx).flex_1().min_w_0())
            })
    }

    fn table_body(
        &self,
        id: u64,
        table: &Table,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.detail_tabs(id, table, theme, cx));
        if table.show_diagram
            && let Some(diagram) = &table.diagram
        {
            return body.child(diagram.clone());
        }
        if table.properties {
            return body.child(self.properties(id, theme, cx));
        }
        let results = match self.result_view(id, theme, window, cx) {
            Some(result) => result.into_any_element(),
            // A change reports its count above; there are no rows to show.
            None if table.query.note.is_some() => Empty.into_any_element(),
            None => {
                let error = self
                    .tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .and_then(|tab| tab.error);
                let message = hint(t(error.unwrap_or("Loading table data…")), theme);
                match error {
                    // Without a page there is no result toolbar to retry from.
                    Some(_) => div()
                        .child(message)
                        .child(self.retry_bar(id, table, theme, cx))
                        .into_any_element(),
                    None => message.into_any_element(),
                }
            }
        };
        body.child(self.query_pane(id, theme, cx).child(results))
    }

    fn retry_bar(&self, id: u64, table: &Table, theme: Theme, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .gap(px(8.))
            .px(px(24.))
            .py(px(6.))
            .child(
                crate::ui::button("database-retry", t("Reload"), theme)
                    .tab_index(0)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.command(Command::Reload(id), window, cx)
                    })),
            )
            .when(table.grid.filtered(), |bar| {
                bar.child(
                    crate::ui::button("database-retry-reset", t("Reset filters and sort"), theme)
                        .tab_index(0)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.browse(id, cx, |grid| {
                                grid.filters.clear();
                                grid.sort = None;
                                grid.offset = 0;
                            })
                        })),
                )
            })
    }

    fn query_body(&self, id: u64, theme: Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let results = self.result_view(id, theme, window, cx);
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
        let frame = Prefs::get(cx).frame_fill(theme.frame);
        if self.profiles_loaded
            && let Some(saved) = self.pending_view.take()
        {
            self.resume_view(saved, window, cx);
        }
        self.reprompt_rejected_password(window, cx);
        self.sync_sql(window, cx);
        self.sync_page_size(window, cx);
        if std::mem::take(&mut self.focus_after_tab_close) && self.dialog.is_none() {
            self.focus_tab_strip(window, cx);
        }
        if self.relation_at(self.active).is_some() {
            self.last_relation_tab = self.active;
        }
        if self.last_visible_tab != self.active {
            self.last_visible_tab = self.active;
            if let Some(index) = self.tabs.iter().position(|tab| Some(tab.id) == self.active) {
                self.tab_scroll.scroll_to_item(index);
            }
        }
        let tab = self.tabs.iter().find(|tab| Some(tab.id) == self.active);
        let body = match tab {
            Some(tab) => match &tab.content {
                Content::Table(table) => self.table_body(tab.id, table, theme, window, cx),
                Content::Query(_) => self.query_body(tab.id, theme, window, cx),
                Content::Diagram(diagram) => div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .child(diagram.clone()),
            },
            None => self.empty_content(theme, cx),
        };
        // Each tab and each of its views drops in when chosen.
        let shown = tab.map_or_else(String::new, |tab| match &tab.content {
            Content::Table(table) => {
                format!("{}-{}-{}", tab.id, table.properties, table.show_diagram)
            }
            _ => tab.id.to_string(),
        });
        let body = body.drop_in(ElementId::Name(format!("database-body-{shown}").into()));
        let width = self
            .explorer
            .width
            .unwrap_or_else(|| f32::from(window.viewport_size().width) * 0.26)
            .max(160.);
        let hidden = self.explorer.hidden;
        self.explorer.slot.set(!hidden);
        let explorer = self.explorer.slot.present().then(|| {
            let card = div().h_full().flex().child(
                crate::ui::card(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .child(self.explorer_panel(theme, window, cx)),
                    frame,
                )
                .flex_1(),
            );
            self.explorer.slot.wrap(card, px(width), 0.)
        });
        let measured_width = self.explorer.measured_width.clone();
        let divider = resize_handle(
            "database-divider",
            Axis::Horizontal,
            HandleLine::Gap,
            false,
            theme,
        )
        .track_focus(&self.explorer.divider_focus)
        .tab_index(0)
        .aria_label(t("Resize Database Explorer"))
        .on_click(cx.listener(|view, event: &ClickEvent, window, cx| {
            view.explorer.divider_focus.focus(window, cx);
            if event.click_count() == 2 {
                view.explorer.width = None;
                cx.notify();
            }
        }))
        .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
            let key = &event.keystroke;
            if key.modifiers.platform || key.modifiers.control || key.modifiers.alt {
                return;
            }
            let (width, available) = view.explorer.measured_width.get();
            let limit = (available - 205.).max(160.);
            let requested = match key.key.as_str() {
                "left" => width - 10.,
                "right" => width + 10.,
                "home" => 160.,
                "end" => limit,
                _ => return,
            };
            view.explorer.width = Some(requested.clamp(160., limit));
            cx.stop_propagation();
            cx.notify();
        }))
        .flex_none()
        .w(px(crate::ui::GAP))
        .h_full()
        .on_drag(Divider, |_, _, _, cx| cx.new(|_| Empty));
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|view, _: &AddConnection, window, cx| view.open_wizard(window, cx)),
            )
            .on_action(cx.listener(|view, _: &RefreshAll, _, cx| view.refresh_all(cx)))
            .on_action(
                cx.listener(|view, _: &ToggleSidebar, window, cx| view.toggle_sidebar(window, cx)),
            )
            .on_action(cx.listener(|view, _: &FormatSql, window, cx| {
                if let Some(id) = view.active {
                    view.format_sql(id, window, cx);
                }
            }))
            .on_action(cx.listener(|view, _: &FilterObjects, window, cx| {
                if !view.find_in_sql_editor(window, cx) {
                    view.filter_objects(window, cx);
                }
            }))
            .on_drag_move(cx.listener(|view, event: &DragMoveEvent<Divider>, _, cx| {
                let available = f32::from(event.bounds.size.width) - 5.;
                let x = f32::from(event.event.position.x - event.bounds.left());
                view.explorer.width = Some(x.min(available - 200.).max(160.));
                cx.notify();
            }))
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .text_size(ui_text(12.))
            .text_color(rgb(theme.text))
            .children(explorer)
            .children((!hidden).then_some(divider))
            .child(
                crate::ui::card(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .bg(rgb(theme.surface))
                        .child(self.tab_strip(theme, window, cx))
                        .child(body),
                    frame,
                )
                .flex_1(),
            )
            .on_children_prepainted(move |children, _, _| {
                if !hidden && let [explorer, divider, data, ..] = children.as_slice() {
                    measured_width.set((
                        f32::from(explorer.size.width),
                        f32::from(explorer.size.width + divider.size.width + data.size.width),
                    ));
                }
            })
            .children(self.menu_layer(theme, cx))
            .children(self.dialog_layer(theme, window, cx))
    }
}
