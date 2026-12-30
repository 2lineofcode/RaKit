use super::{AtomicBool, Operation, Sides, Stage, UNREADABLE, git, line};
use std::{fs::File, io::Read, path::Path};

/// A small state file of the repository, `None` when absent.
fn state(root: &str, name: &str, stop: &AtomicBool) -> Result<Option<String>, String> {
    let path = git(root, &["rev-parse", "--git-path", name], 64 * 1024, stop)?;
    let path = String::from_utf8(path).map_err(|_| UNREADABLE)?;
    let path = Path::new(root).join(path.trim_end_matches('\n'));
    match File::open(path) {
        Ok(file) => {
            let mut text = String::new();
            file.take(64 * 1024)
                .read_to_string(&mut text)
                .map_err(|_| UNREADABLE)?;
            Ok(Some(text))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(UNREADABLE.into()),
    }
}

const STATES: [&str; 8] = [
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "REBASE_HEAD",
    "rebase-merge/onto",
    "rebase-merge/stopped-sha",
    "rebase-apply/onto",
    "rebase-apply/original-commit",
];

/// The state files of a running operation, joined to notice when it moves on.
pub(super) fn operation_state(root: &str, stop: &AtomicBool) -> Result<String, String> {
    let mut all = String::new();
    for name in STATES {
        if let Some(text) = state(root, name, stop)? {
            all.push_str(&format!("{name}={}\n", text.trim()));
        }
    }
    Ok(all)
}

pub(super) fn head(root: &str, stop: &AtomicBool) -> String {
    line(root, &["rev-parse", "--verify", "-q", "HEAD"], stop).unwrap_or_default()
}

/// `abc1234 subject` of a revision.
fn commit(root: &str, revision: &str, stop: &AtomicBool) -> String {
    line(root, &["log", "-1", "--format=%h %s", revision, "--"], stop)
        .unwrap_or_else(|| revision.chars().take(12).collect())
}

/// The branch at a commit, else the commit itself.
fn branch_at(root: &str, revision: &str, stop: &AtomicBool) -> String {
    line(
        root,
        &[
            "for-each-ref",
            "--count=1",
            "--points-at",
            revision,
            "--format=%(refname:short)",
            "refs/heads",
            "refs/remotes",
        ],
        stop,
    )
    .unwrap_or_else(|| commit(root, revision, stop))
}

pub(super) fn sides(root: &str, stop: &AtomicBool) -> Result<Sides, String> {
    let read = |name: &str| -> Result<Option<String>, String> {
        Ok(state(root, name, stop)?
            .map(|text| text.lines().next().unwrap_or_default().trim().to_owned())
            .filter(|text| !text.is_empty()))
    };
    let here = || {
        line(root, &["symbolic-ref", "--short", "-q", "HEAD"], stop)
            .unwrap_or_else(|| commit(root, "HEAD", stop))
    };
    for directory in ["rebase-merge", "rebase-apply"] {
        let Some(onto) = read(&format!("{directory}/onto"))? else {
            continue;
        };
        let original = match read(&format!("{directory}/stopped-sha"))? {
            Some(hash) => Some(hash),
            None => match read(&format!("{directory}/original-commit"))? {
                Some(hash) => Some(hash),
                None => read("REBASE_HEAD")?,
            },
        };
        let branch = read(&format!("{directory}/head-name"))?.unwrap_or_default();
        let branch = branch.trim_start_matches("refs/heads/");
        let mut incoming = original.map_or_else(String::new, |hash| commit(root, &hash, stop));
        if !branch.is_empty() && branch != "detached HEAD" {
            incoming = format!("{incoming} ({branch})");
        }
        return Ok(Sides {
            operation: Operation::Rebase,
            current: branch_at(root, &onto, stop),
            incoming,
        });
    }
    for (name, operation) in [
        ("MERGE_HEAD", Operation::Merge),
        ("CHERRY_PICK_HEAD", Operation::CherryPick),
        ("REVERT_HEAD", Operation::Revert),
    ] {
        if let Some(hash) = read(name)? {
            return Ok(Sides {
                operation,
                current: here(),
                incoming: if operation == Operation::Merge {
                    branch_at(root, &hash, stop)
                } else {
                    commit(root, &hash, stop)
                },
            });
        }
    }
    Ok(Sides {
        operation: Operation::Other,
        current: here(),
        incoming: String::new(),
    })
}

pub(super) fn stages(root: &str, path: &str, stop: &AtomicBool) -> Result<String, String> {
    let output = git(root, &["ls-files", "-u", "-z", "--", path], 64 * 1024, stop)?;
    String::from_utf8(output).map_err(|_| UNREADABLE.into())
}

/// `mode oid stage\tpath`, NUL separated.
pub(super) fn parse_stages(text: &str, path: &str) -> Result<[Option<Stage>; 3], String> {
    let mut all: [Option<Stage>; 3] = Default::default();
    for record in text.split_terminator('\0') {
        let (info, name) = record.split_once('\t').ok_or(UNREADABLE)?;
        // A directory conflict lists files below the path.
        if name != path {
            continue;
        }
        let mut info = info.split(' ');
        let mode = info.next().and_then(|m| u32::from_str_radix(m, 8).ok());
        let oid = info
            .next()
            .filter(|oid| crate::git::history::valid_hash(oid))
            .map(str::to_owned);
        let slot = info
            .next()
            .and_then(|stage| stage.parse::<usize>().ok())
            .filter(|stage| (1..=3).contains(stage));
        let (Some(mode), Some(oid), Some(slot)) = (mode, oid, slot) else {
            return Err(UNREADABLE.into());
        };
        all[slot - 1] = Some(Stage { mode, oid });
    }
    Ok(all)
}
