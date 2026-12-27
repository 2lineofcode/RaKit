//! Move file-backed credentials before the normal profile opens.

use rakit_core::DataDir;
use serde_json::{Map, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use zeroize::Zeroizing;

pub(crate) fn open(path: &Path, limit: u64) -> io::Result<fs::File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let info = file.metadata()?;
    if !info.is_file()
        || info.uid() != unsafe { libc::geteuid() }
        || info.mode() & 0o077 != 0
        || info.len() > limit
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

pub(crate) fn save_json(path: &Path, entries: &Map<String, Value>, limit: u64) -> io::Result<()> {
    let text = Zeroizing::new(serde_json::to_vec(entries)?);
    if text.len() as u64 > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(folder)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    file.write_all(&text)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

pub(crate) fn load_json(path: &Path, limit: u64) -> io::Result<Map<String, Value>> {
    let file = match open(path, limit) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(error),
    };
    let mut text = Zeroizing::new(Vec::new());
    file.take(limit + 1).read_to_end(&mut text)?;
    if text.len() as u64 > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(serde_json::from_slice(&text)?)
}

fn migrate_json(data: &DataDir, legacy: &Path, name: &str, limit: u64) -> io::Result<()> {
    let source = legacy.join(name);
    let mut remaining = load_json(&source, limit)?;
    let profile = format!("{:?}:", data.root());
    let mut moved = Map::new();
    remaining.retain(|account, value| {
        if account.starts_with(&profile) {
            moved.insert(account.clone(), value.take());
            false
        } else {
            true
        }
    });
    if moved.is_empty() {
        return Ok(());
    }
    let destination = data.root().join(name);
    // The destination is authoritative after the first copy, including deletions.
    match open(&destination, limit) {
        Ok(_) => {
            let current = load_json(&destination, limit)?;
            if moved
                .iter()
                .any(|(key, value)| current.get(key) != Some(value))
            {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            save_json(&destination, &moved, limit)?;
        }
        Err(error) => return Err(error),
    }
    if remaining.is_empty() {
        fs::remove_file(source)
    } else {
        save_json(&source, &remaining, limit)
    }
}

pub(crate) fn migrate(data: &DataDir) -> Result<(), &'static str> {
    if data.is_isolated() {
        return Ok(());
    }
    let home = std::env::var_os("HOME").ok_or("Unable to locate the previous credentials.")?;
    migrate_from(
        data,
        &Path::new(&home).join("Library/Application Support/RaKit Native"),
    )
}

fn migrate_from(data: &DataDir, legacy: &Path) -> Result<(), &'static str> {
    if let (Ok(source), Ok(destination)) = (legacy.canonicalize(), data.root().canonicalize())
        && source == destination
    {
        return Ok(());
    }
    let ai = migrate_json(data, legacy, "ai-keys.json", crate::ai_key::LIMIT);
    let database = migrate_json(
        data,
        legacy,
        "database-passwords.json",
        crate::database::passwords::LIMIT,
    );
    let ssh = crate::ssh_passwords::PasswordFiles::new(data).migrate(&legacy.join("ssh-passwords"));
    if ai.is_err() || database.is_err() || ssh.is_err() {
        return Err(
            "Some credentials could not be moved to the RaKit profile. Check folder permissions and reopen RaKit.",
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rakit_core::ssh::Credentials;
    use serde_json::json;

    #[test]
    fn migrates_credentials_and_keeps_other_profiles_in_the_old_store() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), None).unwrap();
        let legacy = home.path().join("old");
        let account = format!("{:?}:fixture", data.root());
        for name in ["ai-keys.json", "database-passwords.json"] {
            let entries = [
                (account.clone(), json!("fixture")),
                ("other".into(), json!("other")),
            ]
            .into_iter()
            .collect();
            save_json(&legacy.join(name), &entries, 4096).unwrap();
        }
        let ssh_id = "00000000000000000000000000000001";
        let old_ssh = legacy.join("ssh-passwords");
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&old_ssh).unwrap();
        let mut file = tempfile::NamedTempFile::new_in(&old_ssh).unwrap();
        file.write_all(b"fixture").unwrap();
        file.persist(old_ssh.join(ssh_id)).unwrap();

        migrate_from(&data, &legacy).unwrap();
        migrate_from(&data, &legacy).unwrap();
        for name in ["ai-keys.json", "database-passwords.json"] {
            let current = load_json(&data.root().join(name), 4096).unwrap();
            assert_eq!(current.get(&account), Some(&json!("fixture")));
            assert_eq!(current.len(), 1);
            let old = load_json(&legacy.join(name), 4096).unwrap();
            assert_eq!(old.get("other"), Some(&json!("other")));
            assert_eq!(old.len(), 1);
        }
        let password = crate::ssh_passwords::PasswordFiles::new(&data)
            .get(&format!("migration:{ssh_id}"))
            .unwrap()
            .unwrap();
        assert_eq!(password.as_slice(), b"fixture");
        assert!(!old_ssh.join(ssh_id).exists());
    }
}
