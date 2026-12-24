//! Read-only access to the RaKit SSH vault.

use crate::{DataDir, layout};

#[derive(Clone)]
pub struct Host {
    pub id: i64,
    pub label: String,
    pub address: String,
    pub username: String,
    pub port: Option<u16>,
}

pub fn hosts(data: &DataDir) -> Result<Vec<Host>, &'static str> {
    let Some(connection) = layout::open_read(data)? else {
        return Ok(Vec::new());
    };
    const FAILED: &str = "The SSH host list could not be read.";
    let mut statement = connection
        .prepare("SELECT id, label, address, username, port FROM ssh_hosts ORDER BY sort_order, id")
        .map_err(|_| FAILED)?;
    statement
        .query_map([], |row| {
            Ok(Host {
                id: row.get(0)?,
                label: row.get(1)?,
                address: row.get(2)?,
                username: row.get(3)?,
                port: row.get(4)?,
            })
        })
        .map_err(|_| FAILED)?
        .collect::<Result<_, _>>()
        .map_err(|_| FAILED)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
