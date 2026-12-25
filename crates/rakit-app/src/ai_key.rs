//! Server-scoped Terminal AI API keys in an owner-only file (D23).
//!
//! The file is plain text and lives outside the profile folder, so it is not
//! carried along when `~/Documents` is synced.

use rakit_core::DataDir;
use serde_json::{Map, Value};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Mutex,
};
use zeroize::Zeroizing;

const READ: &str = "Unable to read the saved AI API key.";
const SAVE: &str = "Unable to save the AI API key.";
const LIMIT: u64 = 64 * 1024;

fn path() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    Some(home.join("Library/Application Support/RaKit Native/ai-keys.json"))
}

/// Keys are kept apart by profile and by server.
fn account(url: &str) -> Result<String, &'static str> {
    let data = DataDir::from_env().map_err(|_| "The Terminal AI profile is unavailable.")?;
    Ok(format!("{:?}:{url}", data.root()))
}

fn valid(key: &str) -> bool {
    !key.is_empty() && key.len() <= 4096 && key.bytes().all(|byte| byte.is_ascii_graphic())
}

fn load(path: &Path) -> Result<Map<String, Value>, &'static str> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Map::new()),
        Err(_) => return Err(READ),
    };
    let mut text = Zeroizing::new(String::new());
    file.take(LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(|_| READ)?;
    if text.len() as u64 > LIMIT {
        return Err(READ);
    }
    serde_json::from_str(&text).map_err(|_| READ)
}

fn read(path: &Path, account: &str) -> Result<Option<Zeroizing<String>>, &'static str> {
    match load(path)?.remove(account) {
        None => Ok(None),
        Some(Value::String(key)) if valid(&key) => Ok(Some(Zeroizing::new(key))),
        Some(_) => Err(READ),
    }
}

/// Replace the file as a whole; the temporary file is created owner-only.
fn write(path: &Path, account: &str, key: Option<&str>) -> Result<(), &'static str> {
    let mut keys = load(path).map_err(|_| SAVE)?;
    match key {
        Some(key) if valid(key) => keys.insert(account.into(), key.into()),
        Some(_) => return Err("Invalid AI API key."),
        None => keys.remove(account),
    };
    let text = Zeroizing::new(serde_json::to_string(&keys).map_err(|_| SAVE)?);
    if text.len() as u64 > LIMIT {
        return Err(SAVE);
    }
    let folder = path.parent().ok_or(SAVE)?;
    fs::create_dir_all(folder).map_err(|_| SAVE)?;
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).map_err(|_| SAVE)?;
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(|_| SAVE)?;
    file.write_all(text.as_bytes()).map_err(|_| SAVE)?;
    file.persist(path).map_err(|_| SAVE)?;
    Ok(())
}

pub(crate) fn get(url: &str) -> Result<Option<Zeroizing<String>>, &'static str> {
    read(&path().ok_or(READ)?, &account(url)?)
}

pub(crate) fn update(url: &str, key: Option<&str>) -> Result<(), &'static str> {
    static WRITE: Mutex<()> = Mutex::new(());
    let _write = WRITE
        .try_lock()
        .map_err(|_| "An AI API key update is already in progress.")?;
    write(&path().ok_or(SAVE)?, &account(url)?, key)
}

#[cfg(test)]
mod tests {
    use super::*;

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
