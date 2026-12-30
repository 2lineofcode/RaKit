//! Access the working file relative to an open directory without following links.
use super::{FILE_LIMIT, OnDisk, STALE, UNREADABLE, UNSAFE, WRITE};
use std::{
    ffi::{CStr, CString},
    fs::File,
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Write},
    os::fd::{AsRawFd, FromRawFd},
    path::{Component, Path},
};

pub(super) struct Place {
    directory: File,
    name: CString,
}

fn c_name(part: &std::ffi::OsStr) -> Result<CString, String> {
    CString::new(part.as_encoded_bytes()).map_err(|_| UNSAFE.into())
}

fn open_at(directory: &File, name: &CStr, flags: i32, mode: u32) -> std::io::Result<File> {
    let fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            mode as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// The folder holding `path`, refusing any link on the way. `None` when a folder
/// is missing and `create` is off.
pub(super) fn place(root: &str, path: &str, create: bool) -> Result<Option<Place>, String> {
    if !crate::git::valid_path(path)
        || Path::new(path).components().any(
            |part| matches!(part, Component::Normal(name) if name.eq_ignore_ascii_case(".git")),
        )
    {
        return Err("Unsupported Git file path.".into());
    }
    let mut directory = File::open(root).map_err(|_| UNREADABLE)?;
    let mut parts: Vec<_> = Path::new(path).components().collect();
    let name = c_name(parts.pop().ok_or(UNSAFE)?.as_os_str())?;
    for part in parts {
        let part = c_name(part.as_os_str())?;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY;
        directory = match open_at(&directory, &part, flags, 0) {
            Ok(next) => next,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                if unsafe { libc::mkdirat(directory.as_raw_fd(), part.as_ptr(), 0o777) } != 0 {
                    return Err(WRITE.into());
                }
                open_at(&directory, &part, flags, 0).map_err(|_| UNSAFE)?
            }
            Err(_) => return Err(UNSAFE.into()),
        };
    }
    Ok(Some(Place { directory, name }))
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

impl Place {
    /// The file's state, and its bytes up to `FILE_LIMIT`.
    fn read(&self) -> Result<(OnDisk, Vec<u8>), String> {
        use std::os::unix::fs::MetadataExt;
        let flags = libc::O_RDONLY | libc::O_NONBLOCK;
        let file = match open_at(&self.directory, &self.name, flags, 0) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok((OnDisk::Missing, Vec::new()));
            }
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
                return Ok((OnDisk::Other, Vec::new()));
            }
            Err(_) => return Err(UNREADABLE.into()),
        };
        let metadata = file.metadata().map_err(|_| UNREADABLE)?;
        if !metadata.is_file() || metadata.len() > FILE_LIMIT as u64 {
            return Ok((OnDisk::Other, Vec::new()));
        }
        let mut bytes = Vec::new();
        file.take(FILE_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| UNREADABLE)?;
        Ok((
            OnDisk::File {
                mode: metadata.mode() & 0o7777,
                len: bytes.len() as u64,
                hash: hash(&bytes),
            },
            bytes,
        ))
    }

    /// Replace the file in one step, only while it still is as `expected`.
    pub(super) fn write(
        &self,
        bytes: &[u8],
        mode: u32,
        expected: OnDisk,
    ) -> Result<OnDisk, String> {
        let temporary = CString::new(format!(".rakit-resolve-{}", uuid::Uuid::new_v4().simple()))
            .map_err(|_| WRITE)?;
        let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL;
        let mut file = open_at(&self.directory, &temporary, flags, 0o600).map_err(|_| WRITE)?;
        let written = (|| {
            file.write_all(bytes).map_err(|_| WRITE)?;
            if unsafe { libc::fchmod(file.as_raw_fd(), mode as libc::mode_t) } != 0 {
                return Err(WRITE);
            }
            file.sync_all().map_err(|_| WRITE)?;
            // The last look before the rename.
            if self.read().map_err(|_| WRITE)?.0 != expected {
                return Err(STALE);
            }
            let directory = self.directory.as_raw_fd();
            let renamed = unsafe {
                libc::renameat(directory, temporary.as_ptr(), directory, self.name.as_ptr())
            };
            if renamed != 0 {
                return Err(WRITE);
            }
            Ok(())
        })();
        if let Err(error) = written {
            unsafe {
                libc::unlinkat(self.directory.as_raw_fd(), temporary.as_ptr(), 0);
            }
            return Err(error.into());
        }
        let _ = self.directory.sync_all();
        Ok(OnDisk::File {
            mode,
            len: bytes.len() as u64,
            hash: hash(bytes),
        })
    }
}

pub(super) fn on_disk(root: &str, path: &str) -> Result<(OnDisk, Vec<u8>), String> {
    match place(root, path, false) {
        Ok(Some(place)) => place.read(),
        Ok(None) => Ok((OnDisk::Missing, Vec::new())),
        Err(error) if error == UNSAFE => Ok((OnDisk::Other, Vec::new())),
        Err(error) => Err(error),
    }
}
