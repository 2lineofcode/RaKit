//! Owner-only SSH password files. Call the credential methods off the main thread.

use rakit_core::{
    DataDir,
    ssh::{self, Credentials, Host},
};
use rakit_terminal::ssh::Target;
use std::{
    fs::{self, DirBuilder, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const READ: &str = "Unable to read the saved SSH password.";
const SAVE: &str = "Unable to save the SSH password file.";
const REMOVE: &str = "Unable to remove the SSH password file.";
const LIMIT: usize = 8192;

pub(crate) struct PasswordFiles(PathBuf);

impl PasswordFiles {
    pub(crate) fn new(data: &DataDir) -> Self {
        Self(data.root().join("ssh-passwords"))
    }

    pub(crate) fn migrate(&self, legacy: &Path) -> Result<(), &'static str> {
        let directory = match fs::symlink_metadata(legacy) {
            Ok(info) if info.is_dir() && private(&info) => {
                fs::read_dir(legacy).map_err(|_| READ)?
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            _ => return Err(READ),
        };
        let source = Self(legacy.to_owned());
        for entry in directory {
            let name = entry.map_err(|_| READ)?.file_name();
            let Some(id) = name.to_str() else { continue };
            if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                continue;
            }
            let account = format!("migration:{id}");
            let Some(value) = source.get(&account)? else {
                continue;
            };
            match self.get(&account)? {
                Some(current) if current.as_slice() == value.as_slice() => {}
                Some(_) => return Err(SAVE),
                None => self.set(&account, &value)?,
            }
            source.remove(&account)?;
        }
        Ok(())
    }

    fn path(&self, account: &str, create: bool) -> io::Result<PathBuf> {
        let invalid = || io::Error::from(io::ErrorKind::InvalidInput);
        let (_, id) = account.rsplit_once(':').ok_or_else(invalid)?;
        if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        let folder = &self.0;
        if create {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(folder)?;
        }
        let info = fs::symlink_metadata(folder)?;
        if !info.is_dir() || !private(&info) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(folder.join(id))
    }
}

fn private(info: &Metadata) -> bool {
    info.uid() == unsafe { libc::geteuid() } && info.mode() & 0o077 == 0
}

impl Credentials for PasswordFiles {
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, &'static str> {
        let file = self.path(account, false).and_then(|path| {
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(path)
        });
        let file = match file {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(READ),
        };
        let info = file.metadata().map_err(|_| READ)?;
        if !info.is_file() || !private(&info) || info.len() > LIMIT as u64 {
            return Err(READ);
        }
        let mut value = Zeroizing::new(Vec::new());
        file.take((LIMIT + 1) as u64)
            .read_to_end(&mut value)
            .map_err(|_| READ)?;
        if value.len() > LIMIT {
            return Err(READ);
        }
        Ok(Some(value))
    }

    fn set(&self, account: &str, value: &[u8]) -> Result<(), &'static str> {
        if value.len() > LIMIT {
            return Err(SAVE);
        }
        let path = self.path(account, true).map_err(|_| SAVE)?;
        let mut file =
            tempfile::NamedTempFile::new_in(path.parent().ok_or(SAVE)?).map_err(|_| SAVE)?;
        file.write_all(value).map_err(|_| SAVE)?;
        file.as_file().sync_all().map_err(|_| SAVE)?;
        file.persist_noclobber(path).map_err(|_| SAVE)?;
        Ok(())
    }

    fn remove(&self, account: &str) -> Result<(), &'static str> {
        match self.path(account, false).and_then(fs::remove_file) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(REMOVE),
        }
    }
}

pub(crate) fn target(host: &Host, data: &DataDir) -> io::Result<Target> {
    let target = Target::new(&host.address, &host.username, host.port)?;
    if !host.has_native_password() {
        return Ok(target);
    }
    let host = host.clone();
    let data = data.clone();
    let files = PasswordFiles::new(&data);
    Ok(target.with_password(move || host.password(&data, &files)))
}

/// For a typed `ssh` command: the password of the saved host it names.
pub(crate) fn typed(target: &ssh::Target, port: u16) -> Option<zeroize::Zeroizing<Vec<u8>>> {
    let data = DataDir::from_env().ok()?;
    let hosts = ssh::hosts(&data).ok()?;
    target
        .password_host(&hosts, port)?
        .password(&data, &PasswordFiles::new(&data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rakit_core::{layout, ssh};

    #[test]
    fn reentering_an_old_password_saves_an_owner_only_file() {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(root.path())).unwrap();
        let files = PasswordFiles::new(&data);
        let draft = Host {
            address: "server.test".into(),
            username: "ops".into(),
            ..Host::default()
        };
        let id = ssh::save(&data, draft, b"", false, &files).unwrap()[0].id;
        let old = "native-ssh-v1:00000000000000000000000000000001";
        layout::open(&data)
            .unwrap()
            .execute(
                "UPDATE ssh_hosts SET credential_ref = ?1 WHERE id = ?2",
                (old, id),
            )
            .unwrap();
        let host = ssh::host(&data, id).unwrap();
        assert!(host.has_old_native_password());
        assert!(host.password(&data, &files).is_none());
        assert!(!root.path().join("ssh-passwords").exists());

        let host = ssh::save(&data, host, b"fixture", false, &files)
            .unwrap()
            .remove(0);
        let path = files
            .path(host.credential_ref.as_deref().unwrap(), false)
            .unwrap();
        assert_eq!(host.password(&data, &files).unwrap().as_slice(), b"fixture");
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(
            fs::metadata(path.parent().unwrap()).unwrap().mode() & 0o777,
            0o700
        );
        ssh::remove(&data, id, &files).unwrap();
        assert!(!path.exists());
    }
}
