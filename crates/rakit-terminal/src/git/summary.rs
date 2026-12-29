use super::{
    model::{LineCounts, Summary},
    run, snapshot, valid_path,
};
use std::{collections::HashSet, sync::atomic::AtomicBool};

pub fn line_counts(text: &str) -> Result<LineCounts, String> {
    if !text.is_empty() && !text.ends_with('\0') {
        return Err("Incomplete Git line counts.".into());
    }
    let mut counts = LineCounts {
        added: 0,
        removed: 0,
    };
    for record in text.split_terminator('\0') {
        let mut fields = record.splitn(3, '\t');
        let added = fields.next().ok_or("Invalid Git line counts.")?;
        let removed = fields.next().ok_or("Invalid Git line counts.")?;
        if !fields.next().is_some_and(valid_path) {
            return Err("Invalid Git file path.".into());
        }
        if added == "-" && removed == "-" {
            continue;
        }
        let parse = |value: &str| value.parse::<u64>().map_err(|_| "Invalid Git line count.");
        counts.added = counts
            .added
            .checked_add(parse(added)?)
            .ok_or("Git line count overflow.")?;
        counts.removed = counts
            .removed
            .checked_add(parse(removed)?)
            .ok_or("Git line count overflow.")?;
    }
    Ok(counts)
}

/// Linked worktrees keep their index and HEAD outside the checkout.
pub fn watch_paths(cwd: &str, stopped: &AtomicBool) -> Option<(String, String)> {
    let paths = run(
        cwd,
        &["rev-parse", "--show-toplevel", "--absolute-git-dir"],
        stopped,
    )
    .ok()?;
    let (root, git) = paths.strip_suffix('\n')?.split_once('\n')?;
    [root, git]
        .iter()
        .all(|path| std::path::Path::new(path).is_absolute() && !path.chars().any(char::is_control))
        .then(|| (root.into(), git.into()))
}

/// Git excludes directories with tracked entries from this result, even after add -f.
pub fn ignored_outputs(root: &str, stopped: &AtomicBool) -> Vec<std::path::PathBuf> {
    // check-ignore rejects literal pathspec magic. Only pass fixed directory names.
    run(
        root,
        &[
            "--no-literal-pathspecs",
            "check-ignore",
            "--",
            "target/",
            "node_modules/",
            "build/",
            "dist/",
            ".next/",
            ".gradle/",
            ".venv/",
        ],
        stopped,
    )
    .unwrap_or_default()
    .lines()
    .map(|name| std::path::Path::new(root).join(name))
    .collect()
}

pub fn inspect(cwd: &str, stopped: &AtomicBool) -> Result<Summary, String> {
    let branch = run(
        cwd,
        &["symbolic-ref", "--quiet", "--short", "HEAD"],
        stopped,
    )
    .or_else(|_| run(cwd, &["rev-parse", "--short", "HEAD"], stopped))?;
    let branch = branch.trim_end_matches('\n');
    if branch.is_empty() || branch.len() > 256 || branch.chars().any(char::is_control) {
        return Err("Unsupported Git reference.".into());
    }
    let status = snapshot(cwd, stopped)?;
    let files = status
        .changes
        .iter()
        .map(|change| &change.path)
        .collect::<HashSet<_>>()
        .len();
    // Compare the final worktree with HEAD so staged/unstaged edits are not counted twice.
    // Unborn HEAD, output limits and failed reads leave line counts unavailable.
    let lines = run(
        cwd,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--no-renames",
            "--ignore-submodules=all",
            "--numstat",
            "-z",
            "HEAD",
            "--",
        ],
        stopped,
    )
    .and_then(|text| line_counts(&text))
    .ok();
    Ok(Summary {
        branch: branch.into(),
        files,
        lines,
    })
}

// Remote status uses the same NUL-delimited path validation as local Git.
pub fn remote(text: &str) -> Result<Summary, String> {
    let (header, status) = text
        .split_once('\0')
        .ok_or("Incomplete Git status output.")?;
    let branch = header
        .strip_prefix("## ")
        .ok_or("Unsupported Git reference.")?;
    let branch = branch
        .strip_prefix("No commits yet on ")
        .or_else(|| branch.strip_prefix("Initial commit on "))
        .unwrap_or(branch);
    let branch = branch
        .split("...")
        .next()
        .unwrap_or(branch)
        .split(" [")
        .next()
        .unwrap_or(branch);
    if branch.is_empty() || branch.len() > 256 || branch.chars().any(char::is_control) {
        return Err("Unsupported Git reference.".into());
    }
    let status = super::status::parse(status)?;
    let files = status
        .changes
        .iter()
        .map(|change| &change.path)
        .collect::<HashSet<_>>()
        .len();
    Ok(Summary {
        branch: branch.into(),
        files,
        lines: None,
    })
}

#[cfg(test)]
#[path = "tests/summary.rs"]
mod ported_tests;
