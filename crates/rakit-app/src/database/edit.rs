//! Row selection, row changes, and copying or exporting results.

use super::{DatabaseView, dialog::Dialog};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{InputEvent, TextareaState};
use rakit_core::{
    database::{
        export, postgres,
        sqlite::{
            self,
            edit::{Change, Input, Row, Value},
        },
    },
    i18n::t,
};

pub(super) const INCOMPLETE: &str = "Cannot copy or export truncated values. Select fewer rows or columns, or split long values in SQL.";

pub(super) fn value_hint(declared: &str) -> &'static str {
    let kind = declared.split([' ', '(']).next().unwrap_or_default();
    match kind.to_ascii_lowercase().as_str() {
        "int" | "integer" | "bigint" | "smallint" | "int2" | "int4" | "int8" => "42",
        "decimal" | "numeric" | "float" | "double" | "real" => "19.95",
        "bool" | "boolean" => "true",
        "date" => "2026-01-15",
        "time" => "14:30:00",
        "datetime" | "timestamp" | "timestamptz" => "2026-01-15 14:30:00",
        "interval" => "2 days",
        "uuid" => "550e8400-e29b-41d4-a716-446655440000",
        "json" | "jsonb" => r#"{"status":"pending"}"#,
        _ => t("e.g. pending"),
    }
}

pub(super) enum Kind {
    Add,
    Edit(Row),
    Duplicate(Row),
}

pub(super) struct FormField {
    pub name: String,
    pub declared: String,
    pub input: Entity<TextareaState>,
    initial: String,
    initial_null: bool,
    pub null: bool,
    pub touched: bool,
    pub nullable: bool,
    /// A new row needs a value here.
    pub required: bool,
    pub missing: bool,
    _events: Subscription,
}

impl FormField {
    pub(super) fn overridden(&self) -> bool {
        self.touched || self.null != self.initial_null
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct RowTarget {
    source: Source,
    pub table: String,
}

#[derive(Clone, PartialEq, Eq)]
enum Source {
    Sqlite(std::path::PathBuf),
    Postgres(i64, postgres::Target, u32, std::sync::Arc<str>),
}

pub(super) struct Form {
    pub tab: u64,
    pub kind: Kind,
    /// The row's number in the grid; zero for a new row.
    pub number: usize,
    pub target: RowTarget,
    pub fields: Vec<FormField>,
}

impl Form {
    fn values(&self, cx: &App) -> Vec<(String, Input)> {
        self.fields
            .iter()
            .filter_map(|field| {
                let text = field.input.read(cx).value().to_string();
                let changed = match self.kind {
                    Kind::Edit(_) => field.null != field.initial_null || text != field.initial,
                    _ => field.overridden(),
                };
                let input = if field.null {
                    Input::Null
                } else {
                    Input::Text(text)
                };
                changed.then(|| (field.name.clone(), input))
            })
            .collect()
    }

    pub fn can_submit(&self, cx: &App) -> bool {
        !matches!(self.kind, Kind::Edit(_)) || !self.values(cx).is_empty()
    }

    /// Put a field back to what it held when the form opened.
    pub fn reset(&mut self, index: usize, window: &mut Window, cx: &mut App) {
        let Some(field) = self.fields.get_mut(index) else {
            return;
        };
        let initial = field.initial.clone();
        field
            .input
            .update(cx, |input, cx| input.set_value(initial, window, cx));
        field.null = field.initial_null;
        field.touched = false;
    }

    /// The change to apply, unless a required field is still empty.
    pub fn change(&mut self, cx: &App) -> Option<Change> {
        let adding = !matches!(self.kind, Kind::Edit(_));
        for field in &mut self.fields {
            field.missing = adding && field.required && !field.touched;
        }
        if self.fields.iter().any(|field| field.missing) {
            return None;
        }
        let values = self.values(cx);
        Some(match &self.kind {
            Kind::Add => Change::Insert(values),
            Kind::Edit(row) => Change::Update(row.clone(), values),
            Kind::Duplicate(row) => Change::Duplicate(row.clone(), values),
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum RowAction {
    Add,
    Edit,
    Duplicate,
}

pub(super) fn value_text(value: Option<&Value>) -> String {
    match value {
        Some(Value::Integer(value)) => value.to_string(),
        Some(Value::Real(value)) => value.to_string(),
        Some(Value::Text(value)) => value.clone(),
        Some(Value::Blob(value)) => format!("<BLOB · {} B>", value.len()),
        Some(Value::Null) | None => String::new(),
    }
}

impl DatabaseView {
    pub(super) fn edit_target(&self, id: u64) -> Option<RowTarget> {
        let tab = self.tabs.iter().find(|tab| tab.id == id)?;
        if !self.writable || self.internal_profile(tab.profile) {
            return None;
        }
        let source = if let Some(path) = self.path(tab.profile) {
            Source::Sqlite(path)
        } else {
            self.postgres_passwords.get(&tab.profile)?;
            let target = self
                .profiles
                .iter()
                .find(|entry| entry.id == tab.profile)?
                .postgres
                .clone()?;
            let writes = if let Some(result) = self.query(id)?.projected.as_ref() {
                result.page.postgres_writes.as_ref()?
            } else {
                let super::Content::Table(table) = &tab.content else {
                    return None;
                };
                table.page.as_ref()?.postgres_writes.as_ref()?
            };
            Source::Postgres(tab.profile, target, writes.oid, writes.revision.clone())
        };
        Some(RowTarget {
            source,
            table: self.result_source(id)?.to_owned(),
        })
    }

    pub(super) fn select_row(&mut self, id: u64, row: Option<usize>, cx: &mut Context<Self>) {
        if self.grid_busy(id) {
            return;
        }
        let Some(grid) = self.grid_mut(id) else {
            return;
        };
        if let Some(row) = row
            && !grid.selected.remove(&row)
        {
            grid.selected.insert(row);
        }
        cx.notify();
    }

    /// Open the dialog for a new row, or for the row at `index`.
    pub(super) fn open_form(
        &mut self,
        id: u64,
        action: RowAction,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.grid_view(id, cx) else {
            return;
        };
        let Some(page) = view.page else {
            return;
        };
        let allowed = match action {
            RowAction::Add => self.can_add_row(&view),
            RowAction::Edit => index.is_some_and(|index| self.row_editable(&view, index)),
            RowAction::Duplicate => index.is_some_and(|index| self.can_duplicate_row(&view, index)),
        };
        if !allowed {
            return;
        }
        let row = index.and_then(|index| page.snapshots.get(index).cloned().flatten());
        let kind = match (action, row) {
            (RowAction::Add, _) => Kind::Add,
            (RowAction::Edit, Some(row)) => Kind::Edit(row),
            (RowAction::Duplicate, Some(row)) => Kind::Duplicate(row),
            _ => return,
        };
        let number = index
            .and_then(|index| view.rows.iter().find(|row| row.0 == index))
            .map_or(0, |row| row.1);
        let descriptions = match (&page.postgres_writes, action) {
            (Some(writes), RowAction::Add | RowAction::Duplicate) => {
                writes.insert.as_ref().cloned().unwrap_or_default()
            }
            _ => self
                .query(id)
                .and_then(|query| query.projected.as_ref())
                .map_or(&page.fields, |result| &result.fields)
                .clone(),
        };
        let Some(target) = self.edit_target(id) else {
            return;
        };
        let mut fields = Vec::new();
        for field in descriptions {
            let value = match &kind {
                Kind::Add => None,
                Kind::Edit(row) => row.value(&field.name),
                // The database assigns the copy's key unless one is typed.
                Kind::Duplicate(row) => row.value(&field.name).filter(|_| !field.primary_key),
            };
            // Generated columns and BLOBs are left to the database.
            if field.generated
                || matches!(value, Some(Value::Blob(_)))
                || (field.primary_key && matches!(kind, Kind::Edit(_)))
            {
                continue;
            }
            let initial_null = matches!(value, Some(Value::Null));
            let initial = value_text(value);
            let nullable = !field.not_null && !field.primary_key;
            let placeholder = if initial_null {
                "NULL"
            } else if matches!(kind, Kind::Duplicate(_)) && !field.primary_key {
                t("Source value")
            } else if !matches!(kind, Kind::Edit(_)) && field.has_default {
                t("Default")
            } else if nullable {
                "NULL"
            } else {
                value_hint(&field.declared)
            };
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, 6)
                    .placeholder(placeholder)
            });
            input.update(cx, |input, cx| input.set_value(initial.clone(), window, cx));
            let name = field.name.clone();
            let events = cx.subscribe(&input, move |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(Dialog::Row(form)) = &mut view.dialog
                    && let Some(field) = form.fields.iter_mut().find(|f| f.name == name)
                {
                    field.touched = true;
                    field.missing = false;
                    field.null = false;
                    cx.notify();
                }
            });
            let required = !field.has_default
                && match kind {
                    Kind::Add => field.not_null,
                    Kind::Duplicate(_) => field.primary_key,
                    Kind::Edit(_) => false,
                };
            fields.push(FormField {
                name: field.name,
                declared: field.declared,
                input,
                initial,
                initial_null,
                null: initial_null,
                touched: false,
                nullable,
                required,
                missing: false,
                _events: events,
            });
        }
        if let Some(field) = fields
            .iter()
            .find(|field| field.required)
            .or_else(|| fields.first())
        {
            field.input.focus_handle(cx).focus(window, cx);
        } else {
            self.dialog_focus.focus(window, cx);
        }
        self.show(
            Dialog::Row(Form {
                tab: id,
                kind,
                number,
                target,
                fields,
            }),
            cx,
        );
    }

    /// Apply a change; the open dialog closes once it has succeeded.
    pub(super) fn apply(
        &mut self,
        id: u64,
        target: RowTarget,
        change: Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if self.edit_target(id).as_ref() != Some(&target) {
            self.dialog_error = Some("Table data changed. Refresh before editing again.");
            cx.notify();
            return;
        }
        let RowTarget {
            source,
            table: name,
        } = target;
        let password = match &source {
            Source::Sqlite(_) => None,
            Source::Postgres(profile, _, _, _) => self.postgres_passwords.get(profile).cloned(),
        };
        let own_store = self.data.root().join("rakit.sqlite3");
        let done = match &change {
            Change::Insert(_) => "Row added",
            Change::Duplicate(..) => "Row duplicated",
            Change::Update(..) => "Row updated",
            Change::Delete(_) => "Rows deleted",
        };
        self.busy = true;
        self.dialog_error = None;
        cx.spawn_in(window, async move |view, cx| {
            let changed = match source {
                Source::Sqlite(path) => cx.background_spawn(async move {
                    sqlite::edit::change(&path, &name, &own_store, change).map(drop)
                }).await,
                Source::Postgres(_, target, oid, revision) => {
                    if let (Some(runtime), Some(password), Some(relation)) = (
                        crate::pane::terminal_ai_runtime(),
                        password,
                        postgres::Relation::from_qualified(&name),
                    ) {
                        let mut job = super::PostgresJob(runtime.spawn(async move {
                            postgres::edit::change(&target, &password, &relation, oid, &revision, change).await
                        }));
                        (&mut job.0).await.unwrap_or(Err("PostgreSQL did not confirm the change. Refresh the data before retrying."))
                    } else {
                        Err("Unable to change the PostgreSQL row.")
                    }
                }
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                match changed {
                    Ok(_) => {
                        view.close_dialog(window, cx);
                        view.toast(done, window, cx);
                        if let Some(grid) = view.grid_mut(id) {
                            grid.reset_rows();
                        }
                        view.reload(id, cx);
                    }
                    // The dialog keeps the draft.
                    Err(failure) => view.dialog_error = Some(failure),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn result_count(&self, id: u64, cx: &App) -> usize {
        self.grid_view(id, cx)
            .map_or(0, |view| view.export_indices().len())
    }

    fn result_text(
        &mut self,
        id: u64,
        format: export::Format,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let view = self.grid_view(id, cx)?;
        let indices = view.export_indices();
        if indices
            .iter()
            .any(|&index| !view.data.complete(index, None))
        {
            self.fail(id, INCOMPLETE, cx);
            return None;
        }
        let rows: Vec<_> = indices
            .into_iter()
            .map(|index| view.data.rows[index].as_slice())
            .collect();
        (!rows.is_empty()).then(|| export::text(format, &view.data.columns, &rows))
    }

    pub(super) fn copy_results(
        &mut self,
        id: u64,
        format: export::Format,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = self.result_text(id, format, cx) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.toast("Copied", window, cx);
        }
    }

    pub(super) fn export_results(
        &mut self,
        id: u64,
        format: export::Format,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.result_export.is_some() {
            return;
        }
        let Some(text) = self.result_text(id, format, cx) else {
            return;
        };
        if let Err(error) = export::check_size(&text) {
            self.fail(id, error, cx);
            return;
        }
        let home = std::env::var_os("HOME").map_or_else(Default::default, std::path::PathBuf::from);
        let picked = cx.prompt_for_new_path(&home.join("Downloads"), Some(format.file_name()));
        self.result_export = Some(cx.spawn_in(window, async move |view, cx| {
            let saved = match picked.await {
                Ok(Ok(Some(path))) => Some(
                    cx.background_spawn(async move { export::save(&path, &text) })
                        .await,
                ),
                Ok(Ok(None)) => None,
                _ => Some(Err("Unable to save database results.")),
            };
            let _ = view.update_in(cx, |view, window, cx| {
                view.result_export = None;
                match saved {
                    Some(Ok(_)) => view.toast("Results exported", window, cx),
                    Some(Err(error)) => view.fail(id, error, cx),
                    None => {}
                }
                cx.notify();
            });
        }));
        cx.notify();
    }
}
