//! SQLite reading and writing, adapted from RaKit's `database/{mod,preview,
//! properties,browse,query_engine,query_write}.rs` (3cab6227).

mod browse;
mod catalog;
mod connection;
pub mod diagram;
pub mod edit;
pub mod projected;
mod query;
pub mod schema;
#[cfg(test)]
mod tests;

pub use browse::preview;
use browse::read_page;
pub use catalog::{catalog, catalog_with_store, structure};
use connection::{open, read_only, same_file};
use query::{authorize, single};
pub use query::{run, writes};
use rusqlite::types::ValueRef;
use std::time::Duration;

pub(super) const COLUMNS: usize = 128;
pub(super) const MAX_ROWS: usize = 200;
pub(super) const MAX_RESULT_BYTES: usize = 512 * 1024;
/// What one cell of a raw result counts for when deciding how many rows fit.
pub(super) const ROW_CELL_COST: usize = 256;
const MAX_SQL_BYTES: usize = 64 * 1024;
const DEADLINE: Duration = Duration::from_secs(5);
const OBJECTS: i64 = 128;
const UNREADABLE: &str = "Unable to read this SQLite database.";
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

impl Filter {
    pub(super) fn validate_value(&self) -> Result<(), &'static str> {
        if self.value.len() > 2048 || self.value.contains('\0') {
            return Err("A filter value must be at most 2 KiB and contain no NUL characters.");
        }
        Ok(())
    }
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
