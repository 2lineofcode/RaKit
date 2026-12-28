// Ported from RaKit `src-tauri/src/notes/files/io.rs` (3cab6227).
use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path},
};

pub(super) const IO_ERROR: &str = "Unable to access the Notes folder.";
pub(super) const CONFLICT: &str =
    "This note changed on disk. Copy your draft before reloading notes.";
fn name(value: &Path) -> Result<CString, String> {
    use std::os::unix::ffi::OsStrExt;
    CString::new(value.as_os_str().as_bytes()).map_err(|_| IO_ERROR.into())
}
pub(super) fn root(path: &Path) -> Result<File, String> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(|_| IO_ERROR.into())
}
pub(super) fn open(dir: &File, path: &Path, flags: i32) -> Result<File, String> {
    let path = name(path)?;
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            path.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            0o600,
        )
    };
    if fd < 0 {
        return Err(IO_ERROR.into());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}
pub(super) fn directory(root: &File, path: &Path) -> Result<File, String> {
    let mut dir = open(root, Path::new("."), libc::O_RDONLY | libc::O_DIRECTORY)?;
    for component in path.components() {
        let Component::Normal(part) = component else {
            return Err(IO_ERROR.into());
        };
        dir = open(&dir, Path::new(part), libc::O_RDONLY | libc::O_DIRECTORY)?;
    }
    Ok(dir)
}
pub(super) fn parent(root: &File, path: &Path) -> Result<(File, std::path::PathBuf), String> {
    Ok((
        directory(root, path.parent().ok_or(IO_ERROR)?)?,
        path.file_name().ok_or(IO_ERROR)?.into(),
    ))
}
pub(super) fn mkdir(dir: &File, path: &Path) -> Result<(), String> {
    let path = name(path)?;
    if unsafe { libc::mkdirat(dir.as_raw_fd(), path.as_ptr(), 0o700) } != 0 {
        return Err(IO_ERROR.into());
    }
    Ok(())
}
pub(super) fn same_entry(from: &File, source: &Path, to: &File, target: &Path) -> bool {
    let metadata = |dir: &File, path: &Path| {
        open(dir, path, libc::O_RDONLY).and_then(|f| f.metadata().map_err(|_| IO_ERROR.into()))
    };
    match (metadata(from, source), metadata(to, target)) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}
pub(super) fn rename(
    from: &File,
    source: &Path,
    to: &File,
    target: &Path,
    exclusive: bool,
) -> Result<(), String> {
    // Case-only renames on APFS address the same entry, so there is no separate destination to overwrite.
    let exclusive = exclusive && !same_entry(from, source, to, target);
    let source = name(source)?;
    let target = name(target)?;
    let result = unsafe {
        renameatx_np(
            from.as_raw_fd(),
            source.as_ptr(),
            to.as_raw_fd(),
            target.as_ptr(),
            if exclusive { RENAME_EXCL } else { 0 },
        )
    };
    if result != 0 {
        return Err("Unable to move or rename Notes files. Check names and permissions.".into());
    }
    Ok(())
}
pub(super) fn unlink(dir: &File, path: &Path) {
    if let Ok(path) = name(path) {
        unsafe {
            libc::unlinkat(dir.as_raw_fd(), path.as_ptr(), 0);
        }
    }
}
pub(super) fn mode(dir: &File, path: &Path) -> Result<libc::mode_t, String> {
    let path = name(path)?;
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            path.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(IO_ERROR.into());
    }
    Ok(unsafe { stat.assume_init() }.st_mode & libc::S_IFMT)
}
pub(super) fn exists(dir: &File, path: &Path) -> Result<bool, String> {
    let path = name(path)?;
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            path.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } == 0
    {
        return Ok(true);
    }
    if std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT) {
        Ok(false)
    } else {
        Err(IO_ERROR.into())
    }
}
pub(super) fn validate_document_metadata(meta: &std::fs::Metadata) -> Result<(), String> {
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > 65536 {
        return Err("Notes files must be UTF-8 Markdown up to 64 KiB, without hard links.".into());
    }
    Ok(())
}

pub(super) fn read(dir: &File, path: &Path) -> Result<(String, String, std::fs::Metadata), String> {
    use std::hash::{Hash, Hasher};
    let mut file = open(dir, path, libc::O_RDONLY)?;
    let meta = file.metadata().map_err(|_| IO_ERROR)?;
    validate_document_metadata(&meta)?;
    let mut body = String::new();
    (&mut file)
        .take(65537)
        .read_to_string(&mut body)
        .map_err(|_| "Notes files must be valid UTF-8.")?;
    if body.len() > 65536 || body.contains('\0') {
        return Err("Notes support up to 64 KiB of Markdown each, without null characters.".into());
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (
        meta.dev(),
        meta.ino(),
        meta.mtime(),
        meta.mtime_nsec(),
        &body,
    )
        .hash(&mut hash);
    Ok((body, format!("{:016x}", hash.finish()), meta))
}
pub(super) fn create(dir: &File, path: &Path, body: &str) -> Result<(), String> {
    let mut file = open(dir, path, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)?;
    if file
        .write_all(body.as_bytes())
        .and_then(|_| file.sync_all())
        .is_err()
    {
        unlink(dir, path);
        return Err(IO_ERROR.into());
    }
    Ok(())
}
pub(super) fn write(dir: &File, path: &Path, body: &str, revision: &str) -> Result<(), String> {
    let temp = std::path::PathBuf::from(format!(".rakit-write-{}", uuid::Uuid::new_v4()));
    create(dir, &temp, body)?;
    let result = (|| {
        if read(dir, path)?.1 != revision {
            return Err(CONFLICT.into());
        }
        // shortcut: external editors do not share our lock; recheck immediately before atomic rename.
        rename(dir, &temp, dir, path, false)
    })();
    unlink(dir, &temp);
    result
}
pub(super) fn filename(title: &str, extension: &str) -> Result<String, String> {
    let title = if title.is_empty() {
        "Untitled note"
    } else {
        title
    };
    if title.trim() != title
        || title.starts_with('.')
        || title.ends_with('.')
        || title.len() > 251
        || title.encode_utf16().count() > 160
        || title
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
    {
        return Err("Use a filename up to 160 characters (251 UTF-8 bytes), without slashes, colons or leading dots/spaces.".into());
    }
    Ok(format!("{title}.{extension}"))
}
pub(super) fn unique(dir: &File, title: &str, extension: Option<&str>) -> Result<String, String> {
    for suffix in 1..=1000 {
        let stem = if suffix == 1 {
            title.to_owned()
        } else {
            format!("{title} ({suffix})")
        };
        let name = if let Some(extension) = extension {
            filename(&stem, extension)?
        } else {
            stem
        };
        if !exists(dir, Path::new(&name))? {
            return Ok(name);
        }
    }
    Err(IO_ERROR.into())
}

#[cfg(target_os = "linux")]
use libc::renameat2 as renameatx_np;
#[cfg(target_os = "macos")]
use libc::renameatx_np;

#[cfg(target_os = "macos")]
use libc::RENAME_EXCL;
#[cfg(target_os = "linux")]
use libc::RENAME_NOREPLACE as RENAME_EXCL;
