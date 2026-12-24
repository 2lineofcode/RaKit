use super::{model::DiscardFile, run, snapshot, valid_path};
use std::{
    collections::HashSet,
    ffi::CString,
    fs::File,
    os::fd::{AsRawFd, FromRawFd},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

// Walk directory descriptors without following symlinks; unlinkat never removes directories.
fn remove_untracked(root: &str, path: &str) -> Result<(), String> {
    let mut directory =
        File::open(root).map_err(|_| "Unable to discard Git changes. Refresh the list.")?;
    let parts: Vec<_> = Path::new(path).components().collect();
    for part in &parts[..parts.len() - 1] {
        let name = CString::new(part.as_os_str().as_encoded_bytes())
            .map_err(|_| "Unsupported Git file path.")?;
        let fd = unsafe {
            libc::openat(
                directory.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err("Unable to discard Git changes. Refresh the list.".into());
        }
        directory = unsafe { File::from_raw_fd(fd) };
    }
    let name = CString::new(parts.last().unwrap().as_os_str().as_encoded_bytes())
        .map_err(|_| "Unsupported Git file path.")?;
    if unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) } != 0 {
        return Err("Unable to discard Git changes. Refresh the list.".into());
    }
    Ok(())
}

pub fn discard(cwd: &str, files: &[DiscardFile], stopped: &AtomicBool) -> Result<(), String> {
    if files.is_empty() || files.len() > 500 {
        return Err("Invalid Git discard request.".into());
    }
    let mut seen = HashSet::new();
    if files.iter().any(|file| {
        !valid_path(&file.path)
            || !["modified", "untracked"].contains(&file.group.as_str())
            || !seen.insert(&file.path)
    }) {
        return Err("Invalid Git discard request.".into());
    }
    let current = snapshot(cwd, stopped)?;
    if files.iter().any(|file| {
        !current
            .changes
            .iter()
            .any(|change| change.path == file.path && change.group == file.group)
    }) {
        return Err("Git changes have changed. Refresh the list.".into());
    }
    let root = run(cwd, &["rev-parse", "--show-toplevel"], stopped)?;
    let root = root
        .strip_suffix('\n')
        .ok_or("Working directory is unavailable.")?;
    // Reject recursive operations and submodules before making any change.
    if files.iter().any(|file| {
        std::fs::symlink_metadata(Path::new(root).join(&file.path))
            .is_ok_and(|metadata| metadata.is_dir())
    }) {
        return Err("Git discard is unavailable for this file.".into());
    }
    let mut args = vec!["restore", "--worktree", "--"];
    args.extend(
        files
            .iter()
            .filter(|file| file.group == "modified")
            .map(|file| file.path.as_str()),
    );
    if args.iter().map(|arg| arg.len() + 1).sum::<usize>() > 64 * 1024 {
        return Err("Too many Git changes to discard at once.".into());
    }
    if args.len() > 3 {
        run(root, &args, stopped)
            .map_err(|_| "Unable to discard Git changes. Refresh the list.")?;
    }
    for file in files.iter().filter(|file| file.group == "untracked") {
        if stopped.load(Ordering::Acquire) {
            return Err("Unable to discard Git changes. Refresh the list.".into());
        }
        remove_untracked(root, &file.path)?;
    }
    Ok(())
}
