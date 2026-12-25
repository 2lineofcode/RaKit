//! Shared hostname validation and autocomplete history from RaKit's SQLite profile.

use rakit_core::{DataDir, layout};

pub fn validate_host(input: &str) -> Result<String, String> {
    let host = input.trim();
    if input.len() > 253 || host.is_empty() || !host.is_ascii() || host.contains(':') {
        return Err("Enter a hostname or IPv4 address (IPv6 is not supported yet).".into());
    }
    let name = host.strip_suffix('.').unwrap_or(host);
    if name.split('.').any(|label| {
        label.is_empty()
            || label.len() > 63
            || !label.as_bytes()[0].is_ascii_alphanumeric()
            || !label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    }) {
        return Err("Enter a hostname or IPv4 address without a URL, port, or options.".into());
    }
    Ok(host.into())
}

pub fn load(data: &DataDir) -> Result<Vec<String>, String> {
    let Some(database) = layout::open_read(data)? else {
        return Ok(Vec::new());
    };
    let read_error = |_| "Unable to read host history.".to_owned();
    let mut statement = database
        .prepare("SELECT address FROM host_history ORDER BY id DESC LIMIT 100")
        .map_err(read_error)?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(read_error)?;
    let hosts = rows
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(read_error)?;
    Ok(hosts
        .into_iter()
        .filter_map(|host| validate_host(&host).ok())
        .collect())
}

pub fn remember(data: &DataDir, host: &str) -> Result<(), String> {
    let address = validate_host(host)?;
    let mut database = layout::open(data)?;
    let save_error = |_| "Unable to save host to history.".to_owned();
    let transaction = database
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(save_error)?;
    transaction
        .execute("DELETE FROM host_history WHERE address = ?1", [&address])
        .map_err(save_error)?;
    transaction
        .execute("INSERT INTO host_history(address) VALUES (?1)", [&address])
        .map_err(save_error)?;
    transaction.execute("DELETE FROM host_history WHERE id NOT IN (SELECT id FROM host_history ORDER BY id DESC LIMIT 100)", [])
        .map_err(save_error)?;
    transaction.commit().map_err(save_error)
}

pub fn remove(data: &DataDir, host: &str) -> Result<(), String> {
    if !data.is_writable() {
        return Err("This profile is read-only.".into());
    }
    layout::open(data)?
        .execute("DELETE FROM host_history WHERE address = ?1", [host])
        .map(|_| ())
        .map_err(|_| "Unable to save host to history.".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_round_trips_through_legacy_schema() {
        let profile = tempfile::tempdir().unwrap();
        let data = DataDir::new(profile.path(), Some(&profile.path().join("profile"))).unwrap();
        assert!(load(&data).unwrap().is_empty());
        assert!(remember(&data, "-n").is_err());
        for index in 0..100 {
            remember(&data, &format!("host{index}.example")).unwrap();
        }
        remember(&data, "127.0.0.1").unwrap();
        remember(&data, "HOST1.example").unwrap();
        let hosts = load(&data).unwrap();
        assert_eq!(hosts.len(), 100);
        assert_eq!(&hosts[..2], ["HOST1.example", "127.0.0.1"]);
        assert!(!hosts.contains(&"host0.example".into()));
    }
}
