//! Terminal tab layout in the RaKit `terminal_workspace` table (format version 1).

use crate::DataDir;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};

const APPLICATION_ID: u32 = 0x5261_4b74; // RaKt
const SCHEMA: &str = include_str!("../assets/001-initial-schema.sql");

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Workspace {
    pub tabs: Vec<Tab>,
    pub active_tab: Option<u32>,
    pub ssh_hosts: BTreeMap<u32, i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Tab {
    pub id: u32,
    pub layout: Node,
    pub active_pane: u32,
    pub name: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    pub color: Option<String>,
    #[serde(default)]
    pub zoomed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Node {
    Pane {
        id: u32,
    },
    Split {
        id: u32,
        axis: String,
        ratio: f64,
        first: Box<Node>,
        second: Box<Node>,
    },
}

impl Node {
    fn validate(&self, ids: &mut HashSet<u32>, panes: &mut Vec<u32>, depth: usize) -> bool {
        if depth > 3 {
            return false;
        }
        let id = match self {
            Self::Pane { id } | Self::Split { id, .. } => *id,
        };
        if id == 0 || id > u32::MAX - 32 || !ids.insert(id) {
            return false;
        }
        match self {
            Self::Pane { id } => {
                panes.push(*id);
                true
            }
            Self::Split {
                axis,
                ratio,
                first,
                second,
                ..
            } => {
                ["x", "y"].contains(&axis.as_str())
                    && (0.2..=0.8).contains(ratio)
                    && first.validate(ids, panes, depth + 1)
                    && second.validate(ids, panes, depth + 1)
            }
        }
    }
}

impl Workspace {
    pub fn validate(&self) -> Result<(), &'static str> {
        const INVALID: &str = "Invalid terminal workspace.";
        if self.tabs.len() > 16 || self.ssh_hosts.len() > 16 {
            return Err(INVALID);
        }
        let mut ids = HashSet::new();
        let mut tabs = HashSet::new();
        let mut all_panes = HashSet::new();
        let mut unpinned = false;
        for tab in &self.tabs {
            let mut panes = Vec::new();
            if tab.id == 0
                || tab.id > u32::MAX - 32
                || !tabs.insert(tab.id)
                || !tab.layout.validate(&mut ids, &mut panes, 0)
                || panes.len() > 4
                || !panes.contains(&tab.active_pane)
                || tab.name.as_ref().is_some_and(|name| {
                    name.chars().count() > 80 || name.chars().any(char::is_control)
                })
                || tab.color.as_ref().is_some_and(|color| {
                    !["blue", "purple", "pink", "orange", "green", "teal"].contains(&color.as_str())
                })
                || tab.pinned && unpinned
            {
                return Err(INVALID);
            }
            unpinned |= !tab.pinned;
            all_panes.extend(panes);
        }
        if all_panes.len() > 16
            || self.active_tab.is_some_and(|id| !tabs.contains(&id))
            || self.active_tab.is_none() != self.tabs.is_empty()
            || self
                .ssh_hosts
                .iter()
                .any(|(id, host)| !all_panes.contains(id) || *host <= 0)
        {
            return Err(INVALID);
        }
        Ok(())
    }
}

/// Open an existing database without the ability to change it.
pub(crate) fn open_read(data: &DataDir) -> Result<Option<Connection>, &'static str> {
    const UNAVAILABLE: &str = "The terminal layout database is unavailable.";
    let path = data.root().join("rakit.sqlite3");
    if !path.exists() {
        return Ok(None);
    }
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| UNAVAILABLE)?;
    connection
        .busy_timeout(Duration::from_millis(500))
        .map_err(|_| UNAVAILABLE)?;
    let pragma = |name: &str| -> Result<u32, &'static str> {
        connection
            .pragma_query_value(None, name, |row| row.get(0))
            .map_err(|_| UNAVAILABLE)
    };
    if pragma("user_version")? != 1 || pragma("application_id")? != APPLICATION_ID {
        return Err("The database schema does not match this version of RaKit.");
    }
    Ok(Some(connection))
}

/// Open the RaKit database, creating the baseline only when it does not exist yet.
/// Any other schema is left untouched.
pub(crate) fn open(data: &DataDir) -> Result<Connection, &'static str> {
    const UNAVAILABLE: &str = "The terminal layout database is unavailable.";
    std::fs::create_dir_all(data.root()).map_err(|_| UNAVAILABLE)?;
    let mut connection =
        Connection::open(data.root().join("rakit.sqlite3")).map_err(|_| UNAVAILABLE)?;
    connection
        .busy_timeout(Duration::from_millis(500))
        .map_err(|_| UNAVAILABLE)?;
    connection
        .pragma_update(None, "foreign_keys", true)
        .map_err(|_| UNAVAILABLE)?;
    let transaction = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| UNAVAILABLE)?;
    let pragma = |name: &str| -> Result<u32, &'static str> {
        transaction
            .pragma_query_value(None, name, |row| row.get(0))
            .map_err(|_| UNAVAILABLE)
    };
    let version = pragma("user_version")?;
    if version == 0 {
        let tables: u32 = transaction
            .query_row("SELECT COUNT(*) FROM sqlite_master", [], |row| row.get(0))
            .map_err(|_| UNAVAILABLE)?;
        if tables != 0 {
            return Err(UNAVAILABLE);
        }
        transaction
            .pragma_update(None, "application_id", APPLICATION_ID)
            .and_then(|_| transaction.execute_batch(SCHEMA))
            .and_then(|_| transaction.pragma_update(None, "user_version", 1))
            .and_then(|_| {
                transaction.execute("INSERT INTO ping_hosts (address) VALUES ('google.com')", [])
            })
            .map_err(|_| UNAVAILABLE)?;
    } else if version != 1 || pragma("application_id")? != APPLICATION_ID {
        return Err("The database schema does not match this version of RaKit.");
    }
    transaction.commit().map_err(|_| UNAVAILABLE)?;
    Ok(connection)
}

pub fn load(data: &DataDir) -> Result<Option<Workspace>, &'static str> {
    const INVALID: &str = "The saved terminal layout could not be read.";
    let Some(connection) = open_read(data)? else {
        return Ok(None);
    };
    let row: Option<(u32, String)> = connection
        .query_row(
            "SELECT version, data_json FROM terminal_workspace WHERE id=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|_| INVALID)?;
    let Some((version, text)) = row else {
        return Ok(None);
    };
    if version != 1 || text.len() > 16384 {
        return Err(INVALID);
    }
    let workspace: Workspace = serde_json::from_str(&text).map_err(|_| INVALID)?;
    workspace.validate()?;
    Ok(Some(workspace))
}

pub fn save(data: &DataDir, workspace: &Workspace) -> Result<(), &'static str> {
    const FAILED: &str = "Unable to save the terminal layout.";
    workspace.validate()?;
    let text = serde_json::to_string(workspace).map_err(|_| FAILED)?;
    if text.len() > 16384 {
        return Err(FAILED);
    }
    let changed = open(data)?
        .execute(
            "INSERT INTO terminal_workspace(id,version,data_json) VALUES(1,1,?1) ON CONFLICT(id) DO UPDATE SET data_json=excluded.data_json WHERE version=1",
            [text],
        )
        .map_err(|_| FAILED)?;
    if changed == 1 { Ok(()) } else { Err(FAILED) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_a_mixed_layout_from_legacy_rakit() {
        let profile = tempfile::tempdir().unwrap();
        let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
        let fixture = serde_json::json!({
            "tabs": [{
                "id": 1,
                "layout": {
                    "kind": "split", "id": 2, "axis": "x", "ratio": 0.5,
                    "first": {"kind": "pane", "id": 3},
                    "second": {"kind": "pane", "id": 4}
                },
                "activePane": 4, "name": "fixture", "pinned": true, "color": "blue", "zoomed": true
            }],
            "activeTab": 1,
            "sshHosts": {"4": 42}
        });
        let connection = open(&data).unwrap();
        connection
            .execute(
                "INSERT INTO terminal_workspace(id, version, data_json) VALUES (1, 1, ?1)",
                [fixture.to_string()],
            )
            .unwrap();
        let workspace = load(&data).unwrap().unwrap();
        assert_eq!(workspace.ssh_hosts, BTreeMap::from([(4, 42)]));
        save(&data, &workspace).unwrap();
        let written: String = connection
            .query_row(
                "SELECT data_json FROM terminal_workspace WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&written).unwrap(),
            fixture
        );
    }
}
