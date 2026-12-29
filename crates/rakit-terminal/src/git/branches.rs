use super::{Repository, history::valid_hash};
use serde::Serialize;
use std::sync::atomic::AtomicBool;

pub const FORMAT: &str = "--format=%(refname)%00%(objectname)%00%(HEAD)%00%(symref)";
#[derive(Debug, Serialize, Clone)]
pub struct Branch {
    pub reference: String,
    pub name: String,
    pub hash: String,
    pub current: bool,
    pub remote: bool,
}

pub fn parse(text: &str) -> Result<Vec<Branch>, String> {
    if text.len() > 256 * 1024 || (!text.is_empty() && !text.ends_with('\n')) {
        return Err("Unsupported Git branch list.".into());
    }
    let mut branches = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if index >= 500 {
            return Err("Git branch list exceeds 500 references.".into());
        }
        let fields: Vec<_> = line.split('\0').collect();
        if fields.len() != 4 || !valid_hash(fields[1]) || !matches!(fields[2], "*" | " " | "") {
            return Err("Unsupported Git branch list.".into());
        }
        let (name, remote) = if let Some(name) = fields[0].strip_prefix("refs/heads/") {
            (name, false)
        } else if let Some(name) = fields[0].strip_prefix("refs/remotes/") {
            (name, true)
        } else {
            return Err("Unsupported Git branch list.".into());
        };
        if name.is_empty()
            || fields[0].len() > 1024
            || fields[0]
                .chars()
                .chain(fields[3].chars())
                .any(char::is_control)
            || branches
                .iter()
                .any(|branch: &Branch| branch.reference == fields[0])
        {
            return Err("Unsupported Git branch list.".into());
        }
        // Symbolic remote HEAD aliases are already represented by their actual branch.
        if !fields[3].is_empty() {
            continue;
        }
        branches.push(Branch {
            reference: fields[0].into(),
            name: name.into(),
            hash: fields[1].into(),
            current: fields[2] == "*",
            remote,
        });
    }
    Ok(branches)
}

pub fn list(repo: Repository, stopped: &AtomicBool) -> Result<Vec<Branch>, String> {
    parse(&repo.run(
        None,
        &[
            "for-each-ref",
            "--count=501",
            "--sort=refname",
            FORMAT,
            "refs/heads/",
            "refs/remotes/",
        ],
        stopped,
    )?)
}

#[cfg(test)]
#[path = "tests/branches.rs"]
mod ported_tests;

/// Create a new sibling checkout from HEAD without touching the original index.
pub fn agent_worktree(
    cwd: &str,
    name: &str,
    stop: &AtomicBool,
) -> Result<std::path::PathBuf, String> {
    super::directory(cwd)?;
    if name.is_empty()
        || name.len() > 100
        || name.starts_with(['-', '.'])
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        || super::run(cwd, &["check-ref-format", "--branch", name], stop).is_err()
    {
        return Err(
            "Use a short branch name with letters, numbers, dots, underscores or hyphens.".into(),
        );
    }
    let root = super::run(cwd, &["rev-parse", "--show-toplevel"], stop)?;
    let root = root.strip_suffix('\n').ok_or("Invalid working tree.")?;
    super::directory(root)?;
    let path = std::path::PathBuf::from(format!("{root}-{name}"));
    if path.as_os_str().len() > 4096 || path.symlink_metadata().is_ok() {
        return Err("The worktree destination is unavailable.".into());
    }
    let mut command = super::command(cwd);
    command
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "worktree",
            "add",
            "-b",
            name,
            "--",
        ])
        .arg(&path)
        .arg("HEAD");
    let output =
        crate::process_wait::run_prepared(command, stop, std::time::Duration::from_secs(60))
            .map_err(
                |_| "Worktree creation interrupted. Check git worktree list before retrying.",
            )?;
    if !output.success {
        return Err("Could not create the worktree. Check the branch name and destination.".into());
    }
    Ok(path)
}

#[test]
fn agent_worktree_is_a_separate_checkout_and_never_reuses_a_destination() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("project");
    std::fs::create_dir(&repo).unwrap();
    let cwd = repo.to_str().unwrap();
    let stop = AtomicBool::new(false);
    for args in [
        vec!["init", "-q"],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "fixture",
        ],
    ] {
        super::run(cwd, &args, &stop).unwrap();
    }
    for name in ["../outside", "-f", "a..b", ".", "foo/bar", "foo\n"] {
        assert!(agent_worktree(cwd, name, &stop).is_err());
    }
    let dest = agent_worktree(cwd, "task-a", &stop).unwrap();
    assert_eq!(
        dest,
        repo.canonicalize()
            .unwrap()
            .with_file_name("project-task-a")
    );
    assert_eq!(
        super::run(dest.to_str().unwrap(), &["branch", "--show-current"], &stop)
            .unwrap()
            .trim(),
        "task-a"
    );
    assert!(agent_worktree(cwd, "task-a", &stop).is_err());
}
