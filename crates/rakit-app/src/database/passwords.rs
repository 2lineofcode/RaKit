//! Remembered server passwords in an owner-only file (D32).
//!
//! Call these functions off the main thread.

use crate::credential_files::{load_json, save_json};
use rakit_core::{DataDir, database::postgres};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use zeroize::Zeroizing;

const SAVE: &str = "Unable to save the database password.";
pub(crate) const LIMIT: u64 = 256 * 1024;

pub(super) type Password = Arc<Zeroizing<Vec<u8>>>;

fn path(data: &DataDir) -> PathBuf {
    data.root().join("database-passwords.json")
}

/// Every entry of one profile starts with this.
fn owner(data: &DataDir, profile: i64) -> String {
    format!("{:?}:{profile}:", data.root())
}

/// A password belongs to the target it was accepted by.
fn account(data: &DataDir, profile: i64, target: &postgres::Target) -> Option<String> {
    let target_text = serde_json::to_string(target).ok()?;
    let kind = target.engine.kind();
    Some(format!("{}{kind}:{target_text}", owner(data, profile)))
}

pub(super) fn get(data: &DataDir, profile: i64, target: &postgres::Target) -> Option<Password> {
    let account = account(data, profile, target)?;
    match load_json(&path(data), LIMIT).ok()?.remove(&account)? {
        Value::String(password) if postgres::valid_password(&password) => {
            Some(Arc::new(Zeroizing::new(password.into_bytes())))
        }
        _ => None,
    }
}

/// Keep `entry` as the only password of the profile, or keep none.
pub(super) fn set(
    data: &DataDir,
    profile: i64,
    entry: Option<(&postgres::Target, &[u8])>,
) -> Result<(), &'static str> {
    static WRITE: Mutex<()> = Mutex::new(());
    let _write = WRITE.lock().map_err(|_| SAVE)?;
    if !data.is_writable() {
        return Err(SAVE);
    }
    let path = path(data);
    let mut passwords = load_json(&path, LIMIT).map_err(|_| SAVE)?;
    let before = passwords.len();
    let owner = owner(data, profile);
    passwords.retain(|account, _| !account.starts_with(&owner));
    let removed = before != passwords.len();
    match entry {
        Some((target, password)) => {
            let password = std::str::from_utf8(password).map_err(|_| SAVE)?;
            passwords.insert(account(data, profile, target).ok_or(SAVE)?, password.into());
        }
        None if !removed => return Ok(()),
        None => {}
    }
    save_json(&path, &passwords, LIMIT).map_err(|_| SAVE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn a_password_is_owner_only_and_tied_to_its_target() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        fs::create_dir_all(data.root()).unwrap();
        let mut target = postgres::Target {
            engine: Default::default(),
            host: "db.test".into(),
            port: 5432,
            database: "shop".into(),
            username: "app".into(),
            tls: true,
            ca_pem: None,
        };
        assert!(get(&data, 1, &target).is_none());
        set(&data, 1, Some((&target, b"one two"))).unwrap();
        set(&data, 11, Some((&target, b"other"))).unwrap();
        assert_eq!(get(&data, 1, &target).unwrap().as_slice(), b"one two");
        let mode = fs::metadata(path(&data)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        target.host = "elsewhere.test".into();
        assert!(get(&data, 1, &target).is_none());
        target.host = "db.test".into();
        set(&data, 1, None).unwrap();
        assert!(get(&data, 1, &target).is_none());
        assert_eq!(get(&data, 11, &target).unwrap().as_slice(), b"other");
    }
}
