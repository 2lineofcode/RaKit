use super::Incident;
use rusqlite::{Connection, OpenFlags};
use std::{path::Path, time::Duration};

pub(super) struct Storage {
    connection: Connection,
}

impl Storage {
    pub(super) fn open(data: &rakit_core::DataDir, writable: bool) -> Result<Self, String> {
        let connection = if writable {
            rakit_core::layout::open(data)?
        } else {
            rakit_core::layout::open_read(data)?.ok_or("No saved Ping database.")?
        };
        Ok(Self { connection })
    }

    pub(super) fn open_with_timeout(path: &Path, timeout: Duration) -> Result<Self, String> {
        let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|error| error.to_string())?;
        connection
            .busy_timeout(timeout)
            .map_err(|error| error.to_string())?;
        connection
            .pragma_update(None, "foreign_keys", true)
            .map_err(|error| error.to_string())?;
        Ok(Self { connection })
    }
}

use rusqlite::params;

impl Storage {
    pub fn ping_resume_ids(&self) -> Result<Vec<i64>, String> {
        let mut query = self
            .connection
            .prepare("SELECT id FROM ping_hosts WHERE resume_on_startup=1 ORDER BY sort_order,id")
            .map_err(|e| e.to_string())?;
        let rows = query
            .query_map([], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn set_ping_resume(&self, id: Option<i64>, resume: bool) -> Result<(), String> {
        if id.is_some_and(|id| id <= 0) {
            return Err("Ping host not found.".into());
        }
        let changed = self
            .connection
            .execute(
                "UPDATE ping_hosts SET resume_on_startup=?1 WHERE (?2 IS NULL OR id=?2)",
                params![resume, id],
            )
            .map_err(|e| format!("Unable to save Ping start/stop state: {e}"))?;
        if id.is_some() && changed != 1 {
            return Err("Ping host not found.".into());
        }
        Ok(())
    }

    pub fn hosts(&self) -> Result<Vec<(i64, String, String)>, String> {
        let mut query = self
            .connection
            .prepare("SELECT id, address, alias FROM ping_hosts ORDER BY sort_order, id")
            .map_err(|e| e.to_string())?;
        let rows = query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn set_alias(&self, id: i64, input: &str) -> Result<String, String> {
        if input.len() > 320
            || input.chars().any(char::is_control)
            || input.trim().chars().count() > 80
        {
            return Err("Alias must be at most 80 characters without control characters.".into());
        }
        let alias = input.trim();
        let changed = self
            .connection
            .execute(
                "UPDATE ping_hosts SET alias=?1 WHERE id=?2",
                params![alias, id],
            )
            .map_err(|e| format!("Unable to save alias: {e}"))?;
        if changed != 1 {
            return Err("Ping host not found.".into());
        }
        Ok(alias.into())
    }

    pub fn reorder_ping_hosts(&mut self, ids: &[i64]) -> Result<(), String> {
        if ids.len() > 20 {
            return Err("Invalid Ping host order.".into());
        }
        let transaction = self.connection.transaction().map_err(|e| e.to_string())?;
        let saved = {
            let mut query = transaction
                .prepare("SELECT id FROM ping_hosts ORDER BY id")
                .map_err(|e| e.to_string())?;
            let rows = query
                .query_map([], |row| row.get::<_, i64>(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        if sorted != saved {
            return Err("Ping host list changed. Try reordering again.".into());
        }
        for (position, id) in ids.iter().enumerate() {
            transaction
                .execute(
                    "UPDATE ping_hosts SET sort_order=?1 WHERE id=?2",
                    params![position as i64, id],
                )
                .map_err(|e| format!("Unable to save Ping host order: {e}"))?;
        }
        transaction
            .commit()
            .map_err(|e| format!("Unable to save Ping host order: {e}"))
    }
}

impl Storage {
    pub(crate) fn begin_ping_incident(&mut self, host_id: i64, at: u64) -> Result<i64, String> {
        let at = i64::try_from(at).map_err(|_| "Invalid Ping history timestamp.")?;
        let tx = self
            .connection
            .transaction()
            .map_err(|_| "Unable to save Ping history.")?;
        tx.execute(
            "INSERT INTO ping_incidents(host_id,started_at,outcome) VALUES(?1,?2,'noReply')",
            params![host_id, at],
        )
        .map_err(|_| "Unable to save Ping history.")?;
        let id = tx.last_insert_rowid();
        tx.execute("DELETE FROM ping_incidents WHERE host_id=?1 AND id NOT IN (SELECT id FROM ping_incidents WHERE host_id=?1 ORDER BY id DESC LIMIT 100)", [host_id]).map_err(|_| "Unable to save Ping history.")?;
        tx.commit().map_err(|_| "Unable to save Ping history.")?;
        Ok(id)
    }
    pub(crate) fn end_ping_incident(
        &self,
        host_id: i64,
        id: i64,
        at: u64,
        duration_ms: u64,
        recovered: bool,
    ) -> Result<(), String> {
        let at = i64::try_from(at).map_err(|_| "Invalid Ping history timestamp.")?;
        let duration_ms =
            i64::try_from(duration_ms).map_err(|_| "Invalid Ping history duration.")?;
        // A cleared incident stays deleted, even when its still-running probe later recovers.
        self.connection.execute("UPDATE ping_incidents SET ended_at=?1,duration_ms=?2,outcome=?3 WHERE id=?4 AND host_id=?5 AND outcome='noReply'", params![at, duration_ms, if recovered { "recovered" } else { "interrupted" }, id, host_id]).map_err(|_| "Unable to save Ping history.")?;
        Ok(())
    }
    pub(crate) fn interrupt_ping_incidents(&self) -> Result<(), String> {
        // A previous launch cannot establish a recovery time or the unobserved duration.
        self.connection
            .execute(
                "UPDATE ping_incidents SET outcome='interrupted' WHERE outcome='noReply'",
                [],
            )
            .map_err(|_| "Unable to save Ping history.")?;
        Ok(())
    }
    pub(crate) fn ping_incidents(&self, host_id: i64) -> Result<Vec<Incident>, String> {
        let mut query = self.connection.prepare("SELECT id,started_at,ended_at,duration_ms,outcome FROM ping_incidents WHERE host_id=?1 ORDER BY id DESC LIMIT 100").map_err(|_| "Unable to load Ping history.")?;
        let rows = query
            .query_map([host_id], |row| {
                Ok(Incident {
                    id: row.get(0)?,
                    started_at: row.get(1)?,
                    ended_at: row.get(2)?,
                    duration_ms: row.get(3)?,
                    outcome: row.get(4)?,
                })
            })
            .map_err(|_| "Unable to load Ping history.")?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| "Unable to load Ping history.".into())
    }
    pub(crate) fn clear_ping_incidents(&self, host_id: i64) -> Result<(), String> {
        self.connection
            .execute("DELETE FROM ping_incidents WHERE host_id=?1", [host_id])
            .map_err(|_| "Unable to clear Ping history.")?;
        Ok(())
    }
}

impl Storage {
    pub fn add(&mut self, address: &str) -> Result<i64, String> {
        let transaction = self.connection.transaction().map_err(|e| e.to_string())?;
        transaction
            .execute(
                "INSERT INTO ping_hosts (address, sort_order) SELECT ?1, COALESCE(MAX(sort_order), -1) + 1 FROM ping_hosts",
                params![address],
            )
            .map_err(|e| format!("Unable to save the host: {e}"))?;
        let id = transaction.last_insert_rowid();
        remember(&transaction, address)?;
        transaction
            .commit()
            .map_err(|e| format!("Unable to save the host: {e}"))?;
        Ok(id)
    }

    pub fn remove(&self, id: i64) -> Result<(), String> {
        let removed = self
            .connection
            .execute("DELETE FROM ping_hosts WHERE id = ?1", params![id])
            .map_err(|e| format!("Unable to remove the saved host: {e}"))?;
        if removed != 1 {
            return Err("Saved host not found.".into());
        }
        Ok(())
    }
}

fn remember(connection: &Connection, address: &str) -> Result<(), String> {
    connection
        .execute("DELETE FROM host_history WHERE address = ?1", [address])
        .map_err(|e| e.to_string())?;
    connection
        .execute("INSERT INTO host_history(address) VALUES (?1)", [address])
        .map_err(|e| e.to_string())?;
    connection.execute("DELETE FROM host_history WHERE id NOT IN (SELECT id FROM host_history ORDER BY id DESC LIMIT 100)", []).map_err(|e| e.to_string())?;
    Ok(())
}
