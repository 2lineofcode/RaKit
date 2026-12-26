use super::{branches, command, history::valid_hash, run};
use serde::Deserialize;
use std::{
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub action: String,
    reference: String,
    hash: String,
    name: String,
    #[serde(default)]
    checkout: bool,
    #[serde(default)]
    force: bool,
    #[serde(default)]
    target_reference: String,
    #[serde(default)]
    target_hash: String,
}

impl Request {
    pub fn validate(&self) -> Result<(), String> {
        let request = self;
        if !matches!(
            request.action.as_str(),
            "pull" | "push" | "rename" | "delete" | "checkout" | "create" | "merge"
        ) || !valid_hash(&request.hash)
            || !(request.reference.starts_with("refs/heads/")
                || matches!(request.action.as_str(), "create" | "merge")
                    && request.reference.starts_with("refs/remotes/"))
            || request.reference.len() > 1024
            || request.reference.chars().any(char::is_control)
            || request.target_reference.len() > 1024
            || request.target_reference.chars().any(char::is_control)
            || request.action == "merge"
                && (!request.target_reference.starts_with("refs/heads/")
                    || !valid_hash(&request.target_hash))
            || request.action != "merge"
                && (!request.target_reference.is_empty() || !request.target_hash.is_empty())
            || request.checkout && request.action != "create"
            || request.force && request.action != "delete"
            || request.name.len() > 256
            || request.name.chars().any(char::is_control)
        {
            return Err("Invalid Git branch action.".into());
        }
        Ok(())
    }
    pub fn fragment(&self) -> Result<String, String> {
        self.validate()?;
        if self.reference.contains(':')
            || self.name.contains(':')
            || self.target_reference.contains(':')
        {
            return Err("Invalid Git branch action.".into());
        }
        let action = if self.checkout {
            "create-checkout"
        } else if self.force {
            "delete-force"
        } else {
            &self.action
        };
        let value = if self.action == "merge" {
            format!("{}:{}", self.target_reference, self.target_hash)
        } else {
            self.name.clone()
        };
        let fragment = format!("{}:{}:{}:{}", action, self.hash, self.reference, value);
        // shortcut: keep the existing 256-byte SSH channel bound; extend its protocol for longer branch names.
        if fragment.len() > 256 {
            return Err("This remote branch action exceeds the input limit.".into());
        }
        Ok(fragment)
    }
}

pub fn remote_result(text: &str) -> Result<(), String> {
    let code = text
        .strip_prefix("branch-action-v1\n")
        .and_then(|value| value.strip_suffix('\n'))
        .ok_or(
            "Remote branch actions require an idle integrated SSH shell. Reconnect older sessions.",
        )?;
    match code {
        "ok" => Ok(()),
        "ongoing" => Err("Finish or abort the existing Git operation in the Terminal first.".into()),
        "merge-target" => Err("Current branch changed. Refresh branches and confirm the merge again.".into()),
        "merge-dirty" => Err("Commit or stash working tree changes before merging.".into()),
        "invalid" => Err("Remote branch actions require an idle integrated SSH shell. Reconnect older sessions.".into()),
        "worktree" => Err("Branch is checked out in another worktree. Switch that worktree to another branch before deleting.".into()),
        "unmerged" => Err("Branch has unmerged commits. Merge or preserve them before deleting.".into()),
        "current" => Err("Cannot delete the current branch.".into()),
        "stale" => Err("Branch changed. Refresh branches before trying again.".into()),
        "name" => Err("Enter a valid branch name up to 256 bytes.".into()),
        "pull-current" => Err("Pull is available only for the current branch.".into()),
        "upstream" => Err("Configure an upstream branch before pulling or pushing.".into()),
        "dirty" => Err("Commit or stash working tree changes before pulling.".into()),
        _ => Err("Git action did not finish normally. Refresh before trying again.".into()),
    }
}

pub const MERGE_CONFLICT: &str =
    "Merge has conflicts. Resolve them in the Terminal, then commit or abort the merge.";
pub const MERGE_FAILED: &str = "Merge failed or did not finish normally. Refresh and inspect the repository before trying again.";

pub fn apply(cwd: &str, request: &Request, stopped: &AtomicBool) -> Result<(), String> {
    request.validate()?;
    let started = Instant::now();
    let branch = branches::list(super::Repository::Local(cwd), stopped)?
        .into_iter()
        .find(|branch| branch.reference == request.reference && branch.hash == request.hash)
        .ok_or("Branch changed. Refresh branches before trying again.")?;
    let paths = run(
        cwd,
        &[
            "rev-parse",
            "--git-path",
            "MERGE_HEAD",
            "--git-path",
            "CHERRY_PICK_HEAD",
            "--git-path",
            "REVERT_HEAD",
            "--git-path",
            "rebase-merge",
            "--git-path",
            "rebase-apply",
            "--git-path",
            "sequencer",
        ],
        stopped,
    )?;
    let paths: Vec<_> = paths.lines().collect();
    if paths.len() != 6 || paths.iter().any(|path| path.is_empty()) {
        return Err("Unable to read Git changes. Refresh and try again.".into());
    }
    if paths
        .iter()
        .any(|path| std::path::Path::new(cwd).join(path).exists())
    {
        return Err("Finish or abort the existing Git operation in the Terminal first.".into());
    }
    let mut args: Vec<String> = Vec::new();
    match request.action.as_str() {
        "rename" | "create" => {
            if request.name.is_empty()
                || request.name.starts_with('-')
                || run(
                    cwd,
                    &["check-ref-format", &format!("refs/heads/{}", request.name)],
                    stopped,
                )
                .is_err()
            {
                return Err("Enter a valid branch name up to 256 bytes.".into());
            }
            if request.action == "create" && request.checkout {
                args.extend([
                    "switch".into(),
                    "--create".into(),
                    request.name.clone(),
                    "--no-track".into(),
                    "--no-guess".into(),
                    "--no-recurse-submodules".into(),
                    "--no-overwrite-ignore".into(),
                    "--".into(),
                    branch.hash,
                ]);
            } else if request.action == "create" {
                args.extend([
                    "branch".into(),
                    "--no-track".into(),
                    "--".into(),
                    request.name.clone(),
                    branch.hash,
                ]);
            } else {
                args.extend([
                    "branch".into(),
                    "-m".into(),
                    "--".into(),
                    branch.name,
                    request.name.clone(),
                ]);
            }
        }
        "merge" => {
            let target = run(cwd, &["symbolic-ref", "--quiet", "HEAD"], stopped)?;
            let head = run(cwd, &["rev-parse", "--verify", "HEAD"], stopped)?;
            if target.trim_end() != request.target_reference
                || head.trim_end() != request.target_hash
                || branch.reference == request.target_reference
            {
                return remote_result("branch-action-v1\nmerge-target\n");
            }
            if !run(
                cwd,
                &["status", "--porcelain", "--untracked-files=normal"],
                stopped,
            )?
            .is_empty()
            {
                return remote_result("branch-action-v1\nmerge-dirty\n");
            }
            args.extend([
                "merge".into(),
                "--no-edit".into(),
                "--no-autostash".into(),
                "--ff".into(),
                "--no-squash".into(),
                "--no-overwrite-ignore".into(),
                "--".into(),
                branch.hash,
            ]);
        }
        "checkout" => {
            args.extend([
                "switch".into(),
                "--no-guess".into(),
                "--no-recurse-submodules".into(),
                "--no-overwrite-ignore".into(),
                "--".into(),
                branch.name,
            ]);
        }
        "delete" => {
            if branch.current {
                return Err("Cannot delete the current branch.".into());
            }
            let worktrees = run(cwd, &["worktree", "list", "--porcelain"], stopped)?;
            if worktrees
                .lines()
                .any(|line| line.strip_prefix("branch ") == Some(&branch.reference))
            {
                return remote_result("branch-action-v1\nworktree\n");
            }
            args.extend([
                "branch".into(),
                if request.force {
                    "-D".into()
                } else {
                    "-d".into()
                },
                "--".into(),
                branch.name,
            ]);
        }
        action => {
            if action == "pull" && !branch.current {
                return Err("Pull is available only for the current branch.".into());
            }
            // Resolve the selected branch's upstream explicitly; never use push.default or force.
            let upstream = run(
                cwd,
                &[
                    "for-each-ref",
                    "--format=%(upstream:remotename)%00%(upstream:remoteref)",
                    &branch.reference,
                ],
                stopped,
            )?;
            let fields: Vec<_> = upstream.trim_end_matches('\n').split('\0').collect();
            if fields.len() != 2
                || fields[0].is_empty()
                || fields[0].starts_with('-')
                || !fields[1].starts_with("refs/heads/")
                || upstream
                    .chars()
                    .any(|c| c.is_control() && c != '\0' && c != '\n')
            {
                return Err("Configure an upstream branch before pulling or pushing.".into());
            }
            if action == "pull" {
                if !run(
                    cwd,
                    &["status", "--porcelain", "--untracked-files=normal"],
                    stopped,
                )?
                .is_empty()
                {
                    return Err("Commit or stash working tree changes before pulling.".into());
                }
                let mut fetch = command(cwd);
                fetch
                    .args([
                        "fetch",
                        "--no-tags",
                        "--no-recurse-submodules",
                        "--",
                        fields[0],
                        fields[1],
                    ])
                    .env("GIT_TERMINAL_PROMPT", "0");
                let fetched = crate::process_wait::run_prepared(
                    fetch,
                    stopped,
                    Duration::from_secs(60).saturating_sub(started.elapsed()),
                )
                .map_err(|_| "Git action did not finish normally. Refresh before trying again.")?;
                if !fetched.success {
                    return Err(
                        "Pull failed. Check access and upstream before trying again.".into(),
                    );
                }
                let tip = run(cwd, &["rev-parse", "--verify", "FETCH_HEAD"], stopped)?;
                if !super::history::valid_hash(tip.trim_end())
                    || run(cwd, &["symbolic-ref", "--quiet", "HEAD"], stopped)?.trim_end()
                        != request.reference
                    || run(cwd, &["rev-parse", "HEAD"], stopped)?.trim_end() != request.hash
                {
                    return Err("Branch changed. Refresh branches before trying again.".into());
                }
                args.extend([
                    "merge".into(),
                    "--ff-only".into(),
                    "--no-edit".into(),
                    "--no-autostash".into(),
                    "--no-overwrite-ignore".into(),
                    "--".into(),
                    tip.trim_end().into(),
                ]);
            } else {
                args.extend([
                    "push".into(),
                    "--no-follow-tags".into(),
                    "--no-mirror".into(),
                    "--recurse-submodules=no".into(),
                    "--".into(),
                    fields[0].into(),
                    format!("{}:{}", request.hash, fields[1]),
                ]);
            }
        }
    }
    let mut process = command(cwd);
    process.args(&args).env("GIT_TERMINAL_PROMPT", "0");
    let output = crate::process_wait::run_prepared(
        process,
        stopped,
        Duration::from_secs(60).saturating_sub(started.elapsed()),
    )
    .map_err(|_| "Git action did not finish normally. Refresh before trying again.")?;
    if !output.success {
        if request.action == "merge" {
            if super::status::snapshot(cwd, stopped).is_ok_and(|snapshot| {
                snapshot
                    .changes
                    .iter()
                    .any(|file| file.group == "conflicts")
            }) {
                return Err(MERGE_CONFLICT.into());
            }
            return Err(MERGE_FAILED.into());
        }
        if request.action == "delete" && output.stderr.contains("not fully merged") {
            return remote_result("branch-action-v1\nunmerged\n");
        }
        return Err(match request.action.as_str() {
            "delete" => "Unable to delete branch. It may be unmerged or in use by a worktree.",
            "checkout" => "Unable to checkout branch. Preserve conflicting changes and check whether another worktree is using it.",
            "create" if request.checkout => "Unable to create and checkout branch. Preserve conflicting changes and choose an unused name.",
            "create" => "Unable to create branch. The name may already exist.",
            "rename" => "Unable to rename branch. The name may already exist or the branch is in use.",
            "pull" => "Pull failed. Check access and upstream; divergent branches require manual resolution.",
            _ => "Push failed. Check access and upstream; non-fast-forward updates are rejected.",
        }.into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/branch_actions.rs"]
mod ported_tests;
