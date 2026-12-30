//! Read and update saved hosts in the profile database.

use super::{Credentials, Host, WRITE_FAILED, credentials::cleanup_password, identifier};
use crate::{DataDir, layout};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};

const READ_FAILED: &str = "The SSH host list could not be read.";

fn host_row(row: &Row<'_>) -> rusqlite::Result<Host> {
    Ok(Host {
        id: row.get(0)?,
        label: row.get(1)?,
        address: row.get(2)?,
        username: row.get(3)?,
        port: row.get(4)?,
        credential_ref: row.get(5)?,
    })
}

fn list(connection: &Connection) -> Result<Vec<Host>, &'static str> {
    let mut statement = connection
        .prepare("SELECT id, label, address, username, port, credential_ref FROM ssh_hosts ORDER BY sort_order, id")
        .map_err(|_| READ_FAILED)?;
    statement
        .query_map([], host_row)
        .map_err(|_| READ_FAILED)?
        .collect::<Result<_, _>>()
        .map_err(|_| READ_FAILED)
}

pub fn hosts(data: &DataDir) -> Result<Vec<Host>, &'static str> {
    layout::open_read(data)?
        .as_ref()
        .map_or_else(|| Ok(Vec::new()), list)
}

pub fn host(data: &DataDir, id: i64) -> Result<Host, &'static str> {
    read_host(&layout::open_read(data)?.ok_or("SSH host not found.")?, id)
}

fn read_host(connection: &Connection, id: i64) -> Result<Host, &'static str> {
    connection
        .query_row(
            "SELECT id, label, address, username, port, credential_ref FROM ssh_hosts WHERE id = ?1",
            [id],
            host_row,
        )
        .optional()
        .map_err(|_| READ_FAILED)?
        .ok_or("SSH host not found.")
}

fn change(
    data: &DataDir,
    write: impl FnOnce(&Connection) -> Result<(), &'static str>,
) -> Result<Vec<Host>, &'static str> {
    if !data.is_writable() {
        return Err("The RaKit profile is read-only until the port is validated.");
    }
    let mut connection = layout::open(data)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|_| WRITE_FAILED)?;
    write(&transaction)?;
    let hosts = list(&transaction)?;
    transaction.commit().map_err(|_| WRITE_FAILED)?;
    Ok(hosts)
}

fn insert_host(connection: &Connection, host: &Host) -> Result<(), &'static str> {
    let changed = connection
        .execute(
            "INSERT INTO ssh_hosts(label, address, username, port, credential_ref, sort_order)
                 SELECT ?1, ?2, ?3, ?4, ?5, COALESCE(MAX(sort_order), -1) + 1
                 FROM ssh_hosts HAVING COUNT(*) < 500",
            params![
                host.label,
                host.address,
                host.username,
                host.port,
                host.credential_ref
            ],
        )
        .map_err(|_| WRITE_FAILED)?;
    if changed == 0 {
        return Err("You can save up to 500 SSH hosts.");
    }
    Ok(())
}

/// Keep OpenSSH in charge of resolving aliases, including Match and ProxyJump.
pub fn import_aliases(data: &DataDir, aliases: &[String]) -> Result<Vec<Host>, &'static str> {
    change(data, |connection| {
        let mut seen: std::collections::HashSet<_> = list(connection)?
            .into_iter()
            .map(|host| host.address.to_ascii_lowercase())
            .collect();
        for alias in aliases {
            if !identifier(alias, 253) {
                return Err("Enter a hostname, IPv4 address, or SSH config alias.");
            }
            if seen.insert(alias.to_ascii_lowercase()) {
                insert_host(
                    connection,
                    &Host {
                        label: alias.chars().take(80).collect(),
                        address: alias.clone(),
                        ..Host::default()
                    },
                )?;
            }
        }
        Ok(())
    })
}

pub fn save(
    data: &DataDir,
    mut host: Host,
    password: &[u8],
    clear: bool,
    credentials: &dyn Credentials,
) -> Result<Vec<Host>, &'static str> {
    host.normalize_and_validate(password, clear)?;
    let mut previous = None;
    let mut provisioned = false;
    let result = change(data, |connection| {
        if host.id != 0 {
            previous = Some(read_host(connection, host.id)?);
        }
        host.update_reference(previous.as_ref(), clear, !password.is_empty())?;
        if host.id == 0 {
            insert_host(connection, &host)?;
        } else {
            connection
                .execute(
                    "UPDATE ssh_hosts SET label = ?1, address = ?2, username = ?3, port = ?4,
                     credential_ref = ?5 WHERE id = ?6",
                    params![
                        host.label,
                        host.address,
                        host.username,
                        host.port,
                        host.credential_ref,
                        host.id
                    ],
                )
                .map_err(|_| WRITE_FAILED)?;
        }
        if !password.is_empty() {
            host.store_password(data, credentials, password)?;
            provisioned = true;
        }
        Ok(())
    });
    if result.is_err() && provisioned {
        cleanup_password(data, &host, credentials);
    }
    if result.is_ok()
        && let Some(old) = previous
        && old.credential_ref != host.credential_ref
    {
        cleanup_password(data, &old, credentials);
    }
    result
}

pub fn remove(
    data: &DataDir,
    id: i64,
    credentials: &dyn Credentials,
) -> Result<Vec<Host>, &'static str> {
    let mut removed = None;
    let result = change(data, |connection| {
        let host = read_host(connection, id)?;
        if host.credential_ref.is_some()
            && !host.has_native_password()
            && !host.has_old_native_password()
        {
            return Err("Remove this host's legacy password in RaKit first.");
        }
        connection
            .execute("DELETE FROM ssh_hosts WHERE id = ?1", [id])
            .map_err(|error| match error {
                rusqlite::Error::SqliteFailure(code, _)
                    if code.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    "Remove this host's saved tunnels before removing the host."
                }
                _ => WRITE_FAILED,
            })?;
        removed = Some(host);
        Ok(())
    });
    if result.is_ok()
        && let Some(host) = removed
    {
        cleanup_password(data, &host, credentials);
    }
    result
}

pub fn move_host(data: &DataDir, id: i64, down: bool) -> Result<Vec<Host>, &'static str> {
    change(data, |connection| {
        let mut hosts = list(connection)?;
        let index = hosts
            .iter()
            .position(|host| host.id == id)
            .ok_or("SSH host not found.")?;
        let other = if down {
            index + 1
        } else {
            index.saturating_sub(1)
        };
        if other >= hosts.len() || index == other {
            return Ok(());
        }
        hosts.swap(index, other);
        write_order(connection, &hosts)
    })
}

/// Move host `id` to the position `target` holds now.
pub fn place_host(data: &DataDir, id: i64, target: i64) -> Result<Vec<Host>, &'static str> {
    change(data, |connection| {
        let mut hosts = list(connection)?;
        let position = |wanted| {
            hosts
                .iter()
                .position(|host| host.id == wanted)
                .ok_or("SSH host not found.")
        };
        let (from, to) = (position(id)?, position(target)?);
        let host = hosts.remove(from);
        hosts.insert(to, host);
        write_order(connection, &hosts)
    })
}

fn write_order(connection: &Connection, hosts: &[Host]) -> Result<(), &'static str> {
    let mut update = connection
        .prepare("UPDATE ssh_hosts SET sort_order = ?1 WHERE id = ?2")
        .map_err(|_| WRITE_FAILED)?;
    for (order, host) in hosts.iter().enumerate() {
        update
            .execute(params![order as i64, host.id])
            .map_err(|_| WRITE_FAILED)?;
    }
    Ok(())
}
