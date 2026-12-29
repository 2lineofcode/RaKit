//! SQLite reading and writing, adapted from RaKit's `database/{mod,preview,
//! properties,browse,query_engine,query_write}.rs` (3cab6227).

pub mod edit;
pub mod schema;

pub mod diagram;
pub mod projected;

use rusqlite::{
    Batch, Connection, ErrorCode, OpenFlags,
    fallible_iterator::FallibleIterator,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    types::ValueRef,
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const COLUMNS: usize = 128;
const MAX_ROWS: usize = 200;
const MAX_RESULT_BYTES: usize = 512 * 1024;
/// What one cell of a raw result counts for when deciding how many rows fit.
pub(super) const ROW_CELL_COST: usize = 256;
const MAX_VALUE_BYTES: i32 = 8 * 1024 * 1024;
const MAX_SQL_BYTES: usize = 64 * 1024;
const DEADLINE: Duration = Duration::from_secs(5);
const COUNT_DEADLINE: Duration = Duration::from_millis(300);
const OBJECTS: i64 = 128;
const DDL_LIMIT: i64 = 32_768;

const UNREADABLE: &str = "Unable to read this SQLite database.";
const UNREADABLE_DATA: &str = "Unable to read table data.";
const UNREADABLE_STRUCTURE: &str = "Unable to read table structure.";
const CANCELED: &str = "Query canceled.";

pub struct Relation {
    pub name: String,
    pub view: bool,
}

pub struct Catalog {
    pub internal: bool,
    pub relations: Vec<Relation>,
    pub truncated: bool,
}

#[derive(Default)]
pub struct Rows {
    pub columns: Vec<String>,
    /// Output metadata in column order, when available.
    pub info: Vec<Column>,
    /// `None` is SQL NULL.
    pub rows: Vec<Vec<Option<String>>>,
    pub truncated: bool,
    pub more_columns: bool,
    /// Cells for which only a preview is available, indexed before grid sorting.
    pub(super) incomplete: std::collections::BTreeSet<(usize, usize)>,
    pub elapsed_ms: u64,
}

pub struct Page {
    pub rows: Rows,
    pub more: bool,
    /// Known only when counting finished within 300 ms.
    pub total: Option<u64>,
    /// Declared types and keys, for the grid header. Parallel to the columns.
    pub info: Vec<Column>,
    /// The columns of an editable table; empty for a view.
    pub fields: Vec<edit::Field>,
    pub postgres_writes: Option<super::postgres::edit::Writes>,
    /// Parallel to `rows`. `None` marks a row that cannot be changed safely.
    pub snapshots: Vec<Option<edit::Row>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Contains,
    Equals,
    IsNull,
    IsNotNull,
}

impl Operator {
    pub fn needs_value(self) -> bool {
        matches!(self, Self::Contains | Self::Equals)
    }
}

#[derive(Clone)]
pub struct Filter {
    pub column: String,
    pub operator: Operator,
    /// Ignored by the NULL tests.
    pub value: String,
}

pub const MAX_FILTERS: usize = 8;

#[derive(Clone)]
pub struct Sort {
    pub column: String,
    pub descending: bool,
}

#[derive(Clone)]
pub struct Column {
    pub name: String,
    pub data_type: String,
    pub primary_key: bool,
    pub not_null: bool,
    pub default_value: Option<String>,
    pub comment: Option<String>,
}

pub struct ForeignKey {
    pub name: Option<String>,
    pub editable_name: Option<String>,
    pub column: String,
    pub target_table: String,
    pub target_column: Option<String>,
    pub update_rule: String,
    pub delete_rule: String,
}

pub struct Object {
    pub name: String,
    pub definition: String,
}

pub struct Index {
    pub name: String,
    /// Comma separated; `…` stands for an expression.
    pub columns: String,
    pub unique: bool,
    /// `pk`, `u`, or `c` for one made by CREATE INDEX.
    pub origin: String,
    pub method: Option<String>,
    pub definition: Option<String>,
}

#[derive(Default)]
pub struct TruncatedMetadata {
    pub columns: bool,
    pub foreign_keys: bool,
    pub indexes: bool,
    pub triggers: bool,
}

pub struct Structure {
    pub truncated: TruncatedMetadata,
    pub definition_truncated: bool,
    pub comment: Option<String>,
    pub definition: String,
    pub columns: Vec<Column>,
    pub foreign_keys: Vec<ForeignKey>,
    pub indexes: Vec<Index>,
    pub triggers: Vec<Object>,
}

impl Structure {
    pub(super) fn limit_metadata(mut self, columns: usize) -> Self {
        fn limit<T>(items: &mut Vec<T>, count: usize) -> bool {
            let truncated = items.len() > count;
            items.truncate(count);
            truncated
        }
        self.truncated = TruncatedMetadata {
            columns: limit(&mut self.columns, columns),
            foreign_keys: limit(&mut self.foreign_keys, OBJECTS as usize),
            indexes: limit(&mut self.indexes, OBJECTS as usize),
            triggers: limit(&mut self.triggers, OBJECTS as usize),
        };
        self
    }
}

pub enum Outcome {
    Rows(Rows),
    Changed { rows: usize, elapsed_ms: u64 },
    Applied { elapsed_ms: u64 },
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

impl Rows {
    // Bound the wire buffer even for 200 rows of 128 four-byte character columns.
    pub(super) fn cell_chars(columns: usize) -> usize {
        (65536 / columns.max(1)).min(16384)
    }

    pub fn complete(&self, row: usize, column: Option<usize>) -> bool {
        match column {
            Some(column) => !self.incomplete.contains(&(row, column)),
            None => {
                !self.more_columns
                    && self
                        .incomplete
                        .range((row, 0)..=(row, usize::MAX))
                        .next()
                        .is_none()
            }
        }
    }

    pub(super) fn limit_values(&mut self, snapshots: &mut [Option<edit::Row>]) {
        let chars = Self::cell_chars(self.columns.len());
        let slots = self.rows.len() * self.columns.len();
        let budget = MAX_RESULT_BYTES.saturating_sub(slots * 6);
        let values = self.rows.iter().flatten().flatten();
        let bytes = values.clone().map(String::len).sum::<usize>();
        let per_cell = if bytes > budget {
            budget / values.count()
        } else {
            usize::MAX
        };
        for (row, cells) in self.rows.iter_mut().enumerate() {
            for (column, value) in cells.iter_mut().enumerate() {
                let Some(text) = value else { continue };
                let end = text
                    .char_indices()
                    .nth(chars)
                    .map_or(text.len(), |(end, _)| end);
                if end < text.len() || text.len() > per_cell {
                    if let Some(snapshot) = snapshots.get_mut(row) {
                        *snapshot = None;
                    }
                    let end =
                        end.min(text.floor_char_boundary(per_cell.saturating_sub('…'.len_utf8())));
                    *text = format!("{}…", &text[..end]);
                    self.incomplete.insert((row, column));
                    self.truncated = true;
                }
            }
        }
    }
}

fn open(path: &Path, flags: OpenFlags) -> Result<Connection, &'static str> {
    if !path.metadata().is_ok_and(|entry| entry.is_file()) {
        return Err("SQLite file is unavailable. Locate it again.");
    }
    let connection = Connection::open_with_flags(path, flags).map_err(|_| UNREADABLE)?;
    connection
        .busy_timeout(Duration::from_secs(2))
        .and_then(|()| connection.pragma_update(None, "trusted_schema", false))
        .and_then(|()| {
            connection
                .set_limit(Limit::SQLITE_LIMIT_LENGTH, MAX_VALUE_BYTES)
                .map(drop)
        })
        .map_err(|_| UNREADABLE)?;
    Ok(connection)
}

fn read_only(path: &Path) -> Result<Connection, &'static str> {
    let mut connection = open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let end = Instant::now() + DEADLINE;
    connection
        .progress_handler(1000, Some(move || Instant::now() >= end))
        .map_err(|_| UNREADABLE)?;
    Ok(connection)
}

pub fn catalog(path: &Path) -> Result<Catalog, &'static str> {
    let connection = read_only(path)?;
    let mut statement = connection
        .prepare(
            "SELECT name, type FROM sqlite_schema WHERE type IN ('table', 'view')
             AND name NOT GLOB 'sqlite_*' AND length(CAST(name AS BLOB)) <= 4096
             ORDER BY name LIMIT 501",
        )
        .map_err(|_| UNREADABLE)?;
    let mut relations = statement
        .query_map([], |row| {
            Ok(Relation {
                name: row.get(0)?,
                view: row.get::<_, String>(1)? == "view",
            })
        })
        .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        .map_err(|_| UNREADABLE)?;
    let truncated = relations.len() > 500;
    relations.truncate(500);
    Ok(Catalog {
        internal: false,
        relations,
        truncated,
    })
}

pub fn catalog_with_store(path: &Path, own_store: &Path) -> Result<Catalog, &'static str> {
    let mut catalog = catalog(path)?;
    catalog.internal = same_file(path, own_store);
    Ok(catalog)
}

fn require_relation(connection: &Connection, name: &str) -> Result<(), &'static str> {
    let exists: bool = connection
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM main.sqlite_schema WHERE name = ?1
             AND type IN ('table', 'view') AND name NOT GLOB 'sqlite_*')",
            [name],
            |row| row.get(0),
        )
        .map_err(|_| UNREADABLE)?;
    exists
        .then_some(())
        .ok_or("Table or view is no longer available.")
}

fn cell(value: ValueRef<'_>, chars: usize) -> Option<String> {
    match value {
        ValueRef::Null => None,
        ValueRef::Integer(value) => Some(value.to_string()),
        ValueRef::Real(value) => Some(value.to_string()),
        ValueRef::Text(bytes) => {
            // Bound the bytes converted from UTF-8 before building the string.
            let bytes = &bytes[..bytes.len().min((chars + 1) * 4)];
            Some(
                String::from_utf8_lossy(bytes)
                    .chars()
                    .take(chars + 1)
                    .collect(),
            )
        }
        ValueRef::Blob(bytes) => Some(format!("<BLOB · {} B>", bytes.len())),
    }
}

/// Columns that give a table a stable page order: its primary key, else rowid.
fn page_keys(connection: &Connection, name: &str) -> rusqlite::Result<Vec<String>> {
    let table: Option<bool> = connection.query_row(
        &format!("PRAGMA main.table_list({})", quote(name)),
        [],
        |row| Ok((row.get::<_, String>("type")? == "table").then_some(row.get::<_, bool>("wr")?)),
    )?;
    let Some(without_rowid) = table else {
        return Ok(Vec::new());
    };
    let columns = connection
        .prepare(&format!("PRAGMA main.table_xinfo({})", quote(name)))?
        .query_map([], |row| {
            Ok((
                row.get::<_, u32>("pk")?,
                row.get::<_, String>("name")?,
                row.get::<_, bool>("notnull")?,
                row.get::<_, String>("type")?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut keys: Vec<_> = columns.iter().filter(|column| column.0 > 0).collect();
    keys.sort_by_key(|column| column.0);
    // SQLite permits NULL in ordinary composite primary keys. An INTEGER key
    // is a non-null rowid alias only when SQLite did not build a separate index.
    let integer_alias =
        if keys.len() == 1 && keys[0].3.eq_ignore_ascii_case("integer") && !keys[0].2 {
            !connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_index_list(?1, 'main') WHERE origin = 'pk')",
                [name],
                |row| row.get::<_, bool>(0),
            )?
        } else {
            false
        };
    if !keys.is_empty() && (without_rowid || integer_alias || keys.iter().all(|column| column.2)) {
        return Ok(keys.iter().map(|column| column.1.clone()).collect());
    }
    Ok(["rowid", "_rowid_", "oid"]
        .into_iter()
        .find(|alias| {
            !without_rowid
                && !columns
                    .iter()
                    .any(|column| column.1.eq_ignore_ascii_case(alias))
        })
        .map(str::to_owned)
        .into_iter()
        .collect())
}

/// One page of a table or view, sorted and filtered inside SQLite. "Contains"
/// ignores ASCII case; "equals" compares bytes.
pub fn preview(
    path: &Path,
    name: &str,
    offset: u32,
    size: u32,
    sort: Option<&Sort>,
    filters: &[Filter],
) -> Result<Page, &'static str> {
    let start = Instant::now();
    let mut connection = read_only(path)?;
    require_relation(&connection, name)?;
    read_page(
        &mut connection,
        name,
        offset,
        size,
        sort,
        filters,
        None,
        start,
    )
    .map(|(page, _)| page)
}

#[allow(clippy::too_many_arguments)]
fn read_page(
    connection: &mut Connection,
    name: &str,
    offset: u32,
    size: u32,
    sort: Option<&Sort>,
    filters: &[Filter],
    plan: Option<&projected::Plan<'_>>,
    start: Instant,
) -> Result<(Page, Vec<edit::Field>), &'static str> {
    let size = size.clamp(1, 100) as usize;
    let error = |_| UNREADABLE_DATA;
    let source = format!("main.{}", quote(name));
    let mut columns: Vec<String> = connection
        .prepare(&format!("SELECT * FROM {source} LIMIT 0"))
        .map_err(error)?
        .column_names()
        .map(str::to_owned)
        .collect();
    let more_columns = columns.len() > COLUMNS;
    columns.truncate(COLUMNS);
    let selected = if let Some(plan) = plan {
        let mut selected = Vec::new();
        for (label, source) in &plan.projection {
            let index = columns
                .iter()
                .position(|name| name == source)
                .ok_or(UNREADABLE_DATA)?;
            if selected.contains(&index)
                || plan
                    .projection
                    .iter()
                    .any(|(other, name)| name != source && other.eq_ignore_ascii_case(label))
            {
                return Err(UNREADABLE_DATA);
            }
            selected.push(index);
        }
        Some(selected)
    } else {
        None
    };
    let browse_field = |column: &str| -> Option<&str> {
        if let Some(plan) = plan {
            plan.projection
                .iter()
                .find(|(label, _)| label == column)
                .map(|(_, name)| name.as_str())
        } else {
            columns
                .iter()
                .find(|name| *name == column)
                .map(String::as_str)
        }
    };
    let known = |column: &str| {
        browse_field(column)
            .map(quote)
            .ok_or("A browse column is no longer available.")
    };
    if filters.len() > MAX_FILTERS {
        return Err("Use at most eight column filters.");
    }
    let mut conditions = Vec::new();
    let mut parameters = Vec::new();
    for filter in filters {
        let field = known(&filter.column)?;
        if filter.value.len() > 2048 || filter.value.contains('\0') {
            return Err("A filter value must be at most 2 KiB and contain no NUL characters.");
        }
        conditions.push(match filter.operator {
            Operator::IsNull => format!("{field} IS NULL"),
            Operator::IsNotNull => format!("{field} IS NOT NULL"),
            operator => {
                parameters.push(filter.value.clone());
                let index = parameters.len();
                if operator == Operator::Equals {
                    format!("CAST({field} AS TEXT) COLLATE BINARY = ?{index}")
                } else {
                    format!("instr(lower(CAST({field} AS TEXT)), lower(?{index})) > 0")
                }
            }
        });
    }
    let mut order = Vec::new();
    if let Some(plan) = plan {
        for (label, descending) in &plan.order {
            let column = plan
                .projection
                .iter()
                .find(|(alias, _)| alias.eq_ignore_ascii_case(label))
                .map(|(_, name)| name)
                .or_else(|| columns.iter().find(|name| name.eq_ignore_ascii_case(label)))
                .ok_or(UNREADABLE_DATA)?;
            let direction = if *descending { "DESC" } else { "ASC" };
            order.push(format!("{} {direction}", quote(column)));
        }
    }
    // A view has no key, so its pages follow whatever order SQLite returns.
    let keys = page_keys(connection, name).unwrap_or_default();
    if let Some(selected) = &selected
        && (keys.is_empty()
            || keys.iter().any(|key| {
                columns.contains(key) && !selected.iter().any(|index| &columns[*index] == key)
            }))
    {
        return Err(UNREADABLE_DATA);
    }
    // Rows are editable when they can be found again and read in full.
    let fields = if keys.is_empty() || more_columns {
        Vec::new()
    } else {
        edit::fields(connection, name).map_err(error)?
    };
    let fields = if fields.iter().map(|field| &field.name).eq(columns.iter()) {
        fields
    } else {
        Vec::new()
    };
    let selected_keys: String = if fields.is_empty() {
        String::new()
    } else {
        keys.iter().map(|key| format!(", {}", quote(key))).collect()
    };
    order.extend(
        keys.iter()
            .map(|key| format!("{} COLLATE BINARY", quote(key))),
    );
    let mut source = format!("SELECT *{selected_keys} FROM {source}");
    if let Some(predicate) = plan.and_then(|plan| plan.predicate) {
        source.push_str(&format!(" WHERE ({predicate})"));
    }
    // Freeze the SQL window before applying grid controls, including the hidden rowid.
    if let Some(plan) = plan
        && let Some(limit) = plan.window_limit
    {
        source.push_str(&format!(
            " ORDER BY {} LIMIT {limit} OFFSET {}",
            order.join(", "),
            plan.window_offset
        ));
    }
    if let Some(sort) = sort {
        let direction = if sort.descending { "DESC" } else { "ASC" };
        order.insert(
            0,
            format!("{} {direction} NULLS LAST", known(&sort.column)?),
        );
    }
    let predicate = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };
    let order = if order.is_empty() {
        String::new()
    } else {
        format!(" ORDER BY {}", order.join(", "))
    };
    let query = format!(
        "SELECT * FROM ({source}){predicate}{order} LIMIT {} OFFSET {offset}",
        size + 1
    );
    let mut statement = connection.prepare(&query).map_err(error)?;
    let mut remaining = statement
        .query(rusqlite::params_from_iter(&parameters))
        .map_err(error)?;
    let chars = Rows::cell_chars(selected.as_ref().map_or(columns.len(), Vec::len));
    let mut rows = Vec::new();
    let mut snapshots = Vec::new();
    while let Some(row) = remaining.next().map_err(error)? {
        snapshots.push(snapshot(row, &columns, &keys, !fields.is_empty()));
        let value = |index| row.get_ref(index).map(|value| cell(value, chars));
        rows.push(
            match &selected {
                Some(indices) => indices
                    .iter()
                    .copied()
                    .map(value)
                    .collect::<rusqlite::Result<Vec<_>>>(),
                None => (0..columns.len())
                    .map(value)
                    .collect::<rusqlite::Result<Vec<_>>>(),
            }
            .map_err(error)?,
        );
    }
    drop(remaining);
    drop(statement);
    let more = rows.len() > size;
    rows.truncate(size);
    snapshots.truncate(size);
    let total = if more {
        let end = Instant::now() + COUNT_DEADLINE;
        connection
            .progress_handler(1000, Some(move || Instant::now() >= end))
            .map_err(error)?;
        connection
            .query_row(
                &format!("SELECT count(*) FROM ({source}){predicate}"),
                rusqlite::params_from_iter(&parameters),
                |row| row.get::<_, i64>(0),
            )
            .ok()
            .and_then(|count| u64::try_from(count).ok())
    } else {
        (offset == 0 || !rows.is_empty()).then_some(u64::from(offset) + rows.len() as u64)
    };
    let mut info = read_columns(connection, name, 512).map_err(error)?;
    info.truncate(columns.len());
    let full_fields = if let (Some(plan), Some(selected)) = (plan, selected) {
        if !info.iter().map(|column| &column.name).eq(columns.iter()) {
            return Err(UNREADABLE_DATA);
        }
        info = selected.iter().map(|&index| info[index].clone()).collect();
        columns = plan
            .projection
            .iter()
            .map(|(label, _)| label.clone())
            .collect();
        let projected_fields = if fields.is_empty() {
            Vec::new()
        } else {
            selected
                .iter()
                .map(|&index| fields[index].clone())
                .collect()
        };
        (projected_fields, fields)
    } else {
        (fields, Vec::new())
    };
    let mut rows = Rows {
        columns,
        rows,
        truncated: more_columns,
        more_columns,
        elapsed_ms: start.elapsed().as_millis() as u64,
        ..Rows::default()
    };
    // SQLite snapshots already hold the complete row within a separate 16 KiB limit.
    rows.limit_values(&mut []);
    Ok((
        Page {
            info,
            rows,
            more,
            total,
            fields: full_fields.0,
            postgres_writes: None,
            snapshots,
        },
        full_fields.1,
    ))
}

/// The raw values of a row, unless it is too large to compare later.
fn snapshot(
    row: &rusqlite::Row<'_>,
    columns: &[String],
    keys: &[String],
    editable: bool,
) -> Option<edit::Row> {
    if !editable {
        return None;
    }
    let size: usize = (0..columns.len())
        .map(|index| match row.get_ref(index) {
            Ok(ValueRef::Text(bytes) | ValueRef::Blob(bytes)) => bytes.len(),
            _ => 8,
        })
        .sum();
    if size > edit::SNAPSHOT_BYTES {
        return None;
    }
    let read = |names: &[String], start: usize| {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| Some((name.clone(), row.get(start + index).ok()?)))
            .collect::<Option<Vec<_>>>()
    };
    Some(edit::Row {
        key: read(keys, columns.len())?,
        postgres: None,
        values: read(columns, 0)?,
    })
}

pub fn structure(path: &Path, name: &str) -> Result<Structure, &'static str> {
    let connection = read_only(path)?;
    require_relation(&connection, name)?;
    read_structure(&connection, name).map_err(|_| UNREADABLE_STRUCTURE)
}

fn read_columns(
    connection: &Connection,
    name: &str,
    limit: usize,
) -> rusqlite::Result<Vec<Column>> {
    connection
        .prepare(&format!("PRAGMA main.table_xinfo({})", quote(name)))?
        .query_map([], |row| {
            Ok(Column {
                name: row.get("name")?,
                data_type: row.get("type")?,
                primary_key: row.get::<_, i64>("pk")? > 0,
                not_null: row.get("notnull")?,
                default_value: row.get("dflt_value")?,
                comment: None,
            })
        })?
        .take(limit)
        .collect()
}

fn read_structure(connection: &Connection, name: &str) -> rusqlite::Result<Structure> {
    let (definition, definition_truncated) = connection.query_row(
        "SELECT coalesce(substr(sql, 1, ?2), ''), coalesce(length(sql) > ?2, 0) FROM main.sqlite_schema
         WHERE name = ?1 AND type IN ('table', 'view')",
        rusqlite::params![name, DDL_LIMIT],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let columns = read_columns(connection, name, 513)?;
    let foreign_keys = connection
        .prepare(
            "SELECT [from], [table], [to], on_update, on_delete
             FROM pragma_foreign_key_list(?1, 'main') ORDER BY id, seq LIMIT ?2",
        )?
        .query_map(rusqlite::params![name, OBJECTS + 1], |row| {
            Ok(ForeignKey {
                name: None,
                editable_name: None,
                column: row.get(0)?,
                target_table: row.get(1)?,
                target_column: row.get(2)?,
                update_rule: row.get(3)?,
                delete_rule: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let objects = |sql: &str| -> rusqlite::Result<Vec<Object>> {
        connection
            .prepare(sql)?
            .query_map(rusqlite::params![name, OBJECTS + 1], |row| {
                Ok(Object {
                    name: row.get(0)?,
                    definition: row.get(1)?,
                })
            })?
            .collect()
    };
    let indexes = connection
        .prepare(
            "SELECT i.name, coalesce((SELECT group_concat(coalesce(c.name, '…'), ', ')
                 FROM (SELECT name FROM pragma_index_info(i.name, 'main') ORDER BY seqno) c), ''),
                 i.[unique], i.origin, substr(s.sql, 1, 2048)
             FROM pragma_index_list(?1, 'main') i
             LEFT JOIN main.sqlite_schema s ON s.name = i.name AND s.type = 'index'
             ORDER BY i.name LIMIT ?2",
        )?
        .query_map(rusqlite::params![name, OBJECTS + 1], |row| {
            Ok(Index {
                name: row.get(0)?,
                columns: row.get(1)?,
                unique: row.get(2)?,
                origin: row.get(3)?,
                method: None,
                definition: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Structure {
        truncated: Default::default(),
        definition_truncated,
        comment: None,
        definition,
        columns,
        foreign_keys,
        indexes,
        triggers: objects(
            "SELECT name, substr(sql, 1, 2048) FROM main.sqlite_schema
             WHERE tbl_name = ?1 AND type = 'trigger' ORDER BY name LIMIT ?2",
        )?,
    }
    .limit_metadata(512))
}

fn authorize(context: AuthContext<'_>, write: bool) -> Authorization {
    match context.action {
        AuthAction::Read { .. } | AuthAction::Select | AuthAction::Recursive => {
            Authorization::Allow
        }
        AuthAction::Insert { .. } | AuthAction::Update { .. } | AuthAction::Delete { .. }
            if write =>
        {
            Authorization::Allow
        }
        AuthAction::Function { function_name }
            if !function_name.eq_ignore_ascii_case("load_extension") =>
        {
            Authorization::Allow
        }
        AuthAction::Pragma {
            pragma_name,
            pragma_value,
        } if !write => match pragma_name.to_ascii_lowercase().as_str() {
            "table_info" | "table_xinfo" | "index_info" | "index_xinfo" | "index_list"
            | "foreign_key_list" | "table_list" => Authorization::Allow,
            "database_list" | "compile_options" | "foreign_keys" | "schema_version"
            | "user_version"
                if pragma_value.is_none() =>
            {
                Authorization::Allow
            }
            _ => Authorization::Deny,
        },
        _ => Authorization::Deny,
    }
}

/// Whether `sql` is one statement that changes data, which needs confirmation.
/// Errors name why it cannot run at all.
pub fn writes(path: &Path, sql: &str) -> Result<bool, &'static str> {
    let connection = read_only(path)?;
    let statement = single(&connection, sql)?;
    Ok(!statement.readonly())
}

fn single<'a>(
    connection: &'a Connection,
    sql: &str,
) -> Result<rusqlite::Statement<'a>, &'static str> {
    const EMPTY: &str = "Enter one SQL statement.";
    const INVALID: &str = "SQLite could not run the query. Check the SQL and names.";
    if sql.len() > MAX_SQL_BYTES {
        return Err("SQL exceeds the 64 KiB limit.");
    }
    if sql.contains('\0') || sql.trim().is_empty() {
        return Err(EMPTY);
    }
    // Prepare both statements before executing either.
    let mut batch = Batch::new(connection, sql);
    let statement = batch.next().map_err(|_| INVALID)?.ok_or(EMPTY)?;
    if batch.next().map_err(|_| INVALID)?.is_some() {
        return Err("Run one SQL statement at a time.");
    }
    if statement.parameter_count() != 0 {
        return Err("Replace SQL parameters with values before running the query.");
    }
    Ok(statement)
}

/// Run one statement. Without `write` the file is opened read-only; with it,
/// only `INSERT`, `UPDATE`, and `DELETE` are allowed, in one transaction.
/// RaKit's own store is never written.
pub fn run(
    path: &Path,
    sql: &str,
    write: bool,
    own_store: &Path,
    cancelled: Arc<AtomicBool>,
) -> Result<Outcome, &'static str> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(CANCELED);
    }
    let start = Instant::now();
    if write && same_file(path, own_store) {
        return Err("RaKit's own database is read-only here.");
    }
    let flags = if write {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let mut connection = open(path, flags)?;
    // Begin before the authorizer, which denies transaction control to the SQL.
    if write {
        connection
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|_| "SQLite is busy. Try running the query again.")?;
    }
    let cancel = cancelled.clone();
    connection
        .progress_handler(
            1000,
            Some(move || cancel.load(Ordering::Relaxed) || start.elapsed() >= DEADLINE),
        )
        .and_then(|()| {
            connection.authorizer(Some(move |context: AuthContext<'_>| {
                authorize(context, write)
            }))
        })
        .map_err(|_| UNREADABLE)?;
    let failed = |error: rusqlite::Error| -> &'static str {
        if cancelled.load(Ordering::Relaxed) {
            return CANCELED;
        }
        match error.sqlite_error_code() {
            Some(ErrorCode::OperationInterrupted) => "Query timed out.",
            Some(ErrorCode::DatabaseLocked | ErrorCode::DatabaseBusy) => {
                "SQLite is busy. Try running the query again."
            }
            Some(ErrorCode::ConstraintViolation) => "The changes violate a database constraint.",
            Some(ErrorCode::TooBig) => "A query value exceeds the 8 MiB limit.",
            _ => "SQLite could not run the query. Check the SQL and names.",
        }
    };
    if write {
        let mut statement = single(&connection, sql)?;
        if statement.column_count() != 0 {
            return Err("Remove RETURNING before running a write statement.");
        }
        let rows = statement.execute([]).map_err(failed)?;
        drop(statement);
        if cancelled.load(Ordering::Relaxed) {
            return Err(CANCELED);
        }
        // Dropping the connection on an earlier error rolls the change back.
        connection
            .authorizer(None::<fn(AuthContext<'_>) -> Authorization>)
            .and_then(|()| connection.execute_batch("COMMIT"))
            .map_err(failed)?;
        return Ok(Outcome::Changed {
            rows,
            elapsed_ms: start.elapsed().as_millis() as u64,
        });
    }
    let mut statement = single(&connection, sql)?;
    if !statement.readonly() || statement.column_count() == 0 {
        return Err("Run a read-only query or one INSERT, UPDATE, or DELETE.");
    }
    let mut result = Rows {
        columns: statement
            .column_names()
            .take(COLUMNS)
            .map(str::to_owned)
            .collect(),
        truncated: statement.column_count() > COLUMNS,
        more_columns: statement.column_count() > COLUMNS,
        ..Rows::default()
    };
    result.info = result
        .columns
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let mut column = Column {
                name: name.clone(),
                data_type: String::new(),
                primary_key: false,
                not_null: false,
                default_value: None,
                comment: None,
            };
            if let Ok(Some((_, _, _, declared, _, not_null, primary_key, _))) =
                statement.column_metadata(index)
            {
                column.data_type = declared
                    .map(|declared| declared.to_string_lossy().into_owned())
                    .unwrap_or_default();
                column.not_null = not_null;
                column.primary_key = primary_key;
            }
            column
        })
        .collect();
    let chars = Rows::cell_chars(result.columns.len());
    let mut budget = MAX_RESULT_BYTES;
    let mut rows = statement.query([]).map_err(failed)?;
    while let Some(row) = rows.next().map_err(failed)? {
        if cancelled.load(Ordering::Relaxed) {
            return Err(CANCELED);
        }
        let values = (0..result.columns.len())
            .map(|index| Ok(cell(row.get_ref(index)?, chars)))
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(failed)?;
        let bytes: usize = values
            .iter()
            // `limit_values` trims long cells afterwards, so they cost no more
            // than this and do not push later rows out.
            .map(|value| 6 + value.as_ref().map_or(0, |v| v.len().min(ROW_CELL_COST)))
            .sum();
        if result.rows.len() == MAX_ROWS || bytes > budget {
            result.truncated = true;
            break;
        }
        budget -= bytes;
        result.rows.push(values);
    }
    result.limit_values(&mut []);
    result.elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(Outcome::Rows(result))
}

fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let identity = |path: &Path| path.metadata().ok().map(|m| (m.dev(), m.ino()));
    a == b || identity(a).is_some_and(|a| Some(a) == identity(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, std::path::PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.db");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch("CREATE TABLE items(id INTEGER PRIMARY KEY, label TEXT)")
            .unwrap();
        for id in 1..=30 {
            connection
                .execute("INSERT INTO items VALUES (?1, 'x' || ?1)", [id])
                .unwrap();
        }
        (directory, path)
    }

    #[test]
    fn oversized_pages_never_export_shortened_text_as_complete() {
        let (_directory, path) = fixture();
        Connection::open(&path)
            .unwrap()
            .execute("UPDATE items SET label = ?1", ["界".repeat(10000)])
            .unwrap();
        let page = preview(&path, "items", 0, 30, None, &[]).unwrap();
        assert_eq!(page.rows.rows.len(), 30);
        assert!(page.rows.truncated);
        assert!(page.rows.complete(0, Some(0)));
        assert!(!page.rows.complete(0, Some(1)));
        assert!(!page.rows.complete(0, None));
        assert!(page.snapshots[0].is_none());
        let small = preview(&path, "items", 0, 10, None, &[]).unwrap();
        assert!(small.rows.complete(0, None));
        assert_eq!(small.rows.rows[0][1], Some("界".repeat(10000)));
    }

    #[test]
    fn filters_and_sorts_before_paging() {
        let (_directory, path) = fixture();
        let sort = Sort {
            column: "id".into(),
            descending: true,
        };
        let filter = Filter {
            column: "label".into(),
            operator: Operator::Contains,
            value: "x2".into(),
        };
        let page = preview(&path, "items", 0, 10, Some(&sort), &[filter]).unwrap();
        assert_eq!(page.total, Some(11));
        assert!(page.more);
        assert_eq!(page.rows.rows[0][0].as_deref(), Some("29"));
    }

    #[test]
    fn writes_need_permission_and_spare_the_own_store() {
        let (_directory, path) = fixture();
        let flag = Arc::new(AtomicBool::new(false));
        let none = Path::new("/nonexistent");
        let sql = "DELETE FROM items WHERE id > 28";
        assert!(writes(&path, sql).unwrap());
        assert!(run(&path, sql, false, none, flag.clone()).is_err());
        assert!(run(&path, sql, true, &path, flag.clone()).is_err());
        assert!(run(&path, "DROP TABLE items", true, none, flag.clone()).is_err());
        let canceled = Arc::new(AtomicBool::new(true));
        assert!(matches!(
            run(&path, sql, true, none, canceled),
            Err(CANCELED)
        ));
        let done = run(&path, sql, true, none, flag).unwrap();
        assert!(matches!(done, Outcome::Changed { rows: 2, .. }));
    }
}
