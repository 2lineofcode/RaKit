//! SQLite schema forms and transactional schema review, ported from RaKit's
//! database/schema.rs and database/schema_edit.rs.

use super::{DEADLINE, MAX_SQL_BYTES, open, quote, same_file, single};
use rusqlite::OpenFlags;
use std::{collections::HashSet, os::unix::fs::MetadataExt, path::Path, time::Instant};

const INVALID: &str = "Check the schema change fields.";
const READ: &str = "Unable to read the current schema.";
const WRITE: &str =
    "Unable to apply the schema change. Check permissions, dependencies, and existing data.";
const STALE: &str = "The schema changed. Generate a new preview before applying.";

pub const TYPES: [&str; 5] = ["INTEGER", "TEXT", "REAL", "BOOLEAN", "BLOB"];
pub const RULES: [&str; 5] = [
    "NO ACTION",
    "RESTRICT",
    "CASCADE",
    "SET NULL",
    "SET DEFAULT",
];
pub const TIMINGS: [&str; 2] = ["BEFORE", "AFTER"];
pub const EVENTS: [&str; 3] = ["INSERT", "UPDATE", "DELETE"];

pub struct Column {
    pub name: String,
    pub kind: usize,
    pub required: bool,
    pub primary: bool,
}

pub enum Change {
    CreateTable {
        name: String,
        columns: Vec<Column>,
    },
    CreateView {
        name: String,
        query: String,
    },
    RenameTable(String),
    AddColumn {
        column: Column,
        default: String,
    },
    RenameColumn {
        column: String,
        name: String,
    },
    DropColumn(String),
    ColumnType {
        column: String,
        kind: usize,
    },
    ColumnDefault {
        column: String,
        value: String,
    },
    ColumnRequired {
        column: String,
        required: bool,
    },
    Comment {
        column: Option<String>,
        text: String,
    },
    AddReference {
        column: Column,
        table: String,
        target: String,
        update: usize,
        delete: usize,
    },
    SaveIndex {
        existing: Option<String>,
        name: String,
        columns: Vec<String>,
        unique: bool,
    },
    DropIndex(String),
    SaveForeignKey {
        existing: Option<String>,
        name: String,
        columns: Vec<String>,
        target_schema: String,
        target_table: String,
        target_columns: Vec<String>,
        update: usize,
        delete: usize,
    },
    DropForeignKey(String),
    SaveTrigger {
        existing: Option<String>,
        name: String,
        timing: usize,
        event: usize,
        body: String,
    },
    DropTrigger(String),
    SavePostgresTrigger {
        existing: Option<String>,
        name: String,
        timing: usize,
        event: usize,
        function_schema: String,
        function_name: String,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct Preview {
    pub sql: String,
    revision: (u64, u64, i64),
}

fn identifier(name: &str) -> Result<String, &'static str> {
    if name.is_empty()
        || name.len() > 4096
        || name.chars().any(char::is_control)
        || name
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sqlite_"))
    {
        return Err(INVALID);
    }
    Ok(quote(name))
}

fn create_name(name: &str, kind: &'static str) -> Result<String, &'static str> {
    if name.is_empty()
        || name.len() > 255
        || name.trim() != name
        || name.chars().any(char::is_control)
        || (kind != "column"
            && name
                .get(..7)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("sqlite_")))
    {
        return Err(match kind {
            "table" => "Enter a valid table name.",
            "view" => "Enter a valid view name.",
            _ => "Enter a valid column name.",
        });
    }
    Ok(quote(name))
}

fn option<const N: usize>(
    options: [&'static str; N],
    index: usize,
) -> Result<&'static str, &'static str> {
    options.get(index).copied().ok_or(INVALID)
}

pub(crate) fn default_value(value: &str) -> Result<String, &'static str> {
    let trimmed = value.trim();
    let upper = trimmed.to_ascii_uppercase();
    if trimmed.len() <= 4096 && !trimmed.contains('\0') {
        if matches!(
            upper.as_str(),
            "NULL" | "FALSE" | "TRUE" | "CURRENT_TIMESTAMP"
        ) {
            return Ok(upper);
        }
        if trimmed.parse::<f64>().is_ok_and(f64::is_finite) {
            return Ok(trimmed.to_owned());
        }
        if let Some(inner) = trimmed
            .strip_prefix('\'')
            .and_then(|v| v.strip_suffix('\''))
            && inner.replace("''", "'").replace('\'', "''") == inner
        {
            return Ok(trimmed.to_owned());
        }
    }
    Err("Enter a default literal such as 0, TRUE, or 'text'.")
}

impl Change {
    fn existing(&self) -> Option<(&'static str, &str)> {
        match self {
            Self::SaveIndex {
                existing: Some(name),
                ..
            }
            | Self::DropIndex(name) => Some(("index", name)),
            Self::SaveTrigger {
                existing: Some(name),
                ..
            }
            | Self::DropTrigger(name) => Some(("trigger", name)),
            _ => None,
        }
    }

    fn statements(&self, table_name: &str) -> Result<Vec<String>, &'static str> {
        match self {
            Self::CreateTable { name, columns } => {
                let name = create_name(name, "table")?;
                if !(1..=64).contains(&columns.len()) {
                    return Err("A table needs between 1 and 64 columns.");
                }
                let mut seen = HashSet::new();
                let mut definitions = Vec::new();
                let mut primary = Vec::new();
                for column in columns {
                    if !seen.insert(column.name.to_ascii_lowercase()) {
                        return Err("Column names must be unique.");
                    }
                    let name = create_name(&column.name, "column")?;
                    let kind = option(TYPES, column.kind)?;
                    let required = if column.primary || column.required {
                        " NOT NULL"
                    } else {
                        ""
                    };
                    definitions.push(format!("{name} {kind}{required}"));
                    if column.primary {
                        primary.push(name);
                    }
                }
                if !primary.is_empty() {
                    definitions.push(format!("PRIMARY KEY ({})", primary.join(", ")));
                }
                return Ok(vec![format!(
                    "CREATE TABLE main.{name} ({})",
                    definitions.join(", ")
                )]);
            }
            Self::CreateView { name, query } => {
                let name = create_name(name, "view")?;
                if query.trim().is_empty() || query.len() > MAX_SQL_BYTES || query.contains('\0') {
                    return Err("Enter one SQL statement.");
                }
                return Ok(vec![format!("CREATE VIEW main.{name} AS {query}")]);
            }
            _ => {}
        }

        let name = identifier(table_name)?;
        let table = format!("main.{name}");
        let mut statements = Vec::new();
        if let Some((kind, existing)) = self.existing() {
            statements.push(format!("DROP {kind} main.{}", identifier(existing)?));
        }
        let sql = match self {
            Self::RenameTable(new) => format!("ALTER TABLE {table} RENAME TO {}", identifier(new)?),
            Self::AddColumn { column, default } => {
                let mut sql = format!(
                    "ALTER TABLE {table} ADD COLUMN {} {}",
                    identifier(&column.name)?,
                    option(TYPES, column.kind)?
                );
                if !default.trim().is_empty() {
                    sql.push_str(&format!(" DEFAULT {}", default_value(default)?));
                }
                if column.required {
                    sql.push_str(" NOT NULL");
                }
                sql
            }
            Self::RenameColumn { column, name } => format!(
                "ALTER TABLE {table} RENAME COLUMN {} TO {}",
                identifier(column)?,
                identifier(name)?
            ),
            Self::DropColumn(column) => {
                format!("ALTER TABLE {table} DROP COLUMN {}", identifier(column)?)
            }
            Self::AddReference {
                column,
                table: parent,
                target,
                update,
                delete,
            } => format!(
                "ALTER TABLE {table} ADD COLUMN {} {} REFERENCES {} ({}) ON UPDATE {} ON DELETE {}",
                identifier(&column.name)?,
                option(TYPES, column.kind)?,
                identifier(parent)?,
                identifier(target)?,
                option(RULES, *update)?,
                option(RULES, *delete)?,
            ),
            Self::SaveIndex {
                name: index,
                columns,
                unique,
                ..
            } => {
                if !(1..=32).contains(&columns.len()) {
                    return Err(INVALID);
                }
                let columns = columns
                    .iter()
                    .map(|column| identifier(column))
                    .collect::<Result<Vec<_>, _>>()?;
                let unique = if *unique { "UNIQUE " } else { "" };
                format!(
                    "CREATE {unique}INDEX main.{} ON {name} ({})",
                    identifier(index)?,
                    columns.join(", ")
                )
            }
            Self::SaveTrigger {
                name: trigger,
                timing,
                event,
                body,
                ..
            } => {
                let body = body.trim();
                if body.is_empty() || body.len() > 16_384 || body.contains('\0') {
                    return Err("Enter a trigger body of up to 16 KiB.");
                }
                let end = if body.ends_with(';') { "" } else { ";" };
                format!(
                    "CREATE TRIGGER main.{} {} {} ON {name} FOR EACH ROW BEGIN\n{body}{end}\nEND",
                    identifier(trigger)?,
                    option(TIMINGS, *timing)?,
                    option(EVENTS, *event)?
                )
            }
            Self::DropIndex(_) | Self::DropTrigger(_) => return Ok(statements),
            Self::ColumnType { .. }
            | Self::ColumnDefault { .. }
            | Self::ColumnRequired { .. }
            | Self::Comment { .. }
            | Self::SavePostgresTrigger { .. }
            | Self::SaveForeignKey { .. }
            | Self::DropForeignKey(_) => return Err(INVALID),
            Self::CreateTable { .. } | Self::CreateView { .. } => unreachable!(),
        };
        statements.push(sql);
        Ok(statements)
    }
}

pub fn change(
    path: &Path,
    own_store: &Path,
    table: &str,
    change: &Change,
    confirmation: Option<&Preview>,
) -> Result<Option<Preview>, &'static str> {
    if same_file(path, own_store) {
        return Err("RaKit's own database is read-only here.");
    }
    let statements = change.statements(table)?;
    let create = matches!(
        change,
        Change::CreateTable { .. } | Change::CreateView { .. }
    );
    let apply = create || confirmation.is_some();
    let path = &path.canonicalize().map_err(|_| READ)?;
    let identity = path.metadata().map_err(|_| READ)?;
    let flags = if apply {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let mut conn = open(path, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    let start = Instant::now();
    conn.progress_handler(1000, Some(move || start.elapsed() >= DEADLINE))
        .map_err(|_| READ)?;
    conn.execute_batch("PRAGMA foreign_keys=ON")
        .map_err(|_| READ)?;
    let tx = conn
        .transaction_with_behavior(if apply {
            rusqlite::TransactionBehavior::Immediate
        } else {
            rusqlite::TransactionBehavior::Deferred
        })
        .map_err(|_| WRITE)?;
    let version: i64 = tx
        .query_row("PRAGMA main.schema_version", [], |row| row.get(0))
        .map_err(|_| READ)?;
    let still_same = path
        .metadata()
        .is_ok_and(|value| (value.dev(), value.ino()) == (identity.dev(), identity.ino()));
    if !still_same || same_file(path, own_store) {
        return Err(STALE);
    }
    let preview = Preview {
        sql: format!("{};", statements.join(";\n")),
        revision: (identity.dev(), identity.ino(), version),
    };
    if confirmation.is_some_and(|expected| expected != &preview) {
        return Err(STALE);
    }
    if !create {
        let table_exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_list(?1) WHERE schema='main' AND type='table' AND name=?1)",
            [table], |row| row.get(0),
        ).map_err(|_| READ)?;
        if !table_exists {
            return Err("This table is unavailable for schema editing.");
        }
    }
    if let Some((kind, name)) = change.existing() {
        let sql = if kind == "index" {
            "SELECT EXISTS(SELECT 1 FROM pragma_index_list(?1, 'main') WHERE name=?2 AND origin='c')"
        } else {
            "SELECT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='trigger' AND tbl_name=?1 AND name=?2)"
        };
        let exists: bool = tx
            .query_row(sql, [table, name], |row| row.get(0))
            .map_err(|_| READ)?;
        if !exists {
            return Err("This schema object is unavailable for editing.");
        }
    }
    let check_column = |table, column| {
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_xinfo(?1, 'main') WHERE name=?2 COLLATE NOCASE)",
            [table, column], |row| row.get(0),
        ).map_err(|_| READ)?;
        if exists {
            Ok(())
        } else {
            Err("A selected column is no longer available.")
        }
    };
    match change {
        Change::SaveIndex { columns, .. } => {
            for column in columns {
                check_column(table, column.as_str())?;
            }
        }
        Change::AddReference { table, target, .. } => {
            check_column(table.as_str(), target.as_str())?
        }
        _ => {}
    }
    if !apply {
        return Ok(Some(preview));
    }
    for sql in statements {
        let mut statement = single(&tx, &sql)?;
        if statement.readonly() || statement.column_count() != 0 {
            return Err(INVALID);
        }
        statement.execute([]).map_err(|_| WRITE)?;
    }
    if let Change::AddReference { column, .. } = change {
        tx.prepare(&format!(
            "EXPLAIN INSERT INTO main.{} ({}) VALUES (NULL)",
            identifier(table)?,
            identifier(&column.name)?
        ))
        .map_err(|_| "The referenced column must be a valid parent key.")?;
    }
    if start.elapsed() >= DEADLINE {
        return Err(WRITE);
    }
    tx.commit().map_err(|_| WRITE)?;
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn review_rejects_stale_schema_and_trigger_tail_rolls_back() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("file.db");
        let own = root.path().join("rakit.sqlite3");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE t(id INTEGER); CREATE TRIGGER stamp AFTER INSERT ON t BEGIN SELECT 1; END").unwrap();
        let rename = Change::RenameTable("renamed".into());
        let preview = change(&path, &own, "t", &rename, None).unwrap().unwrap();
        conn.execute_batch("CREATE TABLE other(id)").unwrap();
        assert_eq!(
            change(&path, &own, "t", &rename, Some(&preview)).err(),
            Some(STALE)
        );
        let trigger = Change::SaveTrigger {
            existing: Some("stamp".into()),
            name: "stamp".into(),
            timing: 1,
            event: 0,
            body: "SELECT 1; END; DELETE FROM t; --".into(),
        };
        let preview = change(&path, &own, "t", &trigger, None).unwrap().unwrap();
        assert!(change(&path, &own, "t", &trigger, Some(&preview)).is_err());
        assert!(
            conn.query_row(
                "SELECT name FROM sqlite_schema WHERE type='trigger'",
                [],
                |row| row.get::<_, String>(0)
            )
            .is_ok_and(|name| name == "stamp")
        );
        let preview = change(&path, &own, "t", &rename, None).unwrap().unwrap();
        assert!(
            change(&path, &own, "t", &rename, Some(&preview))
                .unwrap()
                .is_none()
        );
        assert!(conn.prepare("SELECT id FROM renamed").is_ok());
    }

    #[test]
    fn creates_quoted_tables_and_valid_views() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("file.db");
        let own = root.path().join("rakit.sqlite3");
        let conn = Connection::open(&path).unwrap();
        let name = "with \"quote";
        change(
            &path,
            &own,
            "",
            &Change::CreateTable {
                name: name.into(),
                columns: vec![Column {
                    name: "id".into(),
                    kind: 0,
                    required: false,
                    primary: true,
                }],
            },
            None,
        )
        .unwrap();
        change(
            &path,
            &own,
            "",
            &Change::CreateView {
                name: "all ids".into(),
                query: format!("SELECT id FROM {}", quote(name)),
            },
            None,
        )
        .unwrap();
        assert!(conn.prepare("SELECT id FROM \"all ids\"").is_ok());
        assert!(
            change(
                &path,
                &path,
                "",
                &Change::CreateView {
                    name: "blocked".into(),
                    query: "SELECT 1".into(),
                },
                None
            )
            .is_err()
        );
    }
}
