//! Access to the RaKit SSH vault.

use crate::{DataDir, layout};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use std::os::unix::ffi::OsStrExt;
use zeroize::Zeroizing;

#[derive(Clone, Default)]
pub struct Host {
    pub id: i64,
    pub label: String,
    pub address: String,
    pub username: String,
    pub port: Option<u16>,
    pub credential_ref: Option<String>,
}

const READ_FAILED: &str = "The SSH host list could not be read.";
const WRITE_FAILED: &str = "Unable to save SSH hosts.";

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
    connection.query_row(
        "SELECT id, label, address, username, port, credential_ref FROM ssh_hosts WHERE id = ?1",
        [id],
        host_row,
    ).optional().map_err(|_| READ_FAILED)?.ok_or("SSH host not found.")
}

const NATIVE: &str = "native-ssh-file-v1:";
const OLD_NATIVE: &str = "native-ssh-v1:";

fn reference_with_prefix<'a>(reference: &'a str, prefix: &str) -> Option<&'a str> {
    let account = reference.strip_prefix(prefix)?;
    (account.len() == 32 && account.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some(reference)
}

pub trait Credentials {
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, &'static str>;
    fn set(&self, account: &str, value: &[u8]) -> Result<(), &'static str>;
    fn remove(&self, account: &str) -> Result<(), &'static str>;
}

impl Host {
    /// Whether the stored reference points to a password file.
    pub fn has_native_password(&self) -> bool {
        self.native_reference().is_some()
    }

    pub fn has_old_native_password(&self) -> bool {
        self.credential_ref
            .as_deref()
            .and_then(|reference| reference_with_prefix(reference, OLD_NATIVE))
            .is_some()
    }

    fn native_reference(&self) -> Option<&str> {
        reference_with_prefix(self.credential_ref.as_deref()?, NATIVE)
    }

    fn binding(&self, data: &DataDir) -> Vec<u8> {
        let mut binding = data.root().as_os_str().as_bytes().to_vec();
        let port = self.port.map(|port| port.to_string()).unwrap_or_default();
        for field in [
            self.address.as_str(),
            self.username.as_str(),
            &port,
            self.credential_ref.as_deref().unwrap_or_default(),
        ] {
            binding.push(0);
            binding.extend_from_slice(field.as_bytes());
        }
        binding.push(0);
        binding
    }

    pub fn password(
        &self,
        data: &DataDir,
        credentials: &dyn Credentials,
    ) -> Option<Zeroizing<Vec<u8>>> {
        let reference = self.native_reference()?;
        let value = credentials.get(reference).ok()??;
        let value = value.strip_prefix(&self.binding(data)[..])?;
        valid_password(value).then(|| Zeroizing::new(value.to_vec()))
    }
}

fn valid_password(value: &[u8]) -> bool {
    !value.is_empty()
        && value.len() <= 1023
        && !value.iter().any(|byte| matches!(byte, 0 | b'\r' | b'\n'))
}

// shortcut: a failed cleanup can leave an orphaned password file, add durable cleanup if files accumulate.
fn cleanup_password(data: &DataDir, host: &Host, credentials: &dyn Credentials) {
    if let Some(reference) = host.native_reference()
        && host.password(data, credentials).is_some()
    {
        let _ = credentials.remove(reference);
    }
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

pub fn save(
    data: &DataDir,
    mut host: Host,
    password: &[u8],
    clear: bool,
    credentials: &dyn Credentials,
) -> Result<Vec<Host>, &'static str> {
    let address = host.address.trim();
    let username = host.username.trim();
    let identifier = |value: &str, max: usize| {
        value.len() <= max
            && value
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    };
    if host.id < 0 || !identifier(address, 253) {
        return Err("Enter a hostname, IPv4 address, or SSH config alias.");
    }
    if !username.is_empty() && !identifier(username, 64) {
        return Err("Invalid SSH username.");
    }
    if host.port == Some(0) {
        return Err("SSH port must be between 1 and 65535.");
    }
    let label = host.label.trim();
    let default_label: String = address.chars().take(80).collect();
    let label = if label.is_empty() {
        &default_label
    } else {
        label
    };
    if label.chars().count() > 80 || label.chars().any(char::is_control) {
        return Err("Host name must be at most 80 characters without control characters.");
    }
    if !password.is_empty() {
        if clear || username.is_empty() {
            return Err("Enter a username and choose one password action.");
        }
        if !valid_password(password) {
            return Err("Password must be at most 1023 bytes without NUL or line breaks.");
        }
    }
    host.label = label.into();
    host.address = address.into();
    host.username = username.into();
    let mut previous = None;
    let mut provisioned = false;
    let result = change(data, |connection| {
        if host.id != 0 {
            previous = Some(read_host(connection, host.id)?);
        }
        host.credential_ref = previous.as_ref().and_then(|old| old.credential_ref.clone());
        if let Some(old) = &previous
            && old.credential_ref.is_some()
        {
            let endpoint_changed = old.address != host.address
                || old.username != host.username
                || old.port != host.port;
            if !old.has_native_password()
                && !old.has_old_native_password()
                && (endpoint_changed || clear || !password.is_empty())
            {
                return Err("Manage this host's legacy password in RaKit.");
            }
            if endpoint_changed && !clear && password.is_empty() {
                return Err("Re-enter or remove the saved password when changing the endpoint.");
            }
        }
        if clear {
            host.credential_ref = None;
        }
        if !password.is_empty() {
            host.credential_ref = Some(format!("{NATIVE}{}", uuid::Uuid::new_v4().simple()));
        }
        if host.id == 0 {
            let changed = connection.execute(
                "INSERT INTO ssh_hosts(label, address, username, port, credential_ref, sort_order)
                 SELECT ?1, ?2, ?3, ?4, ?5, COALESCE(MAX(sort_order), -1) + 1
                 FROM ssh_hosts HAVING COUNT(*) < 500",
                params![host.label, host.address, host.username, host.port, host.credential_ref],
            ).map_err(|_| WRITE_FAILED)?;
            if changed == 0 {
                return Err("You can save up to 500 SSH hosts.");
            }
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
        if !password.is_empty()
            && let Some(reference) = host.native_reference()
        {
            let mut value = Zeroizing::new(host.binding(data));
            value.extend_from_slice(password);
            credentials.set(reference, &value)?;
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
        let mut update = connection
            .prepare("UPDATE ssh_hosts SET sort_order = ?1 WHERE id = ?2")
            .map_err(|_| WRITE_FAILED)?;
        for (order, host) in hosts.iter().enumerate() {
            update
                .execute(params![order as i64, host.id])
                .map_err(|_| WRITE_FAILED)?;
        }
        Ok(())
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
        let mut update = connection
            .prepare("UPDATE ssh_hosts SET sort_order = ?1 WHERE id = ?2")
            .map_err(|_| WRITE_FAILED)?;
        for (order, host) in hosts.iter().enumerate() {
            update
                .execute(params![order as i64, host.id])
                .map_err(|_| WRITE_FAILED)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Memory {
        values: std::cell::RefCell<std::collections::HashMap<String, Zeroizing<Vec<u8>>>>,
        reject_writes: std::cell::Cell<bool>,
    }

    impl Credentials for Memory {
        fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, &'static str> {
            Ok(self.values.borrow().get(account).cloned())
        }

        fn set(&self, account: &str, value: &[u8]) -> Result<(), &'static str> {
            if self.reject_writes.get() {
                return Err("Fixture Keychain is unavailable.");
            }
            self.values
                .borrow_mut()
                .insert(account.into(), Zeroizing::new(value.to_vec()));
            Ok(())
        }

        fn remove(&self, account: &str) -> Result<(), &'static str> {
            self.values.borrow_mut().remove(account);
            Ok(())
        }
    }

    #[test]
    fn native_password_is_bound_to_profile_and_endpoint() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        let other = DataDir::new(home.path(), Some(&home.path().join("other"))).unwrap();
        let credentials = Memory::default();
        let host = Host {
            address: "jump.test".into(),
            username: "ops".into(),
            ..Host::default()
        };
        let mut host = save(&data, host, b"fixture", false, &credentials)
            .unwrap()
            .remove(0);
        assert_eq!(
            host.password(&data, &credentials).unwrap().as_slice(),
            b"fixture"
        );
        assert!(host.password(&other, &credentials).is_none());
        host.port = Some(2222);
        assert!(host.password(&data, &credentials).is_none());
        assert!(save(&data, host.clone(), b"", false, &credentials).is_err());
        credentials.reject_writes.set(true);
        assert!(save(&data, host.clone(), b"next", false, &credentials).is_err());
        let old = read_host(&layout::open(&data).unwrap(), host.id).unwrap();
        assert_eq!(old.port, None);
        assert_eq!(
            old.password(&data, &credentials).unwrap().as_slice(),
            b"fixture"
        );
        credentials.reject_writes.set(false);
        let host = save(&data, host, b"next", false, &credentials)
            .unwrap()
            .remove(0);
        assert_eq!(
            host.password(&data, &credentials).unwrap().as_slice(),
            b"next"
        );
        assert_eq!(credentials.values.borrow().len(), 1);
        remove(&data, host.id, &credentials).unwrap();
        assert!(credentials.values.borrow().is_empty());
    }

    #[test]
    fn failed_password_commit_preserves_old_item_and_cleans_up_new_item() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        let credentials = Memory::default();
        let draft = Host {
            address: "jump.test".into(),
            username: "ops".into(),
            ..Host::default()
        };
        let saved = save(&data, draft, b"before", false, &credentials)
            .unwrap()
            .remove(0);
        layout::open(&data)
            .unwrap()
            .execute_batch(
                "CREATE TABLE fixture_parent (id INTEGER PRIMARY KEY);
                 CREATE TABLE fixture_child (
                   id INTEGER REFERENCES fixture_parent(id) DEFERRABLE INITIALLY DEFERRED
                 );
                 CREATE TRIGGER fail_credential_commit AFTER UPDATE OF credential_ref ON ssh_hosts
                 BEGIN INSERT INTO fixture_child VALUES (1); END;",
            )
            .unwrap();

        assert!(save(&data, saved.clone(), b"after", false, &credentials).is_err());
        let reopened = host(&data, saved.id).unwrap();
        assert_eq!(reopened.credential_ref, saved.credential_ref);
        assert_eq!(
            reopened.password(&data, &credentials).unwrap().as_slice(),
            b"before"
        );
        assert_eq!(credentials.values.borrow().len(), 1);
    }

    #[test]
    fn host_order_is_atomic_and_edit_keeps_position() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        let credentials = Memory::default();
        let make = |address: &str| {
            save(
                &data,
                Host {
                    address: address.into(),
                    ..Host::default()
                },
                b"",
                false,
                &credentials,
            )
            .unwrap()
        };
        let first = make("one.test")[0].id;
        let second = make("two.test")[1].id;
        let connection = layout::open(&data).unwrap();
        connection
            .execute_batch(&format!(
                "CREATE TRIGGER fail_host_order BEFORE UPDATE OF sort_order ON ssh_hosts
                 WHEN NEW.id = {first} BEGIN SELECT RAISE(ABORT, 'fixture'); END;"
            ))
            .unwrap();
        assert!(place_host(&data, second, first).is_err());
        assert_eq!(
            hosts(&data)
                .unwrap()
                .iter()
                .map(|host| host.id)
                .collect::<Vec<_>>(),
            [first, second]
        );

        connection
            .execute_batch("DROP TRIGGER fail_host_order")
            .unwrap();
        let mut moved = place_host(&data, second, first).unwrap().remove(0);
        assert_eq!(moved.id, second);
        moved.label = "Renamed".into();
        assert_eq!(
            save(&data, moved, b"", false, &credentials).unwrap()[0].id,
            second
        );
        assert_eq!(make("three.test")[2].address, "three.test");
    }

    #[test]
    fn reads_existing_hosts_in_saved_order() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        assert!(hosts(&data).unwrap().is_empty());
        let storage = layout::open(&data).unwrap();
        storage
            .execute_batch(
                "INSERT INTO ssh_hosts (label, address, username, port, credential_ref, sort_order)
                 VALUES ('First insert', 'example.test', '', NULL, NULL, 2),
                        ('First shown', 'jump.test', 'ops', 2222, 'fixture-ref', 1)",
            )
            .unwrap();
        let list = hosts(&data).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].label, "First shown");
        assert_eq!(list[0].port, Some(2222));
        assert_eq!(list[1].port, None);
    }
    #[test]
    fn vault_updates_order_without_rewriting_legacy_credentials() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        let mut profile = Host {
            id: 0,
            label: String::new(),
            address: "one.test".into(),
            username: "ops".into(),
            port: None,
            credential_ref: None,
        };
        let credentials = Memory::default();
        let first = save(&data, profile.clone(), b"", false, &credentials)
            .unwrap()
            .remove(0);
        profile.address = "two.test".into();
        let second = save(&data, profile, b"", false, &credentials)
            .unwrap()
            .remove(1);
        assert_eq!(move_host(&data, second.id, false).unwrap()[0].id, second.id);

        let storage = layout::open(&data).unwrap();
        storage
            .execute(
                "UPDATE ssh_hosts SET credential_ref = 'legacy' WHERE id = ?1",
                [second.id],
            )
            .unwrap();
        let mut profile = host(&data, second.id).unwrap();
        profile.address = "different.test".into();
        assert!(save(&data, profile, b"", false, &credentials).is_err());
        assert!(remove(&data, second.id, &credentials).is_err());
        assert_eq!(
            remove(&data, first.id, &credentials).unwrap()[0].address,
            "two.test"
        );
    }
}
