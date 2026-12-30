//! The SQL editor with its toolbar and results, ported from RaKit's
//! `QueryPane.tsx` (3cab6227). A query tab holds one; so does a table's Data
//! tab, where running something else replaces the table rows with its result.

mod connection;
mod editor;
mod execution;
mod pagination;
mod render;
#[cfg(test)]
mod tests;
mod toolbar;

use super::{Command, Content, DatabaseView, Tab, menu::Item, result};
use crate::icons::icon_button;
use crate::prefs::ui_text;
use crate::ui::{HandleLine, resize_handle};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{
    DeleteToBeginningOfLine, DeleteToEndOfLine, Editor, EditorState, Enter, IndentInline,
    InputEditsEvent, OutdentInline, Paste, RopeExt,
};
use pagination::page_from_select;
pub(super) use pagination::table_statement;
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

impl DatabaseView {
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

    pub(super) fn fail(&mut self, id: u64, error: &'static str, cx: &mut Context<Self>) {
        if let Some(tab) = self.tab(id) {
            tab.error = Some(error);
        }
        cx.notify();
    }

    pub(super) fn query_in_progress(&self) -> bool {
        self.tabs.iter().any(|tab| self.tab_running(tab.id))
    }
}
