//! Remembered server passwords in an owner-only file (D32).
//!
//! Plain text, outside the profile folder so it is not carried along when
//! `~/Documents` is synced. Every function reads or writes a file: call them
//! off the main thread.

use rakit_core::{DataDir, database::postgres};
use serde_json::{Map, Value};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use zeroize::Zeroizing;

const SAVE: &str = "Unable to save the database password.";
const LIMIT: u64 = 256 * 1024;

pub(super) type Password = Arc<Zeroizing<Vec<u8>>>;

/// Tests keep the file inside their own profile.
fn path(data: &DataDir) -> Option<PathBuf> {
    if cfg!(test) {
        return Some(data.root().join("database-passwords.json"));
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    Some(home.join("Library/Application Support/RaKit Native/database-passwords.json"))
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

fn load(path: &Path) -> Option<Map<String, Value>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Some(Map::new()),
        Err(_) => return None,
    };
    let mut text = Zeroizing::new(String::new());
    file.take(LIMIT + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= LIMIT)
        .then(|| serde_json::from_str(&text).ok())
        .flatten()
}

pub(super) fn get(data: &DataDir, profile: i64, target: &postgres::Target) -> Option<Password> {
    let account = account(data, profile, target)?;
    match load(&path(data)?)?.remove(&account)? {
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
    let path = path(data).ok_or(SAVE)?;
    let mut passwords = load(&path).ok_or(SAVE)?;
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
    let text = Zeroizing::new(serde_json::to_string(&passwords).map_err(|_| SAVE)?);
    if text.len() as u64 > LIMIT {
        return Err(SAVE);
    }
    let folder = path.parent().ok_or(SAVE)?;
    fs::create_dir_all(folder).map_err(|_| SAVE)?;
    if !cfg!(test) {
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).map_err(|_| SAVE)?;
    }
    // The temporary file is created owner-only.
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(|_| SAVE)?;
    file.write_all(text.as_bytes()).map_err(|_| SAVE)?;
    file.persist(path).map_err(|_| SAVE)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_is_owner_only_and_tied_to_its_target() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(&home.path().join("profile"))).unwrap();
        fs::create_dir_all(data.root()).unwrap();
        let mut target = postgres::Target {
            engine: Default::default(),
            mongo: None,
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
        let mode = fs::metadata(path(&data).unwrap())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        target.host = "elsewhere.test".into();
        assert!(get(&data, 1, &target).is_none());
        target.host = "db.test".into();
        set(&data, 1, None).unwrap();
        assert!(get(&data, 1, &target).is_none());
        assert_eq!(get(&data, 11, &target).unwrap().as_slice(), b"other");
    }
}
