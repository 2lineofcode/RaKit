use super::model::{Change, DiscardFile};
use super::{run, snapshot, valid_path};
use std::{path::Path, sync::atomic::AtomicBool, time::Duration};

pub fn change(cwd: &str, path: &str, group: &str, stopped: &AtomicBool) -> Result<(), String> {
    if !valid_path(path) || !["staged", "modified", "untracked"].contains(&group) {
        return Err("Git staging is unavailable for this file.".into());
    }
    let files = snapshot(cwd, stopped)?;
    let file = files
        .changes
        .iter()
        .find(|file| file.path == path && file.group == group)
        .ok_or("Git changes have changed. Refresh the list.")?;
    apply(cwd, &[file], group == "staged", stopped)
}

pub fn all(cwd: &str, stopped: &AtomicBool) -> Result<(), String> {
    let files = snapshot(cwd, stopped)?;
    let changes: Vec<_> = files
        .changes
        .iter()
        .filter(|file| matches!(file.group.as_str(), "modified" | "untracked"))
        .collect();
    if changes.is_empty() {
        return Ok(());
    }
    apply(cwd, &changes, false, stopped)
}

pub fn unstage_all(cwd: &str, stopped: &AtomicBool) -> Result<(), String> {
    let files = snapshot(cwd, stopped)?;
    let changes: Vec<_> = files
        .changes
        .iter()
        .filter(|file| file.group == "staged")
        .collect();
    if changes.is_empty() {
        return Ok(());
    }
    apply(cwd, &changes, true, stopped)
}

pub fn selected(
    cwd: &str,
    action: &str,
    requested: &[DiscardFile],
    stopped: &AtomicBool,
) -> Result<(), String> {
    let snapshot = snapshot(cwd, stopped)?;
    let selected = requested
        .iter()
        .map(|request| {
            snapshot
                .changes
                .iter()
                .find(|file| file.path == request.path && file.group == request.group)
                .ok_or("Git changes have changed. Refresh the list.".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    if action != "stash" {
        return apply(cwd, &selected, action == "unstage-selected", stopped);
    }
    let root = run(cwd, &["rev-parse", "--show-toplevel"], stopped)?;
    let root = root
        .strip_suffix('\n')
        .ok_or("Working directory is unavailable.")?;
    if snapshot
        .changes
        .iter()
        .any(|file| matches!(file.group.as_str(), "staged" | "conflicts"))
        || !run(
            root,
            &[
                "diff",
                "--cached",
                "--name-only",
                "--ignore-submodules=none",
                "--",
            ],
            stopped,
        )?
        .is_empty()
    {
        return Err("Unstage changes before stashing selected files.".into());
    }
    if selected.iter().any(|file| {
        matches!(file.status.as_str(), "Renamed" | "Copied")
            || std::fs::symlink_metadata(Path::new(root).join(&file.path))
                .is_ok_and(|meta| meta.is_dir())
    }) {
        return Err("Git changes are unavailable for directories or submodules.".into());
    }
    let error = "Unable to stash selected files. Check Changes and Stashes before trying again.";
    let mut command = super::command(root);
    command
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["stash", "push", "--include-untracked", "--"])
        .args(selected.iter().map(|file| &file.path));
    let output = crate::process_wait::run_prepared(command, stopped, Duration::from_secs(60))
        .map_err(|_| error)?;
    if !output.success {
        return Err(error.into());
    }
    Ok(())
}

fn apply(cwd: &str, files: &[&Change], unstage: bool, stopped: &AtomicBool) -> Result<(), String> {
    let root = run(cwd, &["rev-parse", "--show-toplevel"], stopped)?;
    let root = root
        .strip_suffix('\n')
        .ok_or("Working directory is unavailable.")?;
    if !unstage
        && files.iter().any(|file| {
            std::fs::symlink_metadata(Path::new(root).join(&file.path))
                .is_ok_and(|metadata| metadata.is_dir())
        })
    {
        return Err("Git staging is unavailable for this file.".into());
    }
    // Path-limited reset also supports the unborn HEAD, and never changes working-tree files.
    let mut args = if unstage {
        vec!["reset", "--quiet", "--"]
    } else {
        vec!["add", "--"]
    };
    for file in files {
        args.push(&file.path);
        if file.status == "Renamed"
            && let Some(original) = &file.original
        {
            args.push(original);
        }
    }
    if args.iter().map(|arg| arg.len() + 1).sum::<usize>() > 64 * 1024 {
        return Err("Too many Git changes to stage at once.".into());
    }
    run(root, &args, stopped)
        .map(|_| ())
        .map_err(|_| "Unable to change Git staging. Refresh before trying again.".into())
}
