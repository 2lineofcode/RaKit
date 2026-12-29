//! Row changes, adapted from RaKit's `database/{sqlite_edit,row_write}.rs`
//! (3cab6227). Every change matches the whole row as it was read, runs in one
//! transaction, and is rolled back when anything else would change with it.

use super::{authorize, open, quote, same_file};
pub use rusqlite::types::Value;
use rusqlite::{Connection, ErrorCode, OpenFlags, hooks::AuthContext};
use std::{path::Path, time::Instant};

/// The most bytes of one row kept to detect a conflicting change.
pub(super) const SNAPSHOT_BYTES: usize = 16 * 1024;
const CONFLICT: &str = "This row changed. Refresh the table before trying again.";

#[derive(Clone)]
pub struct Field {
    pub name: String,
    pub declared: String,
    pub primary_key: bool,
    pub not_null: bool,
    pub has_default: bool,
    pub generated: bool,
}

/// A row as it was read: how to find it and every value it held.
#[derive(Clone)]
pub struct Row {
    pub(in crate::database) key: Vec<(String, Value)>,
    pub(in crate::database) values: Vec<(String, Value)>,
    pub(in crate::database) postgres: Option<crate::database::postgres::edit::Stamp>,
}

impl Row {
    pub fn value(&self, column: &str) -> Option<&Value> {
        self.values
            .iter()
            .find(|(name, _)| name == column)
            .map(|(_, value)| value)
    }
}

/// What a form field asks for. A column left out keeps its current or default value.
#[derive(Clone)]
pub enum Input {
    Null,
    Text(String),
}

pub enum Change {
    Insert(Vec<(String, Input)>),
    Update(Row, Vec<(String, Input)>),
    /// Copy a row inside SQLite, replacing the listed columns.
    Duplicate(Row, Vec<(String, Input)>),
    Delete(Vec<Row>),
}

fn parse(field: &Field, original: Option<&Value>, input: &Input) -> Result<Value, &'static str> {
    let Input::Text(text) = input else {
        return Ok(Value::Null);
    };
    let declared = field.declared.to_ascii_uppercase();
    let integer = || {
        text.trim()
            .parse()
            .map(Value::Integer)
            .map_err(|_| "Enter a whole number for this column.")
    };
    let real = || {
        text.trim()
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite())
            .map(Value::Real)
            .ok_or("Enter a number for this column.")
    };
    // SQLite's affinity rules decide the type a new value takes.
    if declared.contains("INT") {
        integer()
    } else if ["CHAR", "CLOB", "TEXT"]
        .iter()
        .any(|kind| declared.contains(kind))
    {
        Ok(Value::Text(text.clone()))
    } else if ["REAL", "FLOA", "DOUB"]
        .iter()
        .any(|kind| declared.contains(kind))
    {
        real()
    } else {
        // BLOB affinity (also an untyped column) stores text as typed.
        let numeric = !declared.is_empty() && !declared.contains("BLOB");
        match original {
            // NUMERIC and untyped columns also hold fractions.
            Some(Value::Integer(_)) => integer().or_else(|_| real()),
            Some(Value::Real(_)) => real(),
            Some(Value::Text(_)) => Ok(Value::Text(text.clone())),
            _ if !numeric => Ok(Value::Text(text.clone())),
            _ => Ok(integer()
                .or_else(|_| real())
                .unwrap_or_else(|_| Value::Text(text.clone()))),
        }
    }
}

/// `WHERE` for one row, with placeholders starting after `bound`.
fn matching(row: &Row, bound: &mut Vec<Value>) -> String {
    row.key
        .iter()
        .chain(&row.values)
        .map(|(column, value)| {
            bound.push(value.clone());
            format!("{} IS ?{} COLLATE BINARY", quote(column), bound.len())
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn assignments(
    fields: &[Field],
    original: Option<&Row>,
    values: &[(String, Input)],
) -> Result<Vec<(String, Value)>, &'static str> {
    values
        .iter()
        .map(|(column, input)| {
            let field = fields
                .iter()
                .find(|field| field.name == *column && !field.generated)
                .ok_or("This column can no longer be edited.")?;
            let value = parse(field, original.and_then(|row| row.value(column)), input)?;
            Ok((quote(column), value))
        })
        .collect()
}

pub(super) fn fields(connection: &Connection, table: &str) -> rusqlite::Result<Vec<Field>> {
    let mut fields = connection
        .prepare(&format!("PRAGMA main.table_xinfo({})", quote(table)))?
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>("hidden")?,
                Field {
                    name: row.get("name")?,
                    declared: row.get("type")?,
                    primary_key: row.get::<_, i64>("pk")? > 0,
                    not_null: row.get("notnull")?,
                    has_default: row.get::<_, Option<String>>("dflt_value")?.is_some(),
                    generated: false,
                },
            ))
        })?
        .filter_map(|entry| match entry {
            // 1 is a virtual table's hidden column; 2 and 3 are generated.
            Ok((1, _)) => None,
            Ok((hidden, field)) => Some(Ok(Field {
                generated: hidden > 1,
                ..field
            })),
            Err(error) => Some(Err(error)),
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if fields.iter().filter(|field| field.primary_key).count() == 1
        && let Some(field) = fields
            .iter_mut()
            .find(|field| field.primary_key && field.declared.eq_ignore_ascii_case("integer"))
    {
        // A rowid alias has no separate primary-key index.
        field.has_default |= !connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_index_list(?1, 'main') WHERE origin = 'pk')",
            [table],
            |row| row.get::<_, bool>(0),
        )?;
    }
    Ok(fields)
}

fn failed(error: rusqlite::Error) -> &'static str {
    match error.sqlite_error_code() {
        Some(ErrorCode::OperationInterrupted) => "Query timed out.",
        Some(ErrorCode::DatabaseLocked | ErrorCode::DatabaseBusy) => {
            "SQLite is busy. Try running the query again."
        }
        Some(ErrorCode::ConstraintViolation) => "The changes violate a database constraint.",
        _ => "SQLite could not save the changes. Check the SQL and database file.",
    }
}

/// Apply `change` to `table` and return the number of rows it changed.
pub fn change(
    path: &Path,
    table: &str,
    own_store: &Path,
    change: Change,
) -> Result<usize, &'static str> {
    if same_file(path, own_store) {
        return Err("RaKit's own database is read-only here.");
    }
    let mut connection = open(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let start = Instant::now();
    connection
        .pragma_update(None, "foreign_keys", true)
        .and_then(|()| {
            connection.progress_handler(1000, Some(move || start.elapsed() >= super::DEADLINE))
        })
        .and_then(|()| connection.execute_batch("BEGIN IMMEDIATE"))
        .map_err(failed)?;
    let fields = fields(&connection, table).map_err(failed)?;
    let source = format!("main.{}", quote(table));
    let mut statements = Vec::new();
    match change {
        Change::Insert(values) => {
            let values = assignments(&fields, None, &values)?;
            let sql = if values.is_empty() {
                format!("INSERT INTO {source} DEFAULT VALUES")
            } else {
                let (columns, bound): (Vec<_>, Vec<_>) = values.iter().cloned().unzip();
                format!(
                    "INSERT INTO {source} ({}) VALUES ({})",
                    columns.join(", "),
                    vec!["?"; bound.len()].join(", ")
                )
            };
            statements.push((sql, values.into_iter().map(|(_, value)| value).collect()));
        }
        Change::Update(row, values) => {
            let values = assignments(&fields, Some(&row), &values)?;
            if values.is_empty() {
                return Ok(0);
            }
            let mut bound = Vec::new();
            let set: Vec<_> = values
                .into_iter()
                .map(|(column, value)| {
                    bound.push(value);
                    format!("{column} = ?{}", bound.len())
                })
                .collect();
            let predicate = matching(&row, &mut bound);
            statements.push((
                format!("UPDATE {source} SET {} WHERE {predicate}", set.join(", ")),
                bound,
            ));
        }
        Change::Duplicate(row, values) => {
            let replaced = assignments(&fields, Some(&row), &values)?;
            let mut bound = Vec::new();
            let mut columns = Vec::new();
            let mut selected = Vec::new();
            for field in fields.iter().filter(|field| !field.generated) {
                let column = quote(&field.name);
                if let Some((_, value)) = replaced.iter().find(|(name, _)| *name == column) {
                    bound.push(value.clone());
                    selected.push(format!("?{}", bound.len()));
                } else if field.primary_key {
                    // The database assigns a fresh key.
                    continue;
                } else {
                    selected.push(column.clone());
                }
                columns.push(column);
            }
            let predicate = matching(&row, &mut bound);
            if columns.is_empty() {
                let matches: bool = connection
                    .query_row(
                        &format!("SELECT EXISTS(SELECT 1 FROM {source} WHERE {predicate})"),
                        rusqlite::params_from_iter(bound),
                        |row| row.get(0),
                    )
                    .map_err(failed)?;
                if !matches {
                    return Err(CONFLICT);
                }
                statements.push((format!("INSERT INTO {source} DEFAULT VALUES"), Vec::new()));
            } else {
                statements.push((
                    format!(
                        "INSERT INTO {source} ({}) SELECT {} FROM {source} WHERE {predicate}",
                        columns.join(", "),
                        selected.join(", ")
                    ),
                    bound,
                ));
            }
        }
        Change::Delete(rows) => {
            for row in &rows {
                let mut bound = Vec::new();
                let predicate = matching(row, &mut bound);
                statements.push((format!("DELETE FROM {source} WHERE {predicate}"), bound));
            }
        }
    }
    connection
        .authorizer(Some(|context: AuthContext<'_>| authorize(context, true)))
        .map_err(failed)?;
    let before = connection.total_changes();
    for (sql, bound) in &statements {
        let changed = connection
            .execute(sql, rusqlite::params_from_iter(bound))
            .map_err(failed)?;
        if changed != 1 {
            return Err(CONFLICT);
        }
    }
    // Triggers and cascades count here. Dropping the connection rolls back.
    if connection.total_changes() - before != statements.len() as u64 {
        return Err("This change would also alter other rows. Run it from the SQL editor.");
    }
    connection
        .authorizer(None::<fn(AuthContext<'_>) -> rusqlite::hooks::Authorization>)
        .and_then(|()| connection.execute_batch("COMMIT"))
        .map_err(failed)?;
    Ok(statements.len())
}

#[cfg(test)]
mod tests {
    use super::super::preview;
    use super::*;

    fn fixture(schema: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.db");
        Connection::open(&path)
            .unwrap()
            .execute_batch(schema)
            .unwrap();
        (directory, path)
    }

    fn rows(path: &Path) -> Vec<Row> {
        preview(path, "t", 0, 100, None, &[])
            .unwrap()
            .snapshots
            .into_iter()
            .flatten()
            .collect()
    }

    fn text(value: &str) -> Input {
        Input::Text(value.into())
    }

    #[test]
    fn shortened_grid_values_keep_full_rows_for_editing() {
        let (_directory, path) = fixture(
            "CREATE TABLE t(id INTEGER PRIMARY KEY, label TEXT);
             WITH RECURSIVE ids(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM ids WHERE i<100)
             INSERT INTO t SELECT i, printf('%08000d', i) FROM ids;",
        );
        let page = preview(&path, "t", 0, 100, None, &[]).unwrap();
        assert!(!page.rows.complete(0, Some(1)));
        assert!(page.snapshots.iter().all(Option::is_some));
        let row = page.snapshots[0].clone().unwrap();
        let update = Change::Update(row, vec![("label".into(), text("edited"))]);
        assert_eq!(change(&path, "t", Path::new("/nonexistent"), update), Ok(1));
    }

    #[test]
    fn edits_duplicates_and_rolls_back_stale_batches() {
        let (_directory, path) = fixture(
            "CREATE TABLE t(id INTEGER PRIMARY KEY, label TEXT DEFAULT 'new', n INT);
             INSERT INTO t VALUES (1, 'a', 1), (2, 'b', NULL);",
        );
        let none = Path::new("/nonexistent");
        let old = rows(&path);
        let apply = |change_| change(&path, "t", none, change_);
        assert_eq!(
            apply(Change::Update(
                old[0].clone(),
                vec![("label".into(), text("z"))]
            )),
            Ok(1)
        );
        // The first snapshot is now stale, so neither row may be deleted.
        assert_eq!(apply(Change::Delete(old.clone())), Err(CONFLICT));
        assert_eq!(rows(&path).len(), 2);
        assert!(
            apply(Change::Update(
                old[1].clone(),
                vec![("n".into(), text("x"))]
            ))
            .is_err()
        );
        assert_eq!(apply(Change::Duplicate(old[1].clone(), vec![])), Ok(1));
        assert_eq!(apply(Change::Insert(vec![])), Ok(1));
        assert_eq!(apply(Change::Delete(rows(&path))), Ok(4));
    }

    fn stored(path: &Path, sql: &str) -> Vec<String> {
        Connection::open(path)
            .unwrap()
            .prepare(sql)
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn new_values_without_numeric_affinity_stay_text() {
        let (_directory, path) = fixture("CREATE TABLE t(a, b TEXT, c BLOB);");
        let values = ["a", "b", "c"].map(|name| (name.to_owned(), text("007")));
        let none = Path::new("/nonexistent");
        change(&path, "t", none, Change::Insert(values.to_vec())).unwrap();
        Connection::open(&path)
            .unwrap()
            .execute_batch("INSERT INTO t DEFAULT VALUES")
            .unwrap();
        let empty = rows(&path).remove(1);
        change(&path, "t", none, Change::Update(empty, values.to_vec())).unwrap();
        assert_eq!(
            stored(&path, "SELECT quote(a) || quote(b) || quote(c) FROM t"),
            ["'007''007''007'"; 2]
        );
    }

    #[test]
    fn integers_outside_int_columns_accept_fractions() {
        let (_directory, path) = fixture(
            "CREATE TABLE t(a NUMERIC, b DECIMAL(10,2), c);
             INSERT INTO t VALUES (1, 2, 3);",
        );
        let values = ["a", "b", "c"].map(|name| (name.to_owned(), text("10.5")));
        let row = rows(&path).remove(0);
        change(
            &path,
            "t",
            Path::new("/nonexistent"),
            Change::Update(row, values.to_vec()),
        )
        .unwrap();
        assert_eq!(
            stored(&path, "SELECT quote(a) || quote(b) || quote(c) FROM t"),
            ["10.510.510.5"]
        );
    }

    #[test]
    fn refuses_cascades_and_keeps_rows_without_a_primary_key_editable() {
        let (_directory, path) = fixture(
            "CREATE TABLE t(label TEXT);
             CREATE TABLE log(x);
             CREATE TRIGGER noisy AFTER DELETE ON t BEGIN INSERT INTO log VALUES (1); END;
             INSERT INTO t VALUES ('a');",
        );
        let none = Path::new("/nonexistent");
        let row = rows(&path).remove(0);
        assert!(change(&path, "t", none, Change::Delete(vec![row.clone()])).is_err());
        assert_eq!(rows(&path).len(), 1);
        assert_eq!(
            change(
                &path,
                "t",
                none,
                Change::Update(row, vec![("label".into(), Input::Null)])
            ),
            Ok(1)
        );
    }
}
