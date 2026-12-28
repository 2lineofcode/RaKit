// Ported from RaKit `src-tauri/src/notes/import.rs` (3cab6227).
use super::{Note, Skipped, validate, validate_folder};
use std::{
    ffi::{CStr, CString, OsString},
    fs::{File, OpenOptions},
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStringExt, fs::OpenOptionsExt},
    },
    path::Path,
    time::{Duration, Instant},
};

pub struct ImportFolder {
    pub name: String,
    pub parent: Option<usize>,
}
pub struct ImportNote {
    pub title: String,
    pub body: String,
    pub folder: usize,
}
pub struct Data {
    pub folders: Vec<ImportFolder>,
    pub notes: Vec<ImportNote>,
    pub skipped: Vec<Skipped>,
    pub skipped_count: usize,
}

impl Data {
    fn skip(&mut self, name: &str, reason: &'static str) {
        self.skipped_count += 1;
        if self.skipped.len() < 20 {
            self.skipped.push(Skipped {
                name: name.chars().take(160).collect(),
                reason,
            });
        }
    }
}
struct Directory(*mut libc::DIR);
impl Drop for Directory {
    fn drop(&mut self) {
        unsafe {
            libc::closedir(self.0);
        }
    }
}
pub(super) fn names(dir: &File) -> Result<Vec<OsString>, String> {
    let fd = unsafe { libc::dup(dir.as_raw_fd()) };
    if fd < 0 {
        return Err("Unable to read selected folder.".into());
    }
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        unsafe {
            libc::close(fd);
        }
        return Err("Unable to read selected folder.".into());
    }
    let stream = Directory(stream);
    let mut names = Vec::new();
    loop {
        unsafe {
            *__error() = 0;
        }
        let entry = unsafe { libc::readdir(stream.0) };
        if entry.is_null() {
            if unsafe { *__error() } != 0 {
                return Err("Unable to read selected folder.".into());
            }
            break;
        }
        let bytes = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes();
        if bytes.starts_with(b".") {
            continue;
        }
        if names.len() >= 10_000 {
            return Err("The selected folder is too large to scan.".into());
        }
        names.push(OsString::from_vec(bytes.to_vec()));
    }
    names.sort();
    Ok(names)
}
fn walk(
    dir: &File,
    parent: usize,
    depth: usize,
    data: &mut Data,
    entries: &mut usize,
    deadline: Instant,
) -> Result<(), String> {
    if depth > 32 || Instant::now() > deadline {
        return Err("The selected folder is too large to scan.".into());
    }
    for name in names(dir)? {
        *entries += 1;
        if *entries > 10_000 || Instant::now() > deadline {
            return Err("The selected folder is too large to scan.".into());
        }
        let display = name.to_string_lossy();
        use std::os::unix::ffi::OsStrExt;
        let name_c =
            CString::new(name.as_bytes()).map_err(|_| "Unable to read selected folder.")?;
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        if unsafe {
            libc::fstatat(
                dir.as_raw_fd(),
                name_c.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        } != 0
        {
            return Err("Unable to read selected folder.".into());
        }
        let mode = unsafe { stat.assume_init() }.st_mode & libc::S_IFMT;
        if mode == libc::S_IFLNK {
            data.skip(&display, "Symbolic links are not imported.");
            continue;
        }
        let markdown = Path::new(&name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
        if mode != libc::S_IFDIR && !(mode == libc::S_IFREG && markdown) {
            continue;
        }
        // Open relative to the held directory, never following symlinks or blocking on FIFOs.
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name_c.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::ELOOP) {
                data.skip(&display, "Symbolic links are not imported.");
                continue;
            }
            return Err("Unable to read selected folder.".into());
        }
        let mut child = unsafe { File::from_raw_fd(fd) };
        let meta = child
            .metadata()
            .map_err(|_| "Unable to read selected folder.")?;
        if meta.is_dir() {
            let Some(name) = name.to_str().filter(|name| validate_folder(name).is_ok()) else {
                data.skip(&display, "Unsupported folder name.");
                continue;
            };
            let index = data.folders.len();
            let before = data.notes.len();
            data.folders.push(ImportFolder {
                name: name.into(),
                parent: Some(parent),
            });
            walk(&child, index, depth + 1, data, entries, deadline)?;
            if data.notes.len() == before {
                data.folders.truncate(index);
            } else if data.folders.len() > 100 {
                return Err("The selected folder contains more than 100 Markdown folders.".into());
            }
        } else if meta.is_file()
            && Path::new(&name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            let Some(title) = Path::new(&name)
                .file_stem()
                .and_then(|v| v.to_str())
                .filter(|v| v.encode_utf16().count() <= 160 && !v.chars().any(char::is_control))
            else {
                data.skip(&display, "Unsupported note title.");
                continue;
            };
            if meta.len() > 65536 {
                data.skip(&display, "Markdown file exceeds 64 KiB.");
                continue;
            }
            let mut bytes = Vec::new();
            (&mut child)
                .take(65537)
                .read_to_end(&mut bytes)
                .map_err(|_| "Unable to read selected folder.")?;
            if bytes.len() > 65536 {
                data.skip(&display, "Markdown file exceeds 64 KiB.");
                continue;
            }
            let Ok(body) = String::from_utf8(bytes) else {
                data.skip(&display, "Markdown file is not valid UTF-8.");
                continue;
            };
            if body.contains('\0') {
                data.skip(&display, "Markdown file contains null characters.");
                continue;
            }
            if data.notes.len() >= 200 {
                return Err("You can save up to 200 notes.".into());
            }
            let body = body.strip_prefix('\u{feff}').unwrap_or(&body).to_string();
            validate(&Note {
                id: 1,
                title: title.into(),
                body: body.clone(),
                folder_id: None,
                updated_at: 0,
                revision: String::new(),
            })?;
            data.notes.push(ImportNote {
                title: title.into(),
                body,
                folder: parent,
            });
        }
    }
    Ok(())
}
pub fn scan(path: &Path) -> Result<Data, String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Choose a named local folder.")?;
    validate_folder(name)?;
    let root = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)
        .map_err(|_| "Unable to read selected folder.")?;
    let mut data = Data {
        folders: vec![ImportFolder {
            name: name.into(),
            parent: None,
        }],
        notes: Vec::new(),
        skipped: Vec::new(),
        skipped_count: 0,
    };
    // shortcut: deadline checks cannot interrupt stalled filesystem I/O; isolate scans if network mounts become supported.
    walk(
        &root,
        0,
        0,
        &mut data,
        &mut 0,
        Instant::now() + Duration::from_secs(10),
    )?;
    Ok(data)
}
#[cfg(test)]
mod tests;

#[cfg(target_os = "linux")]
use libc::__errno_location as __error;
#[cfg(target_os = "macos")]
use libc::__error;
