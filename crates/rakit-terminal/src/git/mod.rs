//! Git Tools operations ported from RaKit. Each call runs bounded, cancellable Git children.

use std::{
    path::{Component, Path},
    process::Command,
    sync::atomic::AtomicBool,
    time::Duration,
};

pub fn command(cwd: &str) -> Command {
    let mut command = Command::new("/usr/bin/git");
    // Ignore inherited Git routing/config overrides; never run external diff or textconv drivers.
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    command.args([
        "--no-pager",
        "--no-optional-locks",
        "--literal-pathspecs",
        "-c",
        "core.fsmonitor=false",
        "-C",
        cwd,
    ]);
    command
}

fn run(cwd: &str, args: &[&str], stopped: &AtomicBool) -> Result<String, String> {
    let mut command = command(cwd);
    command.args(args);
    let output = crate::process_wait::run_prepared(command, stopped, Duration::from_secs(3))
        .map_err(|_| "Git inspection failed or exceeded its limit.")?;
    if !output.success {
        return Err("Unable to read Git changes. Refresh and try again.".into());
    }
    if !output.stdout_valid_utf8 {
        return Err("Git output contains unsupported text.".into());
    }
    Ok(output.stdout)
}

pub fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 8192
        && !path.chars().any(char::is_control)
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

pub mod branch_actions;
pub mod branches;
pub mod commit;
pub mod commit_actions;
pub mod diff;
pub mod discard;
pub mod file;
pub mod history;
mod model;
pub mod pulls;
pub mod staging;
pub mod stashes;
pub mod status;
pub mod summary;
pub use model::{Change, DiscardFile, LineCounts, Snapshot, Summary};
use status::snapshot;

pub(crate) fn directory(cwd: &str) -> Result<(), String> {
    if cwd.len() > 8192
        || cwd.chars().any(char::is_control)
        || !Path::new(cwd).is_absolute()
        || !Path::new(cwd).is_dir()
    {
        return Err("Working directory is unavailable.".into());
    }
    Ok(())
}

/// Output of a successful read-only Git command, for other modules of this crate.
pub(crate) fn read_output(
    cwd: &str,
    args: &[&str],
    stopped: &AtomicBool,
) -> Result<String, String> {
    run(cwd, args, stopped)
}

/// Run a commit or stash action. Mutations first read the current HEAD so that a
/// repository that moved in the meantime is rejected.
pub fn commit_action(
    cwd: &str,
    action: &str,
    hash: &str,
    name: &str,
    mode: &str,
    message: &str,
    stopped: &AtomicBool,
) -> Result<String, String> {
    let send = |request: serde_json::Value, message: &str| {
        let request: commit_actions::Request =
            serde_json::from_value(request).map_err(|_| "Invalid Git action.")?;
        let payload = request.payload()?;
        commit_actions::local(cwd, &payload, message, stopped)
    };
    let mut request = serde_json::json!({
        "action": action, "hashes": [hash], "name": name, "mode": mode, "message": message,
    });
    if !matches!(action, "compare" | "patch" | "message" | "info") {
        let text = send(serde_json::json!({"action": "context", "hashes": []}), "")?;
        let context = commit_actions::context(&text)?;
        request["head"] = context.head.into();
        request["reference"] = context.reference.into();
    }
    commit_actions::result(send(request, message)?, action)
}

/// `request` uses the field names of `branch_actions::Request`.
pub fn branch_action(
    cwd: &str,
    request: serde_json::Value,
    stopped: &AtomicBool,
) -> Result<(), String> {
    let request: branch_actions::Request =
        serde_json::from_value(request).map_err(|_| "Invalid Git branch action.")?;
    branch_actions::apply(cwd, &request, stopped)
}

/// The GitHub repository the pull requests belong to.
pub fn github_repository(cwd: &str, stopped: &AtomicBool) -> Result<String, String> {
    directory(cwd)?;
    pulls::remote_repository(&run(cwd, &["remote", "-v"], stopped)?)
}

pub fn branch_name(cwd: &str, stopped: &AtomicBool) -> String {
    run(cwd, &["rev-parse", "--abbrev-ref", "HEAD"], stopped)
        .map(|name| name.trim().to_owned())
        .unwrap_or_default()
}

/// Changed files as absolute paths, for marking them in a file tree.
pub fn changed_paths(cwd: &str, stopped: &AtomicBool) -> Result<Vec<(String, Change)>, String> {
    directory(cwd)?;
    let root = run(cwd, &["rev-parse", "--show-toplevel"], stopped)?;
    let root = root.trim_end_matches('\n');
    let ignored = run(
        cwd,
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
    let ignored = ignored.split_terminator('\0').map(|path| Change {
        path: path.into(),
        group: "ignored".into(),
        status: "Ignored".into(),
        original: None,
    });
    Ok(snapshot(cwd, stopped)?
        .changes
        .into_iter()
        .chain(ignored)
        .map(|change| {
            (
                format!("{root}/{}", change.path.trim_end_matches('/')),
                change,
            )
        })
        .collect())
}
