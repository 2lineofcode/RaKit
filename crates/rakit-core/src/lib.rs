pub mod agent;
pub mod database;
pub mod docker;
pub mod history;
pub mod i18n;
pub mod keybindings;
pub mod layout;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod notes;
pub mod process_wait;
pub mod projects;
pub mod risk;
pub mod saved;
pub mod settings;
pub mod ssh;
pub mod theme;

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};

mod backup;

static UNLOCKED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

#[derive(Clone)]
pub struct DataDir(PathBuf, bool);

impl DataDir {
    pub fn from_env() -> io::Result<Self> {
        let home = std::env::var_os("HOME").ok_or(io::ErrorKind::NotFound)?;
        Self::new(
            Path::new(&home),
            std::env::var_os("RAKIT_DATA_DIR").as_deref().map(Path::new),
        )
    }

    pub fn new(home: &Path, override_root: Option<&Path>) -> io::Result<Self> {
        if !home.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let documents = home.join("Documents");
        let legacy = documents.join("RaKit");
        let Some(root) = override_root else {
            return Ok(Self(legacy, false));
        };
        let physical_documents = resolve(&documents, std::slice::from_ref(&legacy))?;
        let forbidden = [legacy, physical_documents.join("RaKit")];
        resolve(root, &forbidden).map(|root| Self(root, true))
    }

    /// Read a small user-owned config file. Missing, oversized, or irregular files yield `None`.
    pub fn read_small(&self, name: &str, limit: u64) -> Option<String> {
        use std::{io::Read, os::unix::fs::OpenOptionsExt};
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(self.0.join(name))
            .ok()?;
        if !file.metadata().ok()?.is_file() {
            return None;
        }
        let mut text = String::new();
        file.take(limit + 1).read_to_string(&mut text).ok()?;
        (text.len() as u64 <= limit).then_some(text)
    }

    /// Whether features may write here: an isolated profile, or RaKit's own
    /// after [`DataDir::unlock_writes`] has backed it up.
    pub fn is_writable(&self) -> bool {
        self.1 || UNLOCKED.lock().is_ok_and(|roots| roots.contains(&self.0))
    }

    /// Allow writes to RaKit's own profile, keeping a copy of it as it was
    /// before this app first wrote to it (D24).
    pub fn unlock_writes(&self) -> Result<(), &'static str> {
        if !self.1 {
            backup::first_write(self)?;
            UNLOCKED
                .lock()
                .map_err(|_| "Unable to open the RaKit profile for writing.")?
                .push(self.0.clone());
        }
        Ok(())
    }

    /// Whether `RAKIT_DATA_DIR` selected a profile separate from RaKit's own.
    pub fn is_isolated(&self) -> bool {
        self.1
    }

    pub fn root(&self) -> &Path {
        &self.0
    }
}

// Inspect each link before following it so a denied directory is never opened.
fn resolve(path: &Path, forbidden: &[PathBuf]) -> io::Result<PathBuf> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Data path must be absolute.",
        ));
    }
    let parts = |p: &Path| -> VecDeque<OsString> {
        p.components()
            .map(|part| part.as_os_str().to_owned())
            .collect()
    };
    let mut pending = parts(path);
    let mut resolved = PathBuf::from("/");
    let mut links = 0;
    while let Some(part) = pending.pop_front() {
        match Path::new(&part).components().next() {
            Some(Component::RootDir) => resolved = PathBuf::from("/"),
            Some(Component::ParentDir) => {
                resolved.pop();
            }
            Some(Component::Normal(_)) => {
                resolved.push(part);
                if forbidden.iter().any(|root| {
                    resolved.starts_with(root)
                        || resolved.to_string_lossy().to_lowercase()
                            == root.to_string_lossy().to_lowercase()
                }) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "RaKit data is reserved.",
                    ));
                }
                match std::fs::read_link(&resolved) {
                    Ok(target) => {
                        links += 1;
                        if links > 40 {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidInput,
                                "Too many data directory links.",
                            ));
                        }
                        resolved.pop();
                        let mut target_parts = parts(&target);
                        target_parts.append(&mut pending);
                        pending = target_parts;
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            io::ErrorKind::InvalidInput | io::ErrorKind::NotFound
                        ) => {}
                    Err(error) => return Err(error),
                }
            }
            _ => {}
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn rejects_legacy_root_and_symlink_before_the_target_exists() {
        let home = tempfile::tempdir().unwrap();
        let protected = home.path().join("Documents/RaKit");
        assert_eq!(DataDir::new(home.path(), None).unwrap().root(), protected);
        let alias = home.path().join("alias");
        symlink(&protected, &alias).unwrap();
        for path in [
            protected.clone(),
            protected.join("child"),
            alias.join("child"),
            home.path().join("documents/rakit/child"),
        ] {
            assert_eq!(
                DataDir::new(home.path(), Some(&path)).err().unwrap().kind(),
                io::ErrorKind::PermissionDenied
            );
        }
        assert!(DataDir::new(home.path(), Some(&home.path().join("allowed"))).is_ok());
    }
}
