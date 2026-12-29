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

#[derive(Clone, Copy)]
pub enum Repository<'a> {
    Local(&'a str),
    Remote(&'a crate::RemoteTarget),
}

impl Repository<'_> {
    pub fn commit_action(
        self,
        action: &str,
        selection: &str,
        name: &str,
        mode: &str,
        message: &str,
        stop: &AtomicBool,
    ) -> Result<String, String> {
        match self {
            Self::Local(cwd) => commit_action(cwd, action, selection, name, mode, message, stop),
            Self::Remote(remote) => {
                remote.commit_action(action, selection, name, mode, message, stop)
            }
        }
    }

    pub(crate) fn run(
        self,
        cwd: Option<&str>,
        args: &[&str],
        stop: &AtomicBool,
    ) -> Result<String, String> {
        match self {
            Self::Local(path) => run(cwd.unwrap_or(path), args, stop),
            Self::Remote(target) => target.git_read(cwd, args, stop),
        }
    }
}

pub mod branch_actions;
pub mod branches;
pub(crate) mod changes;
pub mod commit;
pub mod commit_actions;
pub mod conflict;
pub mod conflict_text;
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
    commit_action_with(action, hash, name, mode, message, |payload, message| {
        commit_actions::local(cwd, payload, message, stopped)
    })
}

pub(crate) fn commit_action_with(
    action: &str,
    hash: &str,
    name: &str,
    mode: &str,
    message: &str,
    run: impl Fn(&str, &str) -> Result<String, String>,
) -> Result<String, String> {
    // Optional stash policy and message follow the reset mode.
    let mut options = mode.splitn(3, '\u{1f}');
    let mode = options.next().unwrap_or_default();
    let stash = options.next().unwrap_or_default();
    let stash_message = options.next().unwrap_or_default();
    let send = |request: serde_json::Value, message: &str| {
        let request: commit_actions::Request =
            serde_json::from_value(request).map_err(|_| "Invalid Git action.")?;
        let payload = request.payload()?;
        run(&payload, message)
    };
    if action == "context" {
        return send(serde_json::json!({"action": action, "hashes": []}), "");
    }
    // A captured selection uses the same HEAD:ref:hashes fields as the action payload.
    let (captured, hashes) = match hash.split_once(':') {
        Some((head, tail)) => {
            let (reference, hashes) = tail.split_once(':').ok_or("Invalid Git selection.")?;
            (Some((head.to_owned(), reference.to_owned())), hashes)
        }
        None => (None, hash),
    };
    let mut request = serde_json::json!({
        "action": action, "hashes": hashes.split(',').collect::<Vec<_>>(),
        "name": if action == "rebase" { "" } else { name },
        "destination": if action == "rebase" { name } else { "" },
        "mode": mode, "message": message, "stash": stash, "stashMessage": stash_message,
    });
    if !matches!(action, "compare" | "patch" | "message" | "info") {
        let (head, reference) = match captured {
            Some(context) => context,
            None => {
                let text = send(serde_json::json!({"action": "context", "hashes": []}), "")?;
                let context = commit_actions::context(&text)?;
                (context.head, context.reference)
            }
        };
        request["head"] = head.into();
        request["reference"] = reference.into();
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
pub fn github_repository(repo: Repository, stopped: &AtomicBool) -> Result<String, String> {
    if let Repository::Local(cwd) = repo {
        directory(cwd)?;
    }
    pulls::remote_repository(&repo.run(None, &["remote", "-v"], stopped)?)
}

pub fn branch_name(cwd: &str, stopped: &AtomicBool) -> String {
    run(cwd, &["rev-parse", "--abbrev-ref", "HEAD"], stopped)
        .map(|name| name.trim().to_owned())
        .unwrap_or_default()
}

/// The absolute top folder of the worktree; porcelain paths are relative to it.
pub fn root(repo: Repository<'_>, stopped: &AtomicBool) -> Result<String, String> {
    let root = repo.run(None, &["rev-parse", "--show-toplevel"], stopped)?;
    root.strip_suffix('\n')
        .filter(|root| Path::new(root).is_absolute() && !root.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or_else(|| "Working directory is unavailable.".into())
}

/// Changed files as absolute paths, for marking them in a file tree.
pub fn changed_paths(cwd: &str, stopped: &AtomicBool) -> Result<Vec<(String, Change)>, String> {
    directory(cwd)?;
    changed_paths_in(Repository::Local(cwd), stopped)
}

pub fn changed_paths_in(
    repo: Repository<'_>,
    stopped: &AtomicBool,
) -> Result<Vec<(String, Change)>, String> {
    let root = repo.run(None, &["rev-parse", "--show-toplevel"], stopped)?;
    let root = root
        .strip_suffix('\n')
        .ok_or("Working directory is unavailable.")?;
    if !Path::new(root).is_absolute() || root.chars().any(char::is_control) {
        return Err("Working directory is unavailable.".into());
    }
    let ignored = repo
        .run(
            Some(root),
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
    let ignored = ignored
        .split_terminator('\0')
        .filter(|path| valid_path(path.trim_end_matches('/')))
        .map(|path| Change {
            path: path.into(),
            group: "ignored".into(),
            status: "Ignored".into(),
            original: None,
        });
    let changes = match repo {
        Repository::Local(_) => snapshot(root, stopped)?.changes,
        Repository::Remote(target) => target.git_changes(stopped)?,
    };
    Ok(changes
        .into_iter()
        .chain(ignored)
        .map(|change| {
            (
                format!(
                    "{}/{}",
                    root.trim_end_matches('/'),
                    change.path.trim_end_matches('/')
                ),
                change,
            )
        })
        .collect())
}

#[cfg(test)]
#[path = "tests/basic.rs"]
mod ported_basic;

#[cfg(test)]
#[path = "tests/discard.rs"]
mod ported_discard;

#[cfg(test)]
#[path = "tests/filter.rs"]
mod ported_filter;
