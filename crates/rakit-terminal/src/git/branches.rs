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

#[derive(Clone, Debug, PartialEq)]
pub struct Worktree {
    pub path: String,
    pub branch: Option<String>,
    pub head: String,
    pub main: bool,
    pub current: bool,
    pub locked: bool,
    pub missing: bool,
    pub bare: bool,
}

impl Worktree {
    pub fn removable(&self) -> bool {
        self.branch.is_some()
            && !self.main
            && !self.current
            && !self.locked
            && !self.missing
            && !self.bare
    }

    pub fn checked_path(&self, cwd: &str, stop: &AtomicBool) -> Result<std::path::PathBuf, String> {
        if self.bare || self.missing || !worktrees(cwd, stop)?.contains(self) {
            return Err("Worktree changed or unavailable. Refresh and try again.".into());
        }
        super::directory(&self.path)?;
        let root = super::run(&self.path, &["rev-parse", "--show-toplevel"], stop)?;
        let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        if root.strip_suffix('\n') != Some(self.path.as_str())
            || super::run(&self.path, &common, stop)? != super::run(cwd, &common, stop)?
        {
            return Err("Worktree changed or unavailable. Refresh and try again.".into());
        }
        Ok(self.path.clone().into())
    }

    pub fn remove(&self, cwd: &str, stop: &AtomicBool) -> Result<(), String> {
        if !self.removable() {
            return Err("This worktree is protected.".into());
        }
        self.checked_path(cwd, stop)?;
        // Git can delete ignored files such as .env even without --force.
        let changes = super::run(
            &self.path,
            &[
                "status",
                "--porcelain",
                "--ignored",
                "--untracked-files=normal",
                "--ignore-submodules=none",
            ],
            stop,
        )?;
        if !changes.is_empty() {
            return Err("Move or save all changes, untracked and ignored files first.".into());
        }
        super::run(cwd, &["worktree", "remove", "--", &self.path], stop)
            .map_err(|_| "Could not remove worktree. Refresh and check its status.".to_owned())?;
        Ok(())
    }
}

pub fn worktrees(cwd: &str, stop: &AtomicBool) -> Result<Vec<Worktree>, String> {
    super::directory(cwd)?;
    let root = super::run(cwd, &["rev-parse", "--show-toplevel"], stop)?;
    let output =
        super::run(cwd, &["worktree", "list", "--porcelain", "-z"], stop).or_else(|_| {
            // Git 2.34 lacks -z. Reject ambiguous records before using line separators.
            let text = super::run(cwd, &["worktree", "list", "--porcelain"], stop)?;
            for record in text.split("\n\n").filter(|record| !record.is_empty()) {
                let mut lines = record.split('\n');
                if !lines
                    .next()
                    .is_some_and(|line| line.starts_with("worktree /"))
                    || !lines
                        .next()
                        .is_some_and(|line| line == "bare" || line.starts_with("HEAD "))
                    || lines.any(|line| {
                        !matches!(
                            line.split(' ').next(),
                            Some("branch" | "detached" | "locked" | "prunable")
                        )
                    })
                {
                    return Err("Invalid worktree list.".to_owned());
                }
            }
            Ok(text.replace('\n', "\0"))
        })?;
    let mut rows = Vec::new();
    for record in output.split("\0\0").filter(|s| !s.is_empty()) {
        let mut fields = record.split('\0');
        let path = fields
            .next()
            .and_then(|s| s.strip_prefix("worktree "))
            .ok_or("Invalid worktree list.")?;
        if rows.len() >= 500
            || path.len() > 8192
            || !std::path::Path::new(path).is_absolute()
            || path.chars().any(char::is_control)
        {
            return Err("Unsupported worktree list.".into());
        }
        let mut row = Worktree {
            path: path.into(),
            main: rows.is_empty(),
            current: root.strip_suffix('\n') == Some(path),
            branch: None,
            head: String::new(),
            locked: false,
            missing: false,
            bare: false,
        };
        for field in fields {
            match field.split_once(' ').unwrap_or((field, "")) {
                ("HEAD", hash) => row.head = hash.into(),
                ("branch", name) => {
                    row.branch = Some(name.trim_start_matches("refs/heads/").into())
                }
                ("locked", _) => row.locked = true,
                ("prunable", _) => row.missing = true,
                ("bare", _) => row.bare = true,
                _ => {}
            }
        }
        rows.push(row);
    }
    Ok(rows)
}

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
    let rows = worktrees(cwd, &stop).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].main && rows[0].current);
    assert!(rows[0].remove(cwd, &stop).is_err());
    let linked = &rows[1];
    assert_eq!(linked.checked_path(cwd, &stop).unwrap(), dest);
    assert!(linked.remove(dest.to_str().unwrap(), &stop).is_err());
    super::run(cwd, &["worktree", "lock", linked.path.as_str()], &stop).unwrap();
    assert!(linked.remove(cwd, &stop).is_err());
    super::run(cwd, &["worktree", "unlock", linked.path.as_str()], &stop).unwrap();
    std::fs::write(repo.join(".git/info/exclude"), ".env\n").unwrap();
    std::fs::write(dest.join(".env"), "fixture").unwrap();
    assert!(linked.remove(cwd, &stop).is_err());
    assert!(dest.join(".env").exists());
    std::fs::remove_file(dest.join(".env")).unwrap();
    std::fs::write(dest.join("untracked"), "fixture").unwrap();
    assert!(linked.remove(cwd, &stop).is_err());
    std::fs::remove_file(dest.join("untracked")).unwrap();
    std::fs::write(dest.join("staged"), "fixture").unwrap();
    super::run(dest.to_str().unwrap(), &["add", "staged"], &stop).unwrap();
    assert!(linked.remove(cwd, &stop).is_err());
    super::run(dest.to_str().unwrap(), &["rm", "-f", "staged"], &stop).unwrap();
    linked.remove(cwd, &stop).unwrap();
    assert!(!dest.exists());
    assert_eq!(worktrees(cwd, &stop).unwrap().len(), 1);
    super::run(cwd, &["show-ref", "--verify", "refs/heads/task-a"], &stop).unwrap();
    assert!(agent_worktree(cwd, "task-a", &stop).is_err());
}
