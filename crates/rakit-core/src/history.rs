//! Local command history in the RaKit `terminal_history` table.

use crate::{DataDir, layout};
use rusqlite::params;

/// Newest executions kept in the database, shared with RaKit.
pub const LIMIT: usize = 10_000;

pub struct Record {
    pub command: String,
    pub cwd: Option<String>,
    pub started_at: i64,
    pub completed_at: i64,
    pub duration_ms: f64,
    pub exit_code: u8,
}

pub struct Entry {
    pub command: String,
    pub cwd: Option<String>,
    /// Milliseconds since the Unix epoch.
    pub started_at: Option<i64>,
}

/// A leading space keeps a command out of history, as with `HIST_IGNORE_SPACE`.
pub fn storable(command: &str) -> bool {
    !command.starts_with(' ')
        && !command.trim().is_empty()
        && command.len() <= 8192
        && !command
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
}

/// Local executions, oldest first.
pub fn load(data: &DataDir) -> Result<Vec<Entry>, &'static str> {
    const UNREADABLE: &str = "Command history could not be read.";
    let Some(connection) = layout::open_read(data)? else {
        return Ok(Vec::new());
    };
    let mut statement = connection
        .prepare(
            "SELECT command, cwd, CAST(COALESCE(started_at, completed_at - duration_ms, completed_at) AS INTEGER) \
             FROM terminal_history WHERE host = '' \
             ORDER BY COALESCE(started_at, completed_at - duration_ms, completed_at, 0), id",
        )
        .map_err(|_| UNREADABLE)?;
    let rows = statement
        .query_map([], |row| {
            Ok(Entry {
                command: row.get(0)?,
                cwd: row.get(1)?,
                started_at: row.get(2)?,
            })
        })
        .map_err(|_| UNREADABLE)?;
    Ok(rows
        .filter_map(Result::ok)
        .filter(|entry| storable(&entry.command))
        .collect())
}

/// Remove every local execution of `command`, as RaKit's history list does.
pub fn forget(data: &DataDir, command: &str) -> Result<(), &'static str> {
    layout::open(data)?
        .execute(
            "DELETE FROM terminal_history WHERE command = ?1 AND host = ''",
            [command],
        )
        .map(|_| ())
        .map_err(|_| "Unable to remove the command from history.")
}

pub fn record(data: &DataDir, record: &Record) -> Result<(), &'static str> {
    const FAILED: &str = "Unable to save command history.";
    if !storable(&record.command) {
        return Ok(());
    }
    let cwd = record
        .cwd
        .as_deref()
        .filter(|cwd| cwd.len() <= 4096 && !cwd.chars().any(char::is_control));
    let mut connection = layout::open(data)?;
    let transaction = connection.transaction().map_err(|_| FAILED)?;
    transaction
        .execute(
            "INSERT INTO terminal_history(command, cwd, completed_at, duration_ms, exit_code, host, started_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, '', ?6)",
            params![
                record.command,
                cwd,
                record.completed_at.max(0),
                record.duration_ms.max(0.),
                record.exit_code,
                record.started_at.max(0),
            ],
        )
        .map_err(|_| FAILED)?;
    transaction
        .execute(
            "DELETE FROM terminal_history WHERE id <= COALESCE((SELECT id FROM terminal_history ORDER BY id DESC LIMIT 1 OFFSET ?1), 0)",
            [LIMIT as i64],
        )
        .map_err(|_| FAILED)?;
    transaction.commit().map_err(|_| FAILED)
}
