//! Ported from RaKit src-tauri/src/ssh/sftp/local.rs at 3cab6227.
use super::{Entry, name, path};
use std::{
    ffi::{CStr, CString},
    fs::{File, OpenOptions},
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::OpenOptionsExt,
    },
    path::Path,
};
pub struct Local {
    root: File,
    pub label: String,
}
fn io_error(_: io::Error) -> String {
    "Local file operation failed. Check permissions and available space.".into()
}
fn c(value: &str) -> Result<CString, String> {
    CString::new(value).map_err(|_| "Invalid file path.".into())
}
pub fn relative(value: &str) -> Result<Vec<&str>, String> {
    path(value)?;
    if !value.starts_with('/') {
        return Err("Invalid file path.".into());
    }
    let parts: Vec<_> = value.split('/').filter(|s| !s.is_empty()).collect();
    for p in &parts {
        name(p)?;
    }
    Ok(parts)
}
impl Local {
    pub fn new(p: &Path) -> Result<Self, String> {
        let p = p.canonicalize().map_err(io_error)?;
        let root = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&p)
            .map_err(io_error)?;
        Ok(Self {
            root,
            label: p.to_string_lossy().into_owned(),
        })
    }
    pub fn copy(&self) -> Result<Self, String> {
        Ok(Self {
            root: self.root.try_clone().map_err(io_error)?,
            label: self.label.clone(),
        })
    }
    pub fn dir(&self, p: &str) -> Result<File, String> {
        let mut dir = self.root.try_clone().map_err(io_error)?;
        for part in relative(p)? {
            let fd = unsafe {
                libc::openat(
                    dir.as_raw_fd(),
                    c(part)?.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                return Err(io_error(io::Error::last_os_error()));
            }
            dir = unsafe { File::from_raw_fd(fd) };
        }
        Ok(dir)
    }
    pub fn parent(&self, p: &str) -> Result<(File, String), String> {
        let parts = relative(p)?;
        let last = parts.last().ok_or("Invalid file path.")?.to_string();
        let parent = format!("/{}", parts[..parts.len() - 1].join("/"));
        Ok((self.dir(&parent)?, last))
    }
    pub fn stat(&self, p: &str) -> Result<Option<Entry>, String> {
        let (dir, n) = self.parent(p)?;
        stat(&dir, &n)
    }
    pub fn list(&self, p: &str) -> Result<Vec<Entry>, String> {
        let dir = self.dir(p)?;
        let mut out = Vec::new();
        for n in names(&dir)? {
            if let Some(e) = stat(&dir, &n)? {
                out.push(e);
            }
        }
        Ok(out)
    }
    pub fn open(&self, p: &str) -> Result<File, String> {
        let (dir, n) = self.parent(p)?;
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                c(&n)?.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io_error(io::Error::last_os_error()));
        }
        let f = unsafe { File::from_raw_fd(fd) };
        if !f.metadata().map_err(io_error)?.is_file() {
            return Err("Only regular files can be transferred.".into());
        }
        Ok(f)
    }
    pub fn temp(&self, p: &str) -> Result<File, String> {
        let (dir, n) = self.parent(p)?;
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                c(&n)?.as_ptr(),
                libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                0o600,
            )
        };
        if fd < 0 {
            return Err(io_error(io::Error::last_os_error()));
        }
        Ok(unsafe { File::from_raw_fd(fd) })
    }
    pub fn mkdir(&self, p: &str) -> Result<(), String> {
        let (dir, n) = self.parent(p)?;
        if unsafe { libc::mkdirat(dir.as_raw_fd(), c(&n)?.as_ptr(), 0o700) } < 0 {
            return Err(io_error(io::Error::last_os_error()));
        }
        Ok(())
    }
    pub fn rename(&self, old: &str, new: &str, replace: bool) -> Result<(), String> {
        let (a, n) = self.parent(old)?;
        let (b, m) = self.parent(new)?;
        if unsafe {
            renameatx_np(
                a.as_raw_fd(),
                c(&n)?.as_ptr(),
                b.as_raw_fd(),
                c(&m)?.as_ptr(),
                if replace { 0 } else { RENAME_EXCL },
            )
        } < 0
        {
            return Err(io_error(io::Error::last_os_error()));
        }
        Ok(())
    }
    pub fn remove(&self, p: &str, folder: bool) -> Result<(), String> {
        let (dir, n) = self.parent(p)?;
        if unsafe {
            libc::unlinkat(
                dir.as_raw_fd(),
                c(&n)?.as_ptr(),
                if folder { libc::AT_REMOVEDIR } else { 0 },
            )
        } < 0
        {
            return Err(io_error(io::Error::last_os_error()));
        }
        Ok(())
    }
}
fn stat(dir: &File, n: &str) -> Result<Option<Entry>, String> {
    name(n)?;
    let mut s = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            c(n)?.as_ptr(),
            s.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } < 0
    {
        let e = io::Error::last_os_error();
        if e.kind() == io::ErrorKind::NotFound {
            return Ok(None);
        }
        return Err(io_error(e));
    }
    let s = unsafe { s.assume_init() };
    Ok(Some(Entry {
        name: n.into(),
        kind: match s.st_mode & libc::S_IFMT {
            libc::S_IFDIR => "folder",
            libc::S_IFREG => "file",
            libc::S_IFLNK => "link",
            _ => "other",
        }
        .into(),
        size: if s.st_size >= 0 {
            Some(s.st_size as u64)
        } else {
            None
        },
        modified: if s.st_mtime >= 0 {
            Some(s.st_mtime as u64)
        } else {
            None
        },
        mode: format!("{:o}", s.st_mode & 0o7777),
        local_identity: Some(super::model::LocalIdentity {
            device: s.st_dev,
            inode: s.st_ino,
            modified_ns: s.st_mtime_nsec,
            changed: (s.st_ctime, s.st_ctime_nsec),
        }),
    }))
}
fn names(dir: &File) -> Result<Vec<String>, String> {
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            c(".")?.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io_error(io::Error::last_os_error()));
    }
    let ptr = unsafe { libc::fdopendir(fd) };
    if ptr.is_null() {
        unsafe { libc::close(fd) };
        return Err(io_error(io::Error::last_os_error()));
    }
    struct Guard(*mut libc::DIR);
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe { libc::closedir(self.0) };
        }
    }
    let _guard = Guard(ptr);
    let mut out = Vec::new();
    loop {
        unsafe { *__error() = 0 };
        let item = unsafe { libc::readdir(ptr) };
        if item.is_null() {
            if io::Error::last_os_error().raw_os_error() != Some(0) {
                return Err(io_error(io::Error::last_os_error()));
            }
            break;
        }
        let n = unsafe { CStr::from_ptr((*item).d_name.as_ptr()) }
            .to_str()
            .map_err(|_| "Unsupported filename encoding.")?;
        if n == "." || n == ".." {
            continue;
        }
        name(n)?;
        out.push(n.into());
        if out.len() > 10_000 {
            return Err("Folder is too large (10,000 items maximum).".into());
        }
    }
    Ok(out)
}
#[cfg(test)]
#[path = "tests/local_tests.rs"]
mod tests;

#[cfg(target_os = "linux")]
use libc::__errno_location as __error;
#[cfg(target_os = "macos")]
use libc::__error;

#[cfg(target_os = "linux")]
use libc::renameat2 as renameatx_np;
#[cfg(target_os = "macos")]
use libc::renameatx_np;

#[cfg(target_os = "macos")]
use libc::RENAME_EXCL;
#[cfg(target_os = "linux")]
use libc::RENAME_NOREPLACE as RENAME_EXCL;
