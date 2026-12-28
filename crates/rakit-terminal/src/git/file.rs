use super::{run, snapshot, valid_path};
use std::{
    ffi::CString,
    fs::File,
    io::Read,
    os::fd::{AsRawFd, FromRawFd},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

const LIMIT: usize = 256 * 1024;

pub fn read(root: &str, path: &str, stopped: &AtomicBool) -> Result<String, String> {
    if !valid_path(path) {
        return Err("Unsupported Git file path.".into());
    }
    let mut file = File::open(root).map_err(|_| "Unable to read the Git file preview.")?;
    let parts: Vec<_> = Path::new(path).components().collect();
    for (index, part) in parts.iter().enumerate() {
        if stopped.load(Ordering::Acquire) {
            return Err("Unable to read the Git file preview.".into());
        }
        let name = CString::new(part.as_os_str().as_encoded_bytes())
            .map_err(|_| "Unsupported Git file path.")?;
        let flags = libc::O_RDONLY
            | libc::O_NOFOLLOW
            | libc::O_NONBLOCK
            | libc::O_CLOEXEC
            | if index + 1 < parts.len() {
                libc::O_DIRECTORY
            } else {
                0
            };
        let fd = unsafe { libc::openat(file.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return Err("Unable to read the Git file preview.".into());
        }
        file = unsafe { File::from_raw_fd(fd) };
    }
    let metadata = file
        .metadata()
        .map_err(|_| "Unable to read the Git file preview.")?;
    if !metadata.is_file() {
        return Err("File preview supports regular text files only.".into());
    }
    if metadata.len() > LIMIT as u64 {
        return Err("File preview is limited to 256 KiB.".into());
    }
    let mut bytes = vec![];
    file.take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Unable to read the Git file preview.")?;
    if bytes.len() > LIMIT {
        return Err("File preview is limited to 256 KiB.".into());
    }
    String::from_utf8(bytes).map_err(|_| "Binary or non-UTF-8 file preview is unavailable.".into())
}

pub fn inspect(cwd: &str, path: &str, group: &str, stopped: &AtomicBool) -> Result<String, String> {
    if !valid_path(path) || !["untracked", "staged"].contains(&group) {
        return Err("File preview is unavailable for this file.".into());
    }
    let files = snapshot(cwd, stopped)?;
    if !files.changes.iter().any(|file| {
        file.path == path && file.group == group && (group == "untracked" || file.status == "Added")
    }) {
        return Err("Git changes have changed. Refresh the list.".into());
    }
    let root = run(cwd, &["rev-parse", "--show-toplevel"], stopped)?;
    let root = root
        .strip_suffix('\n')
        .ok_or("Working directory is unavailable.")?;
    let text = if group == "staged" {
        run(
            root,
            &[
                "show",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                &format!(":{path}"),
            ],
            stopped,
        )?
    } else {
        read(root, path, stopped)?
    };
    if stopped.load(Ordering::Acquire) {
        return Err("Unable to read the Git file preview.".into());
    }
    validate_preview(text)
}

/// The changed side of a diff as a whole: the index for staged changes, else the file.
pub fn contents(
    cwd: &str,
    path: &str,
    group: &str,
    stopped: &AtomicBool,
) -> Result<String, String> {
    if !valid_path(path) || !["staged", "modified"].contains(&group) {
        return Err("File preview is unavailable for this file.".into());
    }
    let root = run(cwd, &["rev-parse", "--show-toplevel"], stopped)?;
    let root = root
        .strip_suffix('\n')
        .ok_or("Working directory is unavailable.")?;
    if group == "staged" {
        let object = format!(":{path}");
        let args = ["show", "--no-ext-diff", "--no-textconv", "--no-color"];
        run(root, &[args.as_slice(), &[&object]].concat(), stopped)
    } else {
        read(root, path, stopped)
    }
}

pub(crate) fn validate_preview(text: String) -> Result<String, String> {
    if text
        .chars()
        .any(|c| c.is_control() && !['\n', '\r', '\t'].contains(&c))
    {
        return Err("Binary or non-UTF-8 file preview is unavailable.".into());
    }
    if text.lines().count() > 4000 {
        return Err("File preview is limited to 4000 lines.".into());
    }
    Ok(text)
}

#[cfg(test)]
#[path = "tests/file.rs"]
mod ported_tests;
