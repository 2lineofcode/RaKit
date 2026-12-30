//! The Database Vault page, ported from RaKit's `features/database` (3cab6227).
//!
//! SQLite and PostgreSQL reads run off the UI thread. Tabs ignore stale replies.

mod ai;
mod catalog;
mod commands;
mod completion;
mod connections;
mod diagram;
mod dialog;
mod edit;
mod explorer;
mod files;
mod grid;
mod loading;
mod menu;
pub(crate) mod passwords;
mod plan;
mod properties;
mod query;
mod render;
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

    fn toggle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.explorer.hidden = !self.explorer.hidden;
        // Never leave the keyboard in a hidden tree.
        if self.explorer.hidden {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }
}
