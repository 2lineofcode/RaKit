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
