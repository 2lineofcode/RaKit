use std::{
    collections::VecDeque,
    ffi::CString,
    fs,
    io::{Read, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const LIMIT: usize = 500;
const SEARCH_SCANNED: usize = 20_000;
const SEARCH_BYTES: usize = 32 * 1024 * 1024;
const TEXT_LIMIT: usize = 64 * 1024;

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub symlink: bool,
}

pub struct Directory {
    pub entries: Vec<Entry>,
    pub limited: bool,
}

pub struct Preview {
    pub text: String,
    pub truncated: bool,
}

pub fn validate(cwd: &str, path: &str) -> Result<(), String> {
    for value in [cwd, path] {
        if value.len() > 8192
            || !Path::new(value).is_absolute()
            || value.chars().any(char::is_control)
            || Path::new(value)
                .components()
                .any(|part| matches!(part, Component::ParentDir))
        {
            return Err("Invalid Explorer path.".into());
        }
    }
    if !Path::new(path).starts_with(cwd) {
        return Err("Explorer path is outside the current folder.".into());
    }
    Ok(())
}
fn local_path(cwd: &str, path: &str) -> Result<PathBuf, String> {
    validate(cwd, path)?;
    // Symlinks are visible but never traversed by the tree or preview.
    let root = fs::canonicalize(cwd).map_err(|_| "Explorer folder is unavailable.")?;
    let target = fs::canonicalize(path).map_err(|_| "Explorer path is unavailable.")?;
    if !target.starts_with(&root)
        || fs::symlink_metadata(path)
            .map_err(|_| "Explorer path is unavailable.")?
            .file_type()
            .is_symlink()
    {
        return Err("Symlink preview and traversal are unavailable.".into());
    }
    Ok(target)
}
pub(crate) fn sorted(mut directory: Directory) -> Directory {
    directory
        .entries
        .sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase(), entry.name.clone()));
    directory
}
pub fn list(cwd: &str, path: &str) -> Result<Directory, String> {
    let directory = local_path(cwd, path)?;
    let mut result = Directory {
        entries: vec![],
        limited: false,
    };
    for (scanned, entry) in fs::read_dir(directory)
        .map_err(|_| "Unable to read Explorer folder.")?
        .enumerate()
    {
        if scanned >= 3000 {
            result.limited = true;
            break;
        }
        if result.entries.len() == LIMIT {
            result.limited = true;
            break;
        }
        let entry = entry.map_err(|_| "Unable to read Explorer folder.")?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            result.limited = true;
            continue;
        };
        if name.len() > 1024 || name.chars().any(char::is_control) {
            result.limited = true;
            continue;
        }
        let kind = entry
            .file_type()
            .map_err(|_| "Unable to read Explorer folder.")?;
        result.entries.push(Entry {
            path: Path::new(path).join(&name).to_string_lossy().into_owned(),
            name,
            is_dir: kind.is_dir(),
            symlink: kind.is_symlink(),
        });
    }
    Ok(sorted(result))
}

fn local_preview_bytes(cwd: &str, path: &str, limit: usize) -> Result<Vec<u8>, String> {
    let path = local_path(cwd, path)?;
    if !fs::metadata(&path)
        .map_err(|_| "Unable to read file preview.")?
        .is_file()
    {
        return Err("Only regular files can be previewed.".into());
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| "Unable to read file preview.")?;
    if !file
        .metadata()
        .map_err(|_| "Unable to read file preview.")?
        .is_file()
    {
        return Err("Only regular files can be previewed.".into());
    }
    let mut bytes = vec![];
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Unable to read file preview.")?;
    Ok(bytes)
}

pub fn preview(cwd: &str, path: &str) -> Result<Preview, String> {
    decode_preview(local_preview_bytes(cwd, path, TEXT_LIMIT)?)
}

pub(crate) fn decode_preview(mut bytes: Vec<u8>) -> Result<Preview, String> {
    let truncated = bytes.len() > TEXT_LIMIT;
    bytes.truncate(TEXT_LIMIT);
    if bytes.contains(&0) {
        return Err("This file is not a text document.".into());
    }
    let mut text = String::from_utf8(bytes)
        .or_else(|err| {
            let utf8 = err.utf8_error();
            if truncated && utf8.error_len().is_none() {
                String::from_utf8(err.into_bytes()[..utf8.valid_up_to()].to_vec())
            } else {
                Err(err)
            }
        })
        .map_err(|_| "This file is not a UTF-8 text document.")?;
    text = text.replace("\r\n", "\n");
    Ok(Preview { text, truncated })
}

pub struct ContentMatch {
    pub path: String,
    pub line: usize,
    pub text: String,
}

pub struct Matches {
    pub matches: Vec<ContentMatch>,
    pub limited: bool,
}

/// Regular files under `cwd`, breadth first and bounded. `visit` returns false to stop.
fn walk(
    cwd: &str,
    hidden: bool,
    stopped: &AtomicBool,
    mut visit: impl FnMut(&Path, &str) -> bool,
) -> Result<bool, String> {
    local_path(cwd, cwd)?;
    let mut pending = VecDeque::from([(PathBuf::from(cwd), 0)]);
    let (mut scanned, mut limited) = (0, false);
    let started = Instant::now();
    while let Some((directory, depth)) = pending.pop_front() {
        let Ok(items) = fs::read_dir(&directory) else {
            limited = true;
            continue;
        };
        for item in items.flatten() {
            if stopped.load(Ordering::Acquire) {
                return Err("Search cancelled.".into());
            }
            if scanned >= SEARCH_SCANNED || started.elapsed() >= Duration::from_secs(2) {
                return Ok(true);
            }
            scanned += 1;
            let name = item.file_name();
            let Some(name) = name.to_str() else {
                limited = true;
                continue;
            };
            // Build output and dependencies would use up the whole budget.
            if matches!(name, ".git" | "node_modules" | "target")
                || !hidden && name.starts_with('.')
            {
                continue;
            }
            let path = directory.join(name);
            // The entry type does not follow symlinks, so the walk stays inside `cwd`.
            let Ok(kind) = item.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < 32 {
                    pending.push_back((path, depth + 1));
                }
            } else if kind.is_file()
                && let Some(relative) = path.strip_prefix(cwd).ok().and_then(Path::to_str)
                && !relative.chars().any(char::is_control)
                && !visit(&path, relative)
            {
                return Ok(true);
            }
        }
    }
    Ok(limited)
}

pub(crate) fn search_query(query: &str) -> Result<(), String> {
    if query.trim().is_empty() || query.len() > 256 || query.chars().any(char::is_control) {
        return Err("Invalid Explorer search.".into());
    }
    Ok(())
}

/// Files whose relative path contains `query`, ignoring ASCII case.
pub fn search(
    cwd: &str,
    query: &str,
    hidden: bool,
    stopped: &AtomicBool,
) -> Result<Directory, String> {
    search_query(query)?;
    let query = query.to_ascii_lowercase();
    let mut entries = Vec::new();
    let limited = walk(cwd, hidden, stopped, |path, relative| {
        if relative.to_ascii_lowercase().contains(&query) {
            entries.push(Entry {
                name: relative.to_owned(),
                path: path.to_string_lossy().into_owned(),
                is_dir: false,
                symlink: false,
            });
        }
        entries.len() < LIMIT
    })?;
    entries.sort_by_cached_key(|entry| (entry.name.len(), entry.name.to_ascii_lowercase()));
    Ok(Directory { entries, limited })
}

/// `search` for the command palette, which also leaves out what Git ignores.
pub fn palette_search(cwd: &str, query: &str, stopped: &AtomicBool) -> Result<Directory, String> {
    let found = search(cwd, query, false, stopped)?;
    Ok(skip_ignored(
        found,
        crate::git::Repository::Local(cwd),
        stopped,
    ))
}

/// `palette_search` for the folder of an SSH pane.
pub fn palette_search_remote(
    remote: &crate::RemoteTarget,
    query: &str,
    stopped: &AtomicBool,
) -> Result<Directory, String> {
    let found = remote.search_files(query, false, stopped)?;
    Ok(skip_ignored(
        found,
        crate::git::Repository::Remote(remote),
        stopped,
    ))
}

fn skip_ignored(
    mut found: Directory,
    repository: crate::git::Repository<'_>,
    stopped: &AtomicBool,
) -> Directory {
    // Outside a repository there is nothing to leave out.
    let ignored = repository
        .run(
            None,
            &[
                "ls-files",
                "-z",
                "--others",
                "--ignored",
                "--exclude-standard",
                "--directory",
            ],
            stopped,
        )
        .unwrap_or_default();
    retain_unignored(&mut found.entries, &ignored);
    found
}

/// `ignored` is NUL separated, relative to the searched folder; a folder ends in `/`.
fn retain_unignored(entries: &mut Vec<Entry>, ignored: &str) {
    entries.retain(|entry| {
        !ignored.split_terminator('\0').any(|path| {
            if path.ends_with('/') {
                entry.name.starts_with(path)
            } else {
                entry.name == path
            }
        })
    });
}

/// Lines matching a literal or a regular expression in text files under `cwd`.
pub fn content_search(
    cwd: &str,
    query: &str,
    case_sensitive: bool,
    regex: bool,
    hidden: bool,
    stopped: &AtomicBool,
) -> Result<Matches, String> {
    search_query(query)?;
    let pattern = if regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    let matcher = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!case_sensitive)
        .size_limit(256 * 1024)
        .build()
        .map_err(|_| "Invalid or unsupported search expression.")?;
    let mut matches = Vec::new();
    let mut bytes = 0;
    let limited = walk(cwd, hidden, stopped, |path, _| {
        let Ok(file) = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
            .open(path)
        else {
            return true;
        };
        let mut data = Vec::new();
        if file.take(1 << 20).read_to_end(&mut data).is_err() || data.contains(&0) {
            return true;
        }
        bytes += data.len();
        let Ok(text) = std::str::from_utf8(&data) else {
            return true;
        };
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        for (index, line) in text.lines().enumerate() {
            if let Some(hit) = matcher.find(line) {
                let start = line[..hit.start()]
                    .char_indices()
                    .rev()
                    .nth(40)
                    .map_or(0, |(at, _)| at);
                matches.push(ContentMatch {
                    path: path.to_string_lossy().into_owned(),
                    line: index + 1,
                    text: line[start..].chars().take(160).collect(),
                });
                if matches.len() >= LIMIT {
                    return false;
                }
            }
        }
        bytes < SEARCH_BYTES
    })?;
    Ok(Matches { matches, limited })
}

/// Replace a previewed file, unless it changed on disk since it was read.
pub fn save(cwd: &str, path: &str, expected: &str, text: &str) -> Result<(), String> {
    const FAILED: &str = "Unable to save file.";
    const CHANGED: &str = "File changed on disk. Reopen the preview before saving.";
    if text.len() > TEXT_LIMIT || text.contains('\0') {
        return Err("Only complete UTF-8 text files up to 64 KiB can be saved.".into());
    }
    let target = local_path(cwd, path)?;
    let metadata = fs::metadata(&target).map_err(|_| FAILED)?;
    if metadata.nlink() != 1 {
        return Err("Files with hard links are read-only.".into());
    }
    let unchanged =
        || preview(cwd, path).is_ok_and(|current| !current.truncated && current.text == expected);
    if metadata.permissions().readonly() || !unchanged() {
        return Err(CHANGED.into());
    }
    // The preview shows CRLF files with LF, so put the file's own endings back.
    let text = if local_preview_bytes(cwd, path, TEXT_LIMIT)?
        .windows(2)
        .any(|pair| pair == b"\r\n")
    {
        std::borrow::Cow::Owned(text.replace("\r\n", "\n").replace('\n', "\r\n"))
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    let temporary = target.with_file_name(format!(".rakit-{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)
            .map_err(|_| FAILED)?;
        file.write_all(text.as_bytes()).map_err(|_| FAILED)?;
        file.set_permissions(metadata.permissions())
            .map_err(|_| FAILED)?;
        file.sync_all().map_err(|_| FAILED)?;
        if !unchanged() {
            return Err(CHANGED.to_owned());
        }
        fs::rename(&temporary, &target).map_err(|_| FAILED.to_owned())
    })();
    let _ = fs::remove_file(temporary);
    result
}

fn sibling(cwd: &str, directory: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name.len() > 255 || matches!(name, "." | "..") || name.contains('/') {
        return Err("Enter a file name without slashes.".into());
    }
    let path = directory.join(name);
    validate(cwd, path.to_str().ok_or("Invalid Explorer path.")?)?;
    Ok(path)
}

/// Create an empty file, or a folder when `name` ends with a slash.
pub fn create(cwd: &str, folder: &str, name: &str) -> Result<(), String> {
    let folder = local_path(cwd, folder)?;
    let (name, is_dir) = name
        .strip_suffix('/')
        .map_or((name, false), |name| (name, true));
    // `local_path` returns the physical folder, which may differ from `cwd` by a symlink.
    let path = sibling(
        folder.to_str().ok_or("Invalid Explorer path.")?,
        &folder,
        name,
    )?;
    if is_dir {
        fs::create_dir(path)
    } else {
        fs::File::create_new(path).map(drop)
    }
    .map_err(|_| "Unable to create. The name may already exist.".into())
}

const STALE: &str = "File or folder changed. Refresh Explorer and try again.";

fn stamp(path: &Path) -> Result<(String, bool), String> {
    let metadata = fs::symlink_metadata(path).map_err(|_| STALE)?;
    if !metadata.is_file() && !metadata.is_dir() {
        return Err("Symlink and special-file actions are unavailable.".into());
    }
    let stamp = format!(
        "{}:{}:{}:{}",
        metadata.dev(),
        metadata.ino(),
        metadata.ctime(),
        metadata.ctime_nsec()
    );
    Ok((stamp, metadata.is_dir()))
}

/// Identity of an entry, and whether it is a folder. Taken when the user picks
/// rename or delete, so either one refuses an entry that changed afterwards.
pub fn identity(cwd: &str, path: &str) -> Result<(String, bool), String> {
    stamp(&local_path(cwd, path)?)
}

/// Rename in place without replacing an existing entry.
pub fn rename(cwd: &str, path: &str, name: &str, expected: &str) -> Result<(), String> {
    let source = local_path(cwd, path)?;
    if stamp(&source)?.0 != expected {
        return Err(STALE.into());
    }
    let parent = source.parent().ok_or("Invalid Explorer path.")?;
    let target = sibling(
        parent.to_str().ok_or("Invalid Explorer path.")?,
        parent,
        name,
    )?;
    let c_path = |path: &Path| {
        CString::new(path.as_os_str().as_bytes()).map_err(|_| "Invalid Explorer path.")
    };
    let (source, target) = (c_path(&source)?, c_path(&target)?);
    // Both strings are NUL terminated and live for the duration of the call.
    #[cfg(target_os = "linux")]
    let renamed = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "macos")]
    let renamed = unsafe { libc::renamex_np(source.as_ptr(), target.as_ptr(), libc::RENAME_EXCL) };
    if renamed == 0 {
        Ok(())
    } else {
        Err("Unable to rename. The name may already exist.".into())
    }
}

/// Move an entry to the macOS Trash.
pub fn trash(cwd: &str, path: &str, expected: &str, stopped: &AtomicBool) -> Result<(), String> {
    let target = local_path(cwd, path)?;
    if fs::canonicalize(cwd).is_ok_and(|root| root == target) {
        return Err("The current Explorer root cannot be deleted.".into());
    }
    if stamp(&target)?.0 != expected {
        return Err(STALE.into());
    }
    #[cfg(target_os = "linux")]
    let mut command = std::process::Command::new("/usr/bin/gio");
    #[cfg(target_os = "linux")]
    command.args(["trash", "--"]);
    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("/usr/bin/trash");
    // The path is absolute. /usr/bin/trash has no `--`: it takes it for a file and fails.
    command.arg(target);
    let output = crate::process_wait::run_prepared(command, stopped, Duration::from_secs(10))
        .map_err(|_| "Unable to move to Trash.")?;
    if output.success {
        Ok(())
    } else {
        Err("Unable to move to Trash.".into())
    }
}

/// Entries one import or size walk will visit.
const WALK_LIMIT: usize = 20_000;

/// Copy files and folders dropped on a folder. Nothing existing is replaced and
/// symlinks are left out.
pub fn import(
    cwd: &str,
    folder: &str,
    sources: &[PathBuf],
    stopped: &AtomicBool,
) -> Result<(), String> {
    const FAILED: &str = "Unable to copy the dropped files.";
    let folder = local_path(cwd, folder)?;
    let mut copies = Vec::new();
    for source in sources {
        let name = source.file_name().ok_or("Invalid dropped path.")?;
        let target = folder.join(name);
        if fs::symlink_metadata(&target).is_ok() {
            return Err(format!(
                "{} already exists in that folder.",
                name.to_string_lossy()
            ));
        }
        let physical = fs::canonicalize(source).map_err(|_| "Dropped file is unavailable.")?;
        if folder.starts_with(&physical) {
            return Err("A folder cannot be copied into itself.".into());
        }
        copies.push((physical, target));
    }
    // Look at everything first, so a refusal leaves no half copy behind.
    let mut files = Vec::new();
    while let Some((from, to)) = copies.pop() {
        if stopped.load(Ordering::Acquire) {
            return Err(FAILED.into());
        }
        if files.len() >= WALK_LIMIT {
            return Err("Too many files to copy at once.".into());
        }
        let kind = fs::symlink_metadata(&from).map_err(|_| FAILED)?.file_type();
        if kind.is_dir() {
            for entry in fs::read_dir(&from).map_err(|_| FAILED)? {
                let entry = entry.map_err(|_| FAILED)?;
                copies.push((entry.path(), to.join(entry.file_name())));
            }
            files.push((from, to, true));
        } else if kind.is_file() {
            files.push((from, to, false));
        }
    }
    // Folders were pushed before their contents.
    for (from, to, is_dir) in files {
        if stopped.load(Ordering::Acquire) {
            return Err(FAILED.into());
        }
        if is_dir {
            fs::create_dir(&to).map_err(|_| FAILED)?;
        } else {
            let mut source = fs::File::open(&from).map_err(|_| FAILED)?;
            let mut target = fs::File::create_new(&to).map_err(|_| FAILED)?;
            std::io::copy(&mut source, &mut target).map_err(|_| FAILED)?;
            let permissions = source.metadata().map_err(|_| FAILED)?.permissions();
            target.set_permissions(permissions).map_err(|_| FAILED)?;
        }
    }
    Ok(())
}

/// Bytes under `path`; true when the walk stopped early.
pub fn size(cwd: &str, path: &str, stopped: &AtomicBool) -> Result<(u64, bool), String> {
    let mut queue = vec![local_path(cwd, path)?];
    let (mut bytes, mut seen, mut partial) = (0u64, 0, false);
    let started = Instant::now();
    while let Some(next) = queue.pop() {
        seen += 1;
        if seen > WALK_LIMIT
            || started.elapsed() > Duration::from_secs(3)
            || stopped.load(Ordering::Acquire)
        {
            return Ok((bytes, true));
        }
        let Ok(metadata) = fs::symlink_metadata(&next) else {
            partial = true;
            continue;
        };
        if metadata.is_file() {
            bytes = bytes.saturating_add(metadata.len());
        } else if metadata.is_dir() {
            match fs::read_dir(&next) {
                Ok(entries) => queue.extend(entries.filter_map(Result::ok).map(|e| e.path())),
                Err(_) => partial = true,
            }
        }
    }
    Ok((bytes, partial))
}

#[cfg(test)]
mod import_tests {
    use super::*;

    #[test]
    fn copies_without_replacing() {
        let dropped = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let root_path = root.path().to_str().unwrap();
        let folder = dropped.path().join("assets");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.txt"), "hello").unwrap();
        let stopped = AtomicBool::new(false);
        import(
            root_path,
            root_path,
            std::slice::from_ref(&folder),
            &stopped,
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(root.path().join("assets/a.txt")).unwrap(),
            "hello"
        );
        assert_eq!(size(root_path, root_path, &stopped).unwrap(), (5, false));
        assert!(import(root_path, root_path, &[folder], &stopped).is_err());
        // A folder never lands inside itself.
        let inside = root.path().join("assets");
        let inside_path = inside.to_str().unwrap();
        assert!(
            import(
                root_path,
                inside_path,
                &[root.path().to_path_buf()],
                &stopped
            )
            .is_err()
        );
    }
}

#[cfg(test)]
#[path = "explorer/tests.rs"]
mod ported_tests;
