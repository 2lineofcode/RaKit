//! `ssh_tunnels` rows, ported from RaKit src-tauri/src/core/storage/tunnels.rs.

use super::Tunnel;
use rakit_core::{DataDir, layout};
use rusqlite::{Connection, TransactionBehavior, params};

const LOAD_FAILED: &str = "Unable to load SSH tunnels.";
const SAVE_FAILED: &str = "Unable to save SSH tunnel.";
const ORDER_FAILED: &str = "Unable to save SSH tunnel order.";

fn list_in(connection: &Connection) -> Result<Vec<Tunnel>, &'static str> {
    let mut query = connection
        .prepare("SELECT id,host_id,label,local_port,remote_host,remote_port FROM ssh_tunnels ORDER BY sort_order,id")
        .map_err(|_| LOAD_FAILED)?;
    query
        .query_map([], |row| {
            Ok(Tunnel {
                id: row.get(0)?,
                host_id: row.get(1)?,
                label: row.get(2)?,
                local_port: row.get(3)?,
                remote_host: row.get(4)?,
                remote_port: row.get(5)?,
            })
        })
        .map_err(|_| LOAD_FAILED)?
        .collect::<Result<_, _>>()
        .map_err(|_| LOAD_FAILED)
}

pub(super) fn list(data: &DataDir) -> Result<Vec<Tunnel>, &'static str> {
    layout::open_read(data)?
        .as_ref()
        .map_or_else(|| Ok(Vec::new()), list_in)
}

pub(super) fn get(data: &DataDir, id: i64) -> Result<Tunnel, &'static str> {
    list(data)?
        .into_iter()
        .find(|tunnel| tunnel.id == id && id > 0)
        .ok_or("SSH tunnel not found.")
}

fn writable(data: &DataDir) -> Result<Connection, &'static str> {
    if !data.is_writable() {
        return Err("The RaKit profile is read-only until the port is validated.");
    }
    layout::open(data)
}

pub(super) fn save(data: &DataDir, tunnel: Tunnel) -> Result<Tunnel, &'static str> {
    let mut tunnel = tunnel.validate()?;
    let mut connection = writable(data)?;
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| SAVE_FAILED)?;
    let host_exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM ssh_hosts WHERE id=?1)",
            [tunnel.host_id],
            |row| row.get(0),
        )
        .map_err(|_| SAVE_FAILED)?;
    if !host_exists {
        return Err("SSH host not found.");
    }
    if tunnel.id == 0 {
        let count: i64 = tx
            .query_row("SELECT COUNT(*) FROM ssh_tunnels", [], |row| row.get(0))
            .map_err(|_| SAVE_FAILED)?;
        if count >= 100 {
            return Err("You can save up to 100 SSH tunnels.");
        }
        tx.execute(
            "INSERT INTO ssh_tunnels(host_id,label,local_port,remote_host,remote_port,sort_order)
             SELECT ?1,?2,?3,?4,?5,COALESCE(MAX(sort_order),-1)+1 FROM ssh_tunnels",
            params![
                tunnel.host_id,
                tunnel.label,
                tunnel.local_port,
                tunnel.remote_host,
                tunnel.remote_port
            ],
        )
        .map_err(|_| SAVE_FAILED)?;
        tunnel.id = tx.last_insert_rowid();
    } else if tx
        .execute(
            "UPDATE ssh_tunnels SET host_id=?1,label=?2,local_port=?3,remote_host=?4,remote_port=?5 WHERE id=?6",
            params![
                tunnel.host_id,
                tunnel.label,
                tunnel.local_port,
                tunnel.remote_host,
                tunnel.remote_port,
                tunnel.id
            ],
        )
        .map_err(|_| SAVE_FAILED)?
        != 1
    {
        return Err("SSH tunnel not found.");
    }
    tx.commit().map_err(|_| SAVE_FAILED)?;
    Ok(tunnel)
}

pub(super) fn remove(data: &DataDir, id: i64) -> Result<(), &'static str> {
    if writable(data)?
        .execute("DELETE FROM ssh_tunnels WHERE id=?1", [id])
        .map_err(|_| "Unable to remove SSH tunnel.")?
        != 1
    {
        return Err("SSH tunnel not found.");
    }
    Ok(())
}

pub(super) fn reorder(data: &DataDir, ids: &[i64]) -> Result<(), &'static str> {
    if ids.len() > 100 {
        return Err("Invalid SSH tunnel order.");
    }
    let mut connection = writable(data)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| ORDER_FAILED)?;
    let mut saved: Vec<i64> = list_in(&transaction)?.iter().map(|row| row.id).collect();
    saved.sort_unstable();
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    if sorted != saved {
        return Err("SSH tunnel list changed. Try reordering again.");
    }
    for (position, id) in ids.iter().enumerate() {
        transaction
            .execute(
                "UPDATE ssh_tunnels SET sort_order=?1 WHERE id=?2",
                params![position as i64, id],
            )
            .map_err(|_| ORDER_FAILED)?;
    }
    transaction.commit().map_err(|_| ORDER_FAILED)
}

#[cfg(test)]
#[path = "storage_tests.rs"]
mod tests;
