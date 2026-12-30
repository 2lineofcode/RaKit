//! Resolving one unmerged file of a local repository.
//!
//! The versions come from the index stages, never from the markers alone, and are
//! merged with Git's built-in `merge-file`, so no configured merge driver runs.
//! Every write first checks that HEAD, the operation, the stages and the file are
//! still what `load` saw. Nothing here commits, continues or aborts an operation.

mod load;
mod merge;
mod repository;
mod worktree;
mod write;

use super::conflict_text::Document;
use crate::process_wait::collect_child;
pub use load::{compare, load};
use std::{
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    sync::atomic::AtomicBool,
    time::Duration,
};
pub use write::{save, stage, take, verify};

/// Larger files are resolved by choosing a whole version.
pub const TEXT_LIMIT: usize = 512 * 1024;
const LINE_LIMIT: usize = 20_000;
/// The largest file a whole-version choice reads or writes.
const FILE_LIMIT: usize = 64 * 1024 * 1024;

pub const STALE: &str =
    "The repository or file changed outside RaKit. Reload the conflict before saving.";
const UNREADABLE: &str = "Unable to read the Git conflict.";
const UNSAFE: &str = "The file path leads through a link or is not a regular file.";
const WRITE: &str = "Unable to write the resolved file. It was not changed.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    BothModified,
    BothAdded,
    DeletedByCurrent,
    DeletedByIncoming,
    BothDeleted,
    AddedByCurrent,
    AddedByIncoming,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Merge,
    Rebase,
    CherryPick,
    Revert,
    /// A stash application or another command that leaves no state file.
    Other,
}

/// What the two sides are, in the words of the running operation.
#[derive(Clone, Debug, PartialEq)]
pub struct Sides {
    pub operation: Operation,
    /// The branch or commit "current" refers to.
    pub current: String,
    /// The branch or commit "incoming" refers to.
    pub incoming: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Version {
    Missing,
    Text(String),
    Binary,
    TooLarge,
    Link,
    Submodule,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Submodule,
    Link,
    NotAFile,
    TooLarge,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Form {
    /// Both sides are text: edit a result.
    Text,
    /// Only a whole version, or deleting the file, resolves it.
    Choose,
    Unsupported(Why),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Current,
    Incoming,
    /// Stage the file as it is on disk.
    Working,
    Delete,
}

#[derive(Clone, Debug, PartialEq)]
struct Stage {
    mode: u32,
    oid: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum OnDisk {
    Missing,
    File {
        mode: u32,
        len: u64,
        hash: u64,
    },
    /// A link, a directory, or anything else RaKit will not write over.
    Other,
}

#[derive(Clone, Debug, PartialEq)]
struct Snapshot {
    head: String,
    operation: String,
    stages: String,
    file: OnDisk,
}

/// One unmerged file as it was when `load` read it.
#[derive(Clone)]
pub struct Conflict {
    pub root: String,
    pub path: String,
    pub kind: Kind,
    pub sides: Sides,
    /// Base, current and incoming.
    pub versions: [Version; 3],
    pub form: Form,
    /// The result to start editing from, for `Form::Text`.
    pub result: Document,
    /// The merge of the three versions, offered when `result` is the edited file.
    pub rebuilt: Option<Document>,
    /// The file differs from what Git's own merge wrote.
    pub edited: bool,
    /// A merge driver is configured for the path. RaKit does not run it.
    pub driver: bool,
    /// The text of the file on disk, when it is text.
    pub working: Option<String>,
    stages: [Option<Stage>; 3],
    unique: bool,
    snapshot: Snapshot,
}

impl Conflict {
    /// The whole-file resolutions that apply.
    pub fn picks(&self) -> Vec<Pick> {
        if matches!(self.form, Form::Unsupported(_)) {
            return Vec::new();
        }
        let mut picks = Vec::new();
        if matches!(self.snapshot.file, OnDisk::File { .. }) {
            picks.push(Pick::Working);
        }
        if self.stages[1].is_some() {
            picks.push(Pick::Current);
        }
        if self.stages[2].is_some() {
            picks.push(Pick::Incoming);
        }
        if self.stages[1].is_none() || self.stages[2].is_none() {
            picks.push(Pick::Delete);
        }
        picks
    }

    /// The file holds content of its own, which choosing a version would replace.
    pub fn working_is_unique(&self) -> bool {
        self.unique
    }
}

/// A Git command's status and raw output, bounded and cancellable.
fn exec(
    mut command: Command,
    limit: usize,
    stop: &AtomicBool,
) -> Result<(Option<i32>, Vec<u8>), String> {
    command
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let child = command.spawn().map_err(|_| UNREADABLE)?;
    // Clean and smudge filters are grandchildren; they end with the request.
    struct Group(u32);
    impl Drop for Group {
        fn drop(&mut self) {
            unsafe {
                libc::kill(-(self.0 as i32), libc::SIGKILL);
            }
        }
    }
    let _group = Group(child.id());
    let output = collect_child(child, stop, Duration::from_secs(60), [limit, 64 * 1024])
        .map_err(|_| "Git inspection failed or exceeded its limit.")?;
    Ok((output.status.code(), output.stdout))
}

fn git(root: &str, args: &[&str], limit: usize, stop: &AtomicBool) -> Result<Vec<u8>, String> {
    let mut command = super::command(root);
    command.args(args);
    match exec(command, limit, stop)? {
        (Some(0), output) => Ok(output),
        _ => Err(UNREADABLE.into()),
    }
}

/// One line of output, or nothing when the command fails.
fn line(root: &str, args: &[&str], stop: &AtomicBool) -> Option<String> {
    let output = git(root, args, 64 * 1024, stop).ok()?;
    let text = String::from_utf8_lossy(&output);
    let line = text.lines().next().unwrap_or_default().trim();
    (!line.is_empty()).then(|| line.chars().filter(|c| !c.is_control()).take(120).collect())
}

#[cfg(test)]
#[path = "tests/conflict.rs"]
mod tests;
