//! Resolving one unmerged file of a local repository.
//!
//! The versions come from the index stages, never from the markers alone, and are
//! merged with Git's built-in `merge-file`, so no configured merge driver runs.
//! Every write first checks that HEAD, the operation, the stages and the file are
//! still what `load` saw. Nothing here commits, continues or aborts an operation.

use super::conflict_text::{Block, Document, Region, marked};
use crate::process_wait::collect_child;
use std::{
    ffi::{CStr, CString},
    fs::File,
    hash::{DefaultHasher, Hash, Hasher},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    path::{Component, Path},
    process::{Command, Stdio},
    sync::Arc,
    sync::atomic::AtomicBool,
    time::Duration,
};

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
fn operation_state(root: &str, stop: &AtomicBool) -> Result<String, String> {
    let mut all = String::new();
    for name in STATES {
        if let Some(text) = state(root, name, stop)? {
            all.push_str(&format!("{name}={}\n", text.trim()));
        }
    }
    Ok(all)
}

fn head(root: &str, stop: &AtomicBool) -> String {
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

fn sides(root: &str, stop: &AtomicBool) -> Result<Sides, String> {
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

fn stages(root: &str, path: &str, stop: &AtomicBool) -> Result<String, String> {
    let output = git(root, &["ls-files", "-u", "-z", "--", path], 64 * 1024, stop)?;
    String::from_utf8(output).map_err(|_| UNREADABLE.into())
}

/// `mode oid stage\tpath`, NUL separated.
fn parse_stages(text: &str, path: &str) -> Result<[Option<Stage>; 3], String> {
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
            .filter(|oid| super::history::valid_hash(oid))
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

// --- The file on disk, reached without following links ------------------------

struct Place {
    directory: File,
    name: CString,
}

fn c_name(part: &std::ffi::OsStr) -> Result<CString, String> {
    CString::new(part.as_encoded_bytes()).map_err(|_| UNSAFE.into())
}

fn open_at(directory: &File, name: &CStr, flags: i32, mode: u32) -> std::io::Result<File> {
    let fd = unsafe {
        libc::openat(
            directory.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            mode as libc::c_uint,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// The folder holding `path`, refusing any link on the way. `None` when a folder
/// is missing and `create` is off.
fn place(root: &str, path: &str, create: bool) -> Result<Option<Place>, String> {
    if !super::valid_path(path)
        || Path::new(path).components().any(
            |part| matches!(part, Component::Normal(name) if name.eq_ignore_ascii_case(".git")),
        )
    {
        return Err("Unsupported Git file path.".into());
    }
    let mut directory = File::open(root).map_err(|_| UNREADABLE)?;
    let mut parts: Vec<_> = Path::new(path).components().collect();
    let name = c_name(parts.pop().ok_or(UNSAFE)?.as_os_str())?;
    for part in parts {
        let part = c_name(part.as_os_str())?;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY;
        directory = match open_at(&directory, &part, flags, 0) {
            Ok(next) => next,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(None);
                }
                if unsafe { libc::mkdirat(directory.as_raw_fd(), part.as_ptr(), 0o777) } != 0 {
                    return Err(WRITE.into());
                }
                open_at(&directory, &part, flags, 0).map_err(|_| UNSAFE)?
            }
            Err(_) => return Err(UNSAFE.into()),
        };
    }
    Ok(Some(Place { directory, name }))
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

impl Place {
    /// The file's state, and its bytes up to `FILE_LIMIT`.
    fn read(&self) -> Result<(OnDisk, Vec<u8>), String> {
        use std::os::unix::fs::MetadataExt;
        let flags = libc::O_RDONLY | libc::O_NONBLOCK;
        let file = match open_at(&self.directory, &self.name, flags, 0) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok((OnDisk::Missing, Vec::new()));
            }
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
                return Ok((OnDisk::Other, Vec::new()));
            }
            Err(_) => return Err(UNREADABLE.into()),
        };
        let metadata = file.metadata().map_err(|_| UNREADABLE)?;
        if !metadata.is_file() || metadata.len() > FILE_LIMIT as u64 {
            return Ok((OnDisk::Other, Vec::new()));
        }
        let mut bytes = Vec::new();
        file.take(FILE_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| UNREADABLE)?;
        Ok((
            OnDisk::File {
                mode: metadata.mode() & 0o7777,
                len: bytes.len() as u64,
                hash: hash(&bytes),
            },
            bytes,
        ))
    }

    /// Replace the file in one step, only while it still is as `expected`.
    fn write(&self, bytes: &[u8], mode: u32, expected: OnDisk) -> Result<OnDisk, String> {
        let temporary = CString::new(format!(".rakit-resolve-{}", uuid::Uuid::new_v4().simple()))
            .map_err(|_| WRITE)?;
        let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL;
        let mut file = open_at(&self.directory, &temporary, flags, 0o600).map_err(|_| WRITE)?;
        let written = (|| {
            file.write_all(bytes).map_err(|_| WRITE)?;
            if unsafe { libc::fchmod(file.as_raw_fd(), mode as libc::mode_t) } != 0 {
                return Err(WRITE);
            }
            file.sync_all().map_err(|_| WRITE)?;
            // The last look before the rename.
            if self.read().map_err(|_| WRITE)?.0 != expected {
                return Err(STALE);
            }
            let directory = self.directory.as_raw_fd();
            let renamed = unsafe {
                libc::renameat(directory, temporary.as_ptr(), directory, self.name.as_ptr())
            };
            if renamed != 0 {
                return Err(WRITE);
            }
            Ok(())
        })();
        if let Err(error) = written {
            unsafe {
                libc::unlinkat(self.directory.as_raw_fd(), temporary.as_ptr(), 0);
            }
            return Err(error.into());
        }
        let _ = self.directory.sync_all();
        Ok(OnDisk::File {
            mode,
            len: bytes.len() as u64,
            hash: hash(bytes),
        })
    }
}

fn on_disk(root: &str, path: &str) -> Result<(OnDisk, Vec<u8>), String> {
    match place(root, path, false) {
        Ok(Some(place)) => place.read(),
        Ok(None) => Ok((OnDisk::Missing, Vec::new())),
        Err(error) if error == UNSAFE => Ok((OnDisk::Other, Vec::new())),
        Err(error) => Err(error),
    }
}

// --- Loading ------------------------------------------------------------------

fn text_of(bytes: Vec<u8>) -> Version {
    if bytes.len() > TEXT_LIMIT {
        return Version::TooLarge;
    }
    match String::from_utf8(bytes) {
        Ok(text) if text.contains('\0') => Version::Binary,
        Ok(text) if text.split('\n').count() > LINE_LIMIT => Version::TooLarge,
        Ok(text) => Version::Text(text),
        Err(_) => Version::Binary,
    }
}

/// A stage as it would be checked out: line endings and filters applied.
fn contents(
    root: &str,
    path: &str,
    oid: &str,
    limit: usize,
    stop: &AtomicBool,
) -> Result<Vec<u8>, String> {
    git(
        root,
        &["cat-file", "--filters", &format!("--path={path}"), oid],
        limit,
        stop,
    )
}

fn version(
    root: &str,
    path: &str,
    stage: Option<&Stage>,
    stop: &AtomicBool,
) -> Result<Version, String> {
    let Some(stage) = stage else {
        return Ok(Version::Missing);
    };
    match stage.mode {
        0o160000 => return Ok(Version::Submodule),
        0o120000 => return Ok(Version::Link),
        _ => {}
    }
    let size = line(root, &["cat-file", "-s", &stage.oid], stop)
        .and_then(|size| size.parse::<usize>().ok())
        .ok_or(UNREADABLE)?;
    if size > TEXT_LIMIT {
        return Ok(Version::TooLarge);
    }
    Ok(text_of(contents(root, path, &stage.oid, FILE_LIMIT, stop)?))
}

/// `git merge-file` over the three versions, with markers of `size` characters.
fn merge_file(
    texts: [&str; 3],
    size: usize,
    base_section: bool,
    stop: &AtomicBool,
) -> Result<String, String> {
    let directory = tempfile::tempdir().map_err(|_| UNREADABLE)?;
    let [base, ours, theirs] = texts;
    for (name, text) in [("base", base), ("ours", ours), ("theirs", theirs)] {
        std::fs::write(directory.path().join(name), text).map_err(|_| UNREADABLE)?;
    }
    let cwd = directory.path().to_str().ok_or(UNREADABLE)?;
    let mut command = super::command(cwd);
    let size = format!("--marker-size={size}");
    command.args(["merge-file", "-p", &size]);
    if base_section {
        command.arg("--diff3");
    }
    command.args(["-L", "ours", "-L", "base", "-L", "theirs"]);
    command.args(["ours", "base", "theirs"]);
    // The exit status counts the conflicts, up to 127.
    match exec(command, 4 * TEXT_LIMIT, stop)? {
        (Some(0..=127), output) => String::from_utf8(output).map_err(|_| UNREADABLE.into()),
        _ => Err(UNREADABLE.into()),
    }
}

/// Longer than any run of marker characters the versions hold themselves.
fn marker_size(texts: [&str; 3]) -> usize {
    let longest = texts
        .iter()
        .flat_map(|text| text.split('\n'))
        .filter_map(|line| {
            let mark = line.chars().next().filter(|c| "<=>|".contains(*c))?;
            Some(line.chars().take_while(|c| *c == mark).count())
        })
        .max()
        .unwrap_or(0);
    (longest + 1).max(16)
}

/// The result of merging the versions, every conflict marked in Git's usual way.
fn rebuild(texts: [&str; 3], stop: &AtomicBool) -> Result<Document, String> {
    let size = marker_size(texts);
    let merged = merge_file(texts, size, true, stop)?;
    let eol = if texts[1].contains("\r\n") || texts[2].contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let opens = |line: &str, mark: &str| {
        line.strip_prefix(&mark.repeat(size))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\r', '\n']))
    };
    let mut text = String::new();
    let mut regions = Vec::new();
    // The section being read: current, base, incoming.
    let mut block: Option<(usize, [String; 3])> = None;
    let mut lines = merged.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        match &mut block {
            None if opens(line, "<") => block = Some((0, Default::default())),
            None => text.push_str(line),
            Some((section, _)) if opens(line, "|") => *section = 1,
            Some((section, _)) if opens(line, "=") => *section = 2,
            Some((section, parts)) if !opens(line, ">") => parts[*section].push_str(line),
            Some(_) => {
                let (_, mut parts) = block.take().ok_or(UNREADABLE)?;
                // merge-file ends a side that lacks its newline; undo that.
                if lines.peek().is_none() {
                    for (part, source) in parts.iter_mut().zip([texts[1], texts[0], texts[2]]) {
                        if !source.ends_with('\n') && !part.is_empty() {
                            part.pop();
                            if part.ends_with('\r') {
                                part.pop();
                            }
                        }
                    }
                }
                let [ours, base, theirs] = parts;
                let section = |body: &str| {
                    if body.is_empty() || body.ends_with('\n') {
                        body.to_owned()
                    } else {
                        format!("{body}{eol}")
                    }
                };
                let marked = format!(
                    "<<<<<<< Current{eol}{}||||||| Base{eol}{}======={eol}{}>>>>>>> Incoming{eol}",
                    section(&ours),
                    section(&base),
                    section(&theirs),
                );
                let start = text.len();
                text.push_str(&marked);
                regions.push(Region {
                    range: start..text.len(),
                    block: Arc::new(Block {
                        text: marked,
                        ours,
                        base: Some(base),
                        theirs,
                    }),
                    detached: false,
                });
            }
        }
    }
    if block.is_some() {
        return Err(UNREADABLE.into());
    }
    Ok(Document::new(text, regions))
}

/// Marker lines without their labels, to compare two ways of writing one merge.
fn unlabeled(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            ["<<<<<<<", "|||||||", ">>>>>>>"]
                .into_iter()
                .find(|mark| {
                    line.strip_prefix(mark)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
                })
                .unwrap_or(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn load(cwd: &str, path: &str, stop: &AtomicBool) -> Result<Conflict, String> {
    super::directory(cwd)?;
    if !super::valid_path(path) {
        return Err("Unsupported Git file path.".into());
    }
    let root = super::root(super::Repository::Local(cwd), stop)?;
    let snapshot_stages = stages(&root, path, stop)?;
    let stages = parse_stages(&snapshot_stages, path)?;
    let kind = match stages.each_ref().map(Option::is_some) {
        [true, true, true] => Kind::BothModified,
        [false, true, true] => Kind::BothAdded,
        [true, false, true] => Kind::DeletedByCurrent,
        [true, true, false] => Kind::DeletedByIncoming,
        [true, false, false] => Kind::BothDeleted,
        [false, true, false] => Kind::AddedByCurrent,
        [false, false, true] => Kind::AddedByIncoming,
        [false, false, false] => {
            return Err("Git changes have changed. Refresh the list.".into());
        }
    };
    let snapshot_head = head(&root, stop);
    let operation = operation_state(&root, stop)?;
    let sides = sides(&root, stop)?;
    let (file, bytes) = on_disk(&root, path)?;
    let mut versions = [Version::Missing, Version::Missing, Version::Missing];
    for (slot, stage) in stages.iter().enumerate() {
        versions[slot] = version(&root, path, stage.as_ref(), stop)?;
    }
    let working = match file {
        OnDisk::File { .. } => match text_of(bytes) {
            Version::Text(text) => Some(text),
            _ => None,
        },
        _ => None,
    };
    let has = |wanted: &Version| versions.iter().any(|version| version == wanted);
    let text_kind = matches!(kind, Kind::BothModified | Kind::BothAdded);
    let form = if has(&Version::Submodule) {
        Form::Unsupported(Why::Submodule)
    } else if has(&Version::Link) {
        Form::Unsupported(Why::Link)
    } else if file == OnDisk::Other {
        // Includes a file too large to read and a folder in the file's place.
        match std::fs::symlink_metadata(Path::new(&root).join(path)) {
            Ok(meta) if meta.is_file() && meta.len() > FILE_LIMIT as u64 => {
                Form::Unsupported(Why::TooLarge)
            }
            _ => Form::Unsupported(Why::NotAFile),
        }
    } else if !text_kind
        || has(&Version::Binary)
        || has(&Version::TooLarge)
        || (file != OnDisk::Missing && working.is_none())
    {
        Form::Choose
    } else {
        Form::Text
    };
    let mut result = Document::default();
    let mut rebuilt = None;
    // Whether the file is what Git's merge of these versions would write.
    let mut edited = !matches!(file, OnDisk::Missing);
    let texts = versions.each_ref().map(|version| match version {
        Version::Text(text) => Some(text.as_str()),
        Version::Missing => Some(""),
        _ => None,
    });
    if let [Some(base), Some(ours), Some(theirs)] = texts
        && text_kind
    {
        let texts = [base, ours, theirs];
        if let Some(working) = &working {
            let found = unlabeled(working);
            for base_section in [false, true] {
                if unlabeled(&merge_file(texts, 7, base_section, stop)?) == found {
                    edited = false;
                }
            }
        }
        if form == Form::Text {
            let merged = rebuild(texts, stop)?;
            match &working {
                // Keep what is on disk: it may hold the user's own work.
                Some(working) if edited => {
                    result = Document::new(working.clone(), marked(working).unwrap_or_default());
                    rebuilt = Some(merged);
                }
                _ => result = merged,
            }
        }
    } else if let Some(working) = &working {
        edited = !versions
            .iter()
            .any(|version| matches!(version, Version::Text(text) if text == working));
    }
    // Compared as Git would store it, so binary files count as well.
    let unique = matches!(file, OnDisk::File { .. }) && {
        let stored = line(
            &root,
            &["hash-object", &format!("--path={path}"), "--", path],
            stop,
        );
        !stages
            .iter()
            .flatten()
            .any(|stage| stored.as_deref() == Some(stage.oid.as_str()))
    };
    let driver = line(&root, &["check-attr", "merge", "--", path], stop)
        .and_then(|line| line.rsplit(": ").next().map(str::to_owned))
        .is_some_and(|value| {
            !["unspecified", "set", "unset", "text", "binary", "union"].contains(&value.as_str())
        });
    Ok(Conflict {
        path: path.to_owned(),
        kind,
        sides,
        versions,
        form,
        result,
        rebuilt,
        edited,
        driver,
        working,
        stages,
        unique,
        snapshot: Snapshot {
            head: snapshot_head,
            operation,
            stages: snapshot_stages,
            file,
        },
        root,
    })
}

/// Current against incoming, whole, as a unified diff.
pub fn compare(conflict: &Conflict, stop: &AtomicBool) -> Result<String, String> {
    let [_, Some(current), Some(incoming)] = &conflict.stages else {
        return Ok(String::new());
    };
    let output = git(
        &conflict.root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--unified=20000",
            &current.oid,
            &incoming.oid,
        ],
        4 * TEXT_LIMIT,
        stop,
    )?;
    String::from_utf8(output).map_err(|_| UNREADABLE.into())
}

// --- Writing ------------------------------------------------------------------

/// Fails unless the repository and the file are still as `conflict` saw them.
pub fn verify(conflict: &Conflict, stop: &AtomicBool) -> Result<(), String> {
    let now = Snapshot {
        head: head(&conflict.root, stop),
        operation: operation_state(&conflict.root, stop)?,
        stages: stages(&conflict.root, &conflict.path, stop)?,
        file: on_disk(&conflict.root, &conflict.path)?.0,
    };
    if now != conflict.snapshot {
        return Err(STALE.into());
    }
    Ok(())
}

/// `text` with the line endings of the file it replaces. Mixed endings stay as typed.
fn with_endings(text: &str, like: &str) -> String {
    let crlf = like.matches("\r\n").count();
    let lf = like.matches('\n').count();
    if lf > 0 && crlf == lf {
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else if crlf == 0 && lf > 0 {
        text.replace("\r\n", "\n")
    } else {
        text.to_owned()
    }
}

/// The mode for a file that is not on disk yet.
fn new_mode(stage: Option<&Stage>) -> u32 {
    if stage.is_some_and(|stage| stage.mode & 0o111 != 0) {
        0o755
    } else {
        0o644
    }
}

/// Write the edited result over the file, without staging it.
pub fn save(conflict: &mut Conflict, text: &str, stop: &AtomicBool) -> Result<(), String> {
    if conflict.form != Form::Text {
        return Err("This conflict cannot be edited as text.".into());
    }
    if text.len() > TEXT_LIMIT * 2 {
        return Err("The resolved file is too large to save here.".into());
    }
    verify(conflict, stop)?;
    let like = conflict
        .working
        .as_deref()
        .or(match &conflict.versions[1] {
            Version::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .unwrap_or_default();
    let text = with_endings(text, like);
    let place = place(&conflict.root, &conflict.path, true)?.ok_or(WRITE)?;
    let mode = match conflict.snapshot.file {
        OnDisk::File { mode, .. } => mode,
        _ => new_mode(conflict.stages[1].as_ref()),
    };
    conflict.snapshot.file = place.write(text.as_bytes(), mode, conflict.snapshot.file)?;
    conflict.edited = true;
    conflict.working = Some(text);
    Ok(())
}

fn change_index(conflict: &Conflict, args: &[&str], stop: &AtomicBool) -> Result<(), String> {
    let failed = "The file was written, but Git could not mark it resolved. Refresh and try again.";
    let mut command = super::command(&conflict.root);
    command.args(args).args(["--", &conflict.path]);
    match exec(command, 64 * 1024, stop) {
        Ok((Some(0), _)) if stages(&conflict.root, &conflict.path, stop)?.is_empty() => Ok(()),
        _ => Err(failed.into()),
    }
}

/// Stage the file as it is on disk, which marks the conflict resolved.
pub fn stage(conflict: &Conflict, stop: &AtomicBool) -> Result<(), String> {
    verify(conflict, stop)?;
    if !matches!(conflict.snapshot.file, OnDisk::File { .. }) {
        return Err(UNSAFE.into());
    }
    change_index(conflict, &["add"], stop)
}

/// Resolve with a whole version, or by deleting the file, and stage that.
pub fn take(conflict: &mut Conflict, pick: Pick, stop: &AtomicBool) -> Result<(), String> {
    if !conflict.picks().contains(&pick) {
        return Err("This resolution is not available for the conflict.".into());
    }
    let stage_of = match pick {
        Pick::Working => return stage(conflict, stop),
        Pick::Delete => {
            verify(conflict, stop)?;
            let args: &[&str] = if conflict.snapshot.file == OnDisk::Missing {
                &["rm", "--quiet", "--cached"]
            } else {
                &["rm", "--quiet", "-f"]
            };
            return change_index(conflict, args, stop);
        }
        Pick::Current => conflict.stages[1].clone(),
        Pick::Incoming => conflict.stages[2].clone(),
    }
    .ok_or(UNREADABLE)?;
    verify(conflict, stop)?;
    let bytes = contents(
        &conflict.root,
        &conflict.path,
        &stage_of.oid,
        FILE_LIMIT,
        stop,
    )?;
    let place = place(&conflict.root, &conflict.path, true)?.ok_or(WRITE)?;
    let mode = match conflict.snapshot.file {
        // Keep the other permissions; take the executable bit of the chosen side.
        OnDisk::File { mode, .. } if stage_of.mode & 0o111 != 0 => mode | ((mode & 0o444) >> 2),
        OnDisk::File { mode, .. } => mode & !0o111,
        _ => new_mode(Some(&stage_of)),
    };
    conflict.snapshot.file = place.write(&bytes, mode, conflict.snapshot.file)?;
    stage(conflict, stop)
}

#[cfg(test)]
#[path = "tests/conflict.rs"]
mod tests;
