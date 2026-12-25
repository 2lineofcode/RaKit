//! Command history in the RaKit `terminal_history` table.

use crate::{DataDir, layout};
use rusqlite::params;

/// Newest executions kept in the database, shared with RaKit.
pub const LIMIT: usize = 10_000;

/// The field order matches the JSON key used by the legacy app.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct HistoryHost {
    pub shell: String,
    pub user: String,
    pub hostname: String,
}

impl HistoryHost {
    fn key(&self) -> Result<String, &'static str> {
        let valid = |text: &str| {
            !text.is_empty() && text.len() <= 256 && !text.chars().any(char::is_control)
        };
        if !matches!(self.shell.as_str(), "bash" | "zsh")
            || !valid(&self.user)
            || !valid(&self.hostname)
        {
            return Err("Invalid SSH history host.");
        }
        serde_json::to_string(self).map_err(|_| "Invalid SSH history host.")
    }
}

pub struct Record {
    pub host: Option<HistoryHost>,
    pub command: String,
    pub cwd: Option<String>,
    pub started_at: i64,
    pub completed_at: i64,
    pub duration_ms: f64,
    pub exit_code: u8,
}

#[derive(Clone, Default)]
pub struct Entry {
    pub command: String,
    pub cwd: Option<String>,
    /// Milliseconds since the Unix epoch.
    pub started_at: Option<i64>,
    pub exit_code: Option<i64>,
    pub duration_ms: Option<f64>,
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
    load_for(data, None)
}

pub fn load_for(data: &DataDir, host: Option<&HistoryHost>) -> Result<Vec<Entry>, &'static str> {
    let host = host.map(HistoryHost::key).transpose()?.unwrap_or_default();
    const UNREADABLE: &str = "Command history could not be read.";
    let Some(connection) = layout::open_read(data)? else {
        return Ok(Vec::new());
    };
    let mut statement = connection
        .prepare(
            "SELECT command, cwd, CAST(COALESCE(started_at, completed_at - duration_ms, completed_at) AS INTEGER), exit_code, duration_ms \
             FROM terminal_history WHERE host = ?1 \
             ORDER BY COALESCE(started_at, completed_at - duration_ms, completed_at, 0), id",
        )
        .map_err(|_| UNREADABLE)?;
    let rows = statement
        .query_map([host], |row| {
            Ok(Entry {
                command: row.get(0)?,
                cwd: row.get(1)?,
                started_at: row.get(2)?,
                exit_code: row.get(3)?,
                duration_ms: row.get(4)?,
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
    forget_for(data, command, None)
}

pub fn forget_for(
    data: &DataDir,
    command: &str,
    host: Option<&HistoryHost>,
) -> Result<(), &'static str> {
    let host = host.map(HistoryHost::key).transpose()?.unwrap_or_default();
    layout::open(data)?
        .execute(
            "DELETE FROM terminal_history WHERE command = ?1 AND host = ?2",
            params![command, host],
        )
        .map(|_| ())
        .map_err(|_| "Unable to remove the command from history.")
}

pub fn record(data: &DataDir, record: &Record) -> Result<(), &'static str> {
    let host = record
        .host
        .as_ref()
        .map(HistoryHost::key)
        .transpose()?
        .unwrap_or_default();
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
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                record.command,
                cwd,
                record.completed_at.max(0),
                record.duration_ms.max(0.),
                record.exit_code,
                host,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_legacy_host_key_and_keeps_other_scopes_on_delete() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        let host = HistoryHost {
            shell: "bash".into(),
            user: "ops".into(),
            hostname: "server.test".into(),
        };
        let record = Record {
            host: Some(host.clone()),
            command: "pwd".into(),
            cwd: Some("/remote".into()),
            started_at: 10,
            completed_at: 12,
            duration_ms: 2.,
            exit_code: 0,
        };
        let connection = layout::open(&data).unwrap();
        connection
            .execute(
                "INSERT INTO terminal_history(command, host) VALUES ('ls', ?1), ('pwd', '')",
                [r#"{"shell":"bash","user":"ops","hostname":"server.test"}"#],
            )
            .unwrap();
        assert_eq!(load_for(&data, Some(&host)).unwrap().len(), 1);
        self::record(&data, &record).unwrap();
        let entries = load_for(&data, Some(&host)).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].cwd.as_deref(), Some("/remote"));
        assert_eq!(entries[1].exit_code, Some(0));
        assert_eq!(entries[1].duration_ms, Some(2.));
        assert_eq!(entries[0].exit_code, None);
        assert_eq!(entries[0].duration_ms, None);
        forget_for(&data, "pwd", Some(&host)).unwrap();
        assert_eq!(load_for(&data, Some(&host)).unwrap()[0].command, "ls");
        assert_eq!(load(&data).unwrap()[0].command, "pwd");
    }
}
