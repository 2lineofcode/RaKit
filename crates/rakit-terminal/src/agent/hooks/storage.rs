use super::{
    Agent, INVALID, MARK, MAX_CONFIG, WRITE,
    config::{Scope::Local, merge, owned},
};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

fn read(path: &Path) -> Result<Option<String>, &'static str> {
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(INVALID),
    };
    if !file.metadata().map_err(|_| INVALID)?.is_file() {
        return Err(INVALID);
    }
    let mut text = String::new();
    (&mut file)
        .take(MAX_CONFIG as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|_| INVALID)?;
    if text.len() > MAX_CONFIG {
        return Err(INVALID);
    }
    Ok(Some(text))
}

/// Write through a temporary file beside `path`, so readers never see a partial file.
fn replace(path: &Path, text: &str, mode: u32) -> Result<PathBuf, &'static str> {
    let temp = path.with_file_name(format!(".rakit-hooks-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.write_all(text.as_bytes())?;
        file.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        return Err(WRITE);
    }
    Ok(temp)
}

fn rename(temp: PathBuf, path: &Path) -> Result<(), &'static str> {
    fs::rename(&temp, path).map_err(|_| {
        let _ = fs::remove_file(temp);
        WRITE
    })
}

pub(super) fn edit(agent: Agent, path: &Path, install: bool) -> Result<(), &'static str> {
    // A linked dotfile is edited where it lives, so the link survives.
    let path = match fs::canonicalize(path) {
        Ok(path) => path,
        Err(_) if path.symlink_metadata().is_err() => path.to_path_buf(),
        Err(_) => return Err(INVALID),
    };
    let parent = path.parent().ok_or(WRITE)?;
    if !install && !path.exists() {
        return Ok(());
    }
    fs::create_dir_all(parent).map_err(|_| WRITE)?;
    let directory = File::open(parent).map_err(|_| WRITE)?;
    if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(WRITE);
    }
    let original = read(&path)?;
    let merged = match owned(agent, Local) {
        Some(wanted) => {
            let ours = original.as_ref().is_none_or(|text| text.contains(MARK));
            if !ours {
                return Err(INVALID);
            }
            if !install {
                return fs::remove_file(&path).map_err(|_| WRITE);
            }
            if original.as_ref() == Some(&wanted) {
                return Ok(());
            }
            wanted
        }
        None => match merge(
            agent,
            &path,
            original.as_deref().unwrap_or_default(),
            install.then_some(Local),
        )? {
            Some(merged) => merged,
            None => return Ok(()),
        },
    };
    let mode = fs::metadata(&path).map_or(0o600, |data| data.permissions().mode() & 0o777);
    if let Some(original) = original.as_ref().filter(|_| owned(agent, Local).is_none()) {
        let mut backup = path.clone().into_os_string();
        backup.push(".rakit-backup");
        let backup = PathBuf::from(backup);
        rename(replace(&backup, original, mode)?, &backup)?;
    }
    let temp = replace(&path, &merged, mode)?;
    if read(&path)? != original {
        let _ = fs::remove_file(temp);
        return Err("The hook configuration changed. Try again.");
    }
    rename(temp, &path)
}

pub(super) fn configured(agent: Agent, path: &Path) -> Result<bool, &'static str> {
    let Some(text) = read(path)? else {
        return Ok(false);
    };
    match owned(agent, Local) {
        Some(wanted) => Ok(text == wanted),
        None => Ok(merge(agent, path, &text, Some(Local))?.is_none()),
    }
}
