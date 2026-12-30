use super::{
    CANCELED, COLUMNS, Column, DEADLINE, MAX_RESULT_BYTES, MAX_ROWS, MAX_SQL_BYTES, Outcome,
    ROW_CELL_COST, Rows, UNREADABLE, cell, open, read_only, same_file,
};
use rusqlite::{
    Batch, Connection, ErrorCode, OpenFlags,
    fallible_iterator::FallibleIterator,
    hooks::{AuthAction, AuthContext, Authorization},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

pub(super) fn authorize(context: AuthContext<'_>, write: bool) -> Authorization {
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

pub(super) fn single<'a>(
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
