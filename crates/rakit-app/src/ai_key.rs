//! Server-scoped Terminal AI API keys in an owner-only file (D23).

use crate::credential_files::{load_json, save_json};
use rakit_core::DataDir;
use serde_json::Value;
use std::{path::Path, sync::Mutex};
use zeroize::Zeroizing;

const READ: &str = "Unable to read the saved AI API key.";
const SAVE: &str = "Unable to save the AI API key.";
pub(crate) const LIMIT: u64 = 64 * 1024;

fn account(data: &DataDir, url: &str) -> String {
    format!("{:?}:{url}", data.root())
}

fn valid(key: &str) -> bool {
    !key.is_empty() && key.len() <= 4096 && key.bytes().all(|byte| byte.is_ascii_graphic())
}

fn read(path: &Path, account: &str) -> Result<Option<Zeroizing<String>>, &'static str> {
    match load_json(path, LIMIT).map_err(|_| READ)?.remove(account) {
        None => Ok(None),
        Some(Value::String(key)) if valid(&key) => Ok(Some(Zeroizing::new(key))),
        Some(_) => Err(READ),
    }
}

/// Replace the file as a whole; the temporary file is created owner-only.
fn write(path: &Path, account: &str, key: Option<&str>) -> Result<(), &'static str> {
    let mut keys = load_json(path, LIMIT).map_err(|_| SAVE)?;
    match key {
        Some(key) if valid(key) => keys.insert(account.into(), key.into()),
        Some(_) => return Err("Invalid AI API key."),
        None => keys.remove(account),
    };
    save_json(path, &keys, LIMIT).map_err(|_| SAVE)
}

pub(crate) fn get(url: &str) -> Result<Option<Zeroizing<String>>, &'static str> {
    let data = DataDir::from_env().map_err(|_| READ)?;
    read(&data.root().join("ai-keys.json"), &account(&data, url))
}

pub(crate) fn update(url: &str, key: Option<&str>) -> Result<(), &'static str> {
    static WRITE: Mutex<()> = Mutex::new(());
    let _write = WRITE
        .try_lock()
        .map_err(|_| "An AI API key update is already in progress.")?;
    let data = DataDir::from_env().map_err(|_| SAVE)?;
    if !data.is_writable() {
        return Err(SAVE);
    }
    write(&data.root().join("ai-keys.json"), &account(&data, url), key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn keys_are_owner_only_and_apart_by_account() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("keys/ai-keys.json");
        assert!(read(&path, "a").unwrap().is_none());
        write(&path, "a", Some("one")).unwrap();
        write(&path, "b", Some("two")).unwrap();
        assert_eq!(read(&path, "a").unwrap().unwrap().as_str(), "one");
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        write(&path, "a", None).unwrap();
        assert!(read(&path, "a").unwrap().is_none());
        assert_eq!(read(&path, "b").unwrap().unwrap().as_str(), "two");
        assert!(write(&path, "a", Some("with space")).is_err());
    }
}
