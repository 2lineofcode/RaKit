use super::{Repository, valid_path};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::atomic::AtomicBool};

pub const LOG_FORMAT: &str = "--format=%H%x00%P%x00%an%x00%at%x00%s%x00%D";
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchField {
    #[default]
    Message,
    Author,
    Hash,
    Path,
    /// A commit that matches in any of the ways above.
    Any,
}
impl SearchField {
    pub fn name(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Author => "author",
            Self::Hash => "hash",
            Self::Path => "path",
            Self::Any => "any",
        }
    }
}
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub anchor: String,
    pub offset: usize,
    pub search: String,
    pub field: SearchField,
    #[serde(default)]
    pub tip: String,
}
impl Request {
    pub fn validate(&self) -> Result<(), String> {
        page_request(&self.anchor, self.offset)?;
        if !self.tip.is_empty()
            && (!valid_hash(&self.tip) || (!self.anchor.is_empty() && self.anchor != self.tip))
        {
            return Err("Invalid Git history request.".into());
        }
        if self.search.len() > 128 || self.search.chars().any(char::is_control) {
            return Err("Search is limited to 128 UTF-8 bytes without control characters.".into());
        }
        if !self.search.is_empty() {
            if matches!(self.field, SearchField::Hash)
                && (!(4..=64).contains(&self.search.len())
                    || !self.search.bytes().all(|c| c.is_ascii_hexdigit()))
            {
                return Err("Enter at least 4 hexadecimal characters for a commit hash.".into());
            }
            if matches!(self.field, SearchField::Path) && !valid_path(&self.search) {
                return Err("Enter a repository-relative file or folder path.".into());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct Reference {
    pub kind: String,
    pub name: String,
}
#[derive(Debug, Serialize)]
pub struct Entry {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub timestamp: i64,
    pub subject: String,
    pub refs: Vec<Reference>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub commits: Vec<Entry>,
    pub anchor: String,
    pub has_more: bool,
}
#[derive(Debug, Serialize)]
pub struct File {
    pub path: String,
    pub status: String,
}
#[derive(Debug, Serialize)]
pub struct Detail {
    pub message: String,
    pub files: Vec<File>,
}

pub fn valid_hash(hash: &str) -> bool {
    matches!(hash.len(), 40 | 64) && hash.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn roots(anchor: &str) -> Result<Vec<&str>, String> {
    if anchor.len() > 256 * 65 {
        return Err("Invalid Git history request.".into());
    }
    let roots: Vec<_> = anchor.split(',').collect();
    if roots.len() > 256 || roots.iter().any(|hash| !valid_hash(hash)) {
        return Err("Invalid Git history request.".into());
    }
    Ok(roots)
}
pub fn snapshot(text: &str) -> Result<String, String> {
    if text.len() > 256 * 1024 {
        return Err("Unsupported Git history output.".into());
    }
    let mut hashes = Vec::new();
    for hash in text.lines() {
        if !valid_hash(hash) {
            return Err("Unsupported Git history output.".into());
        }
        if !hashes.contains(&hash) {
            hashes.push(hash);
        }
        if hashes.len() > 256 {
            return Err("Git history exceeds 256 reference tips.".into());
        }
    }
    Ok(hashes.join(","))
}
pub fn page_request(anchor: &str, offset: usize) -> Result<(), String> {
    if offset >= 1000
        || !offset.is_multiple_of(50)
        || (!(anchor.is_empty() && offset == 0) && roots(anchor).is_err())
    {
        return Err("Invalid Git history request.".into());
    }
    Ok(())
}
fn parse_refs(text: &str) -> Result<Vec<Reference>, String> {
    if text.len() > 8192 || text.chars().any(char::is_control) {
        return Err("Unsupported Git history refs.".into());
    }
    let mut refs = Vec::new();
    for decoration in text.split(", ").filter(|value| !value.is_empty()) {
        let reference = if let Some(branch) = decoration.strip_prefix("HEAD -> ") {
            refs.push(Reference {
                kind: "head".into(),
                name: "HEAD".into(),
            });
            branch
        } else {
            decoration
        };
        let (kind, name) = if reference == "HEAD" {
            ("head", "HEAD")
        } else if let Some(name) = reference.strip_prefix("refs/heads/") {
            ("branch", name)
        } else if let Some(name) = reference.strip_prefix("refs/remotes/") {
            ("remote", name)
        } else if let Some(name) = reference.strip_prefix("tag: refs/tags/") {
            ("tag", name)
        } else {
            return Err("Unsupported Git history refs.".into());
        };
        if name.is_empty() || name.len() > 1024 || refs.len() >= 64 {
            return Err("Unsupported Git history refs.".into());
        }
        refs.push(Reference {
            kind: kind.into(),
            name: name.into(),
        });
    }
    Ok(refs)
}
pub fn parse_page(text: &str, anchor: &str) -> Result<Page, String> {
    if text.len() > 256 * 1024 || (!text.is_empty() && !text.ends_with('\0')) {
        return Err("Unsupported Git history output.".into());
    }
    let fields: Vec<_> = text.split_terminator('\0').collect();
    if !fields.len().is_multiple_of(6) || fields.len() > 51 * 6 {
        return Err("Unsupported Git history output.".into());
    }
    let mut commits = vec![];
    for row in fields.as_chunks::<6>().0 {
        let timestamp = row[3]
            .parse::<i64>()
            .map_err(|_| "Unsupported Git history output.")?;
        if !valid_hash(row[0])
            || row[2].len() > 1024
            || row[4].len() > 8192
            || row[2].chars().chain(row[4].chars()).any(char::is_control)
            || !(-62135596800..=253402300799).contains(&timestamp)
        {
            return Err("Unsupported Git history output.".into());
        }
        let parents: Vec<String> = row[1].split_whitespace().map(str::to_owned).collect();
        if parents.len() > 64 || parents.iter().any(|hash| !valid_hash(hash)) {
            return Err("Unsupported Git history output.".into());
        }
        commits.push(Entry {
            hash: row[0].into(),
            parents,
            author: row[2].into(),
            timestamp,
            subject: row[4].into(),
            refs: parse_refs(row[5])?,
        });
    }
    let has_more = commits.len() > 50;
    commits.truncate(50);
    Ok(Page {
        anchor: if anchor.is_empty() {
            commits
                .first()
                .map(|entry| entry.hash.clone())
                .unwrap_or_default()
        } else {
            anchor.into()
        },
        commits,
        has_more,
    })
}
pub fn parse_files(text: &str) -> Result<Vec<File>, String> {
    const MAX_FILES: usize = 1_000;
    if text.len() > 256 * 1024 || (!text.is_empty() && !text.ends_with('\0')) {
        return Err("Unsupported commit file list.".into());
    }
    let fields: Vec<_> = text.split_terminator('\0').collect();
    if !fields.len().is_multiple_of(2) || fields.len() > MAX_FILES * 2 {
        return Err("Commit file list exceeds its limit or is unsupported.".into());
    }
    let mut files = Vec::with_capacity(fields.len() / 2);
    let mut paths = HashSet::with_capacity(files.capacity());
    for row in fields.as_chunks::<2>().0 {
        if !matches!(row[0], "A" | "M" | "D" | "T") || !valid_path(row[1]) || !paths.insert(row[1])
        {
            return Err("Unsupported commit file list.".into());
        }
        files.push(File {
            path: row[1].into(),
            status: row[0].into(),
        });
    }
    Ok(files)
}
pub fn detail(message: String, file_text: &str) -> Result<Detail, String> {
    if message.len() > 128 * 1024
        || message
            .chars()
            .any(|c| c.is_control() && !['\n', '\r', '\t'].contains(&c))
    {
        return Err("Commit message exceeds its limit or contains unsupported text.".into());
    }
    Ok(Detail {
        message,
        files: parse_files(file_text)?,
    })
}
pub fn list(repo: Repository, request: &Request, stopped: &AtomicBool) -> Result<Page, String> {
    request.validate()?;
    repo.run(None, &["rev-parse", "--git-dir"], stopped)?;
    let anchor = if !request.tip.is_empty() {
        request.tip.clone()
    } else if request.anchor.is_empty() {
        snapshot(&repo.run(
            None,
            &[
                "rev-parse",
                "--revs-only",
                "--branches",
                "--remotes",
                "--tags",
                "HEAD",
            ],
            stopped,
        )?)?
    } else {
        request.anchor.clone()
    };
    if anchor.is_empty() {
        return parse_page("", "");
    }
    let tips = roots(&anchor)?;
    let mut revisions: Vec<String> = tips.iter().map(|hash| (*hash).into()).collect();
    let mut args: Vec<String> = [
        "log",
        "--no-show-signature",
        "--no-notes",
        "--no-patch",
        "--no-color",
        "-z",
        "--date-order",
        "--max-count=51",
        "--decorate=full",
        "--decorate-refs=HEAD",
        "--decorate-refs=refs/heads/*",
        "--decorate-refs=refs/remotes/*",
        "--decorate-refs=refs/tags/*",
        LOG_FORMAT,
    ]
    .iter()
    .map(|arg| (*arg).into())
    .collect();
    args.push(format!("--skip={}", request.offset));
    let mut path = None;
    let mut more = false;
    if !request.search.is_empty() {
        match request.field {
            SearchField::Any => {
                let mut found = matching(repo, &request.search, &tips, request.offset, stopped)?;
                more = found.len() > 50;
                found.truncate(50);
                if found.is_empty() {
                    return parse_page("", &anchor);
                }
                // The matches are already in order and past the offset.
                args.retain(|arg| !arg.starts_with("--skip=") && arg != "--date-order");
                args.push("--no-walk=unsorted".into());
                revisions = found;
            }
            SearchField::Message | SearchField::Author => {
                args.extend(["--fixed-strings".into(), "--regexp-ignore-case".into()]);
                args.push(format!(
                    "--{}={}",
                    if matches!(request.field, SearchField::Author) {
                        "author"
                    } else {
                        "grep"
                    },
                    request.search
                ));
            }
            SearchField::Path => path = Some(request.search.as_str()),
            SearchField::Hash => {
                let revision = repo
                    .run(
                        None,
                        &[
                            "rev-parse",
                            &format!("--disambiguate={}", request.search.to_ascii_lowercase()),
                        ],
                        stopped,
                    )
                    .map_err(|_| "Unable to resolve this commit hash.")?
                    .trim_end_matches('\n')
                    .to_string();
                if !valid_hash(&revision)
                    || repo
                        .run(None, &["cat-file", "-t", &revision], stopped)?
                        .trim_end()
                        != "commit"
                {
                    return Err("Unable to resolve this commit hash.".into());
                }
                let mut reachability = vec!["rev-list", "--max-count=1", &revision, "--not"];
                reachability.extend(tips.iter().copied());
                reachability.push("--");
                if !repo.run(None, &reachability, stopped)?.is_empty() {
                    return parse_page("", &anchor);
                }
                revisions = vec![revision];
                args.push("--no-walk".into());
            }
        }
    }
    args.extend(revisions);
    args.push("--".into());
    let root;
    let directory = if let Some(path) = path {
        root = repo.run(None, &["rev-parse", "--show-toplevel"], stopped)?;
        args.push(path.into());
        Some(root.trim_end_matches('\n'))
    } else {
        None
    };
    let mut page = parse_page(
        &repo.run(
            directory,
            &args.iter().map(String::as_str).collect::<Vec<_>>(),
            stopped,
        )?,
        &anchor,
    )?;
    // Git 2.34 drops HEAD when --decorate-refs filters are active.
    #[cfg(target_os = "linux")]
    if !page.commits.is_empty()
        && !page
            .commits
            .iter()
            .any(|c| c.refs.iter().any(|r| r.kind == "head"))
    {
        let head = repo.run(None, &["rev-parse", "--revs-only", "HEAD"], stopped)?;
        if let Some(commit) = page.commits.iter_mut().find(|c| c.hash == head.trim()) {
            if commit.refs.len() >= 64 {
                return Err("Unsupported Git history refs.".into());
            }
            commit.refs.insert(
                0,
                Reference {
                    kind: "head".into(),
                    name: "HEAD".into(),
                },
            );
        }
    }
    page.has_more |= more;
    Ok(page)
}

/// The full hash `text` abbreviates, if it is a commit reachable from `tips`.
fn reachable(repo: Repository, text: &str, tips: &[&str], stopped: &AtomicBool) -> Option<String> {
    if !(4..=64).contains(&text.len()) || !text.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let option = format!("--disambiguate={}", text.to_ascii_lowercase());
    let found = repo.run(None, &["rev-parse", &option], stopped).ok()?;
    let hash = found.trim_end_matches('\n');
    if !valid_hash(hash) {
        return None;
    }
    let mut args = vec!["rev-list", "--max-count=1", hash, "--not"];
    args.extend(tips);
    args.push("--");
    repo.run(None, &args, stopped)
        .ok()?
        .is_empty()
        .then(|| hash.to_owned())
}

/// Up to 51 commits from `offset` on whose message, author, hash or changed file
/// name contains `search`, newest first.
fn matching(
    repo: Repository,
    search: &str,
    tips: &[&str],
    offset: usize,
    stopped: &AtomicBool,
) -> Result<Vec<String>, String> {
    let root = repo.run(None, &["rev-parse", "--show-toplevel"], stopped)?;
    let root = root.trim_end_matches('\n');
    // Tracked files named like the search, plus the search itself for a deleted path.
    let needle = search.to_lowercase();
    let mut paths: Vec<String> = repo
        .run(Some(root), &["ls-files", "-z"], stopped)
        .unwrap_or_default()
        .split_terminator('\0')
        .filter(|path| path.to_lowercase().contains(&needle))
        .take(100)
        .map(str::to_owned)
        .collect();
    if valid_path(search) {
        paths.push(search.to_owned());
    }
    let limit = format!("--max-count={}", offset + 51);
    let log = |filter: &[String], paths: &[String]| {
        let mut args = vec!["log", "--no-show-signature", "--format=%ct %H", &limit];
        args.extend(filter.iter().map(String::as_str));
        args.extend(tips);
        args.push("--");
        args.extend(paths.iter().map(String::as_str));
        repo.run(Some(root), &args, stopped)
    };
    let text = |option: &str| {
        [
            "--fixed-strings".to_owned(),
            "--regexp-ignore-case".to_owned(),
            format!("--{option}={search}"),
        ]
    };
    let mut lines = log(&text("grep"), &[])?;
    lines += &log(&text("author"), &[])?;
    if !paths.is_empty() {
        lines += &log(&[], &paths)?;
    }
    if let Some(hash) = reachable(repo, search, tips, stopped) {
        lines += &repo.run(None, &["show", "-s", "--format=%ct %H", &hash], stopped)?;
    }
    let mut found: Vec<(i64, &str)> = lines
        .lines()
        .filter_map(|line| {
            let (time, hash) = line.split_once(' ')?;
            valid_hash(hash).then_some((time.parse().ok()?, hash))
        })
        .collect();
    found.sort_unstable_by(|a, b| b.cmp(a));
    found.dedup();
    Ok(found
        .into_iter()
        .skip(offset)
        .take(51)
        .map(|(_, hash)| hash.to_owned())
        .collect())
}
pub fn files(repo: Repository, hash: &str, stopped: &AtomicBool) -> Result<String, String> {
    if !valid_hash(hash) {
        return Err("Invalid Git commit.".into());
    }
    repo.run(
        None,
        &[
            "show",
            "--no-show-signature",
            "--no-notes",
            "--format=",
            "--diff-merges=first-parent",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--name-status",
            "-z",
            hash,
            "--",
        ],
        stopped,
    )
}
pub fn inspect(repo: Repository, hash: &str, stopped: &AtomicBool) -> Result<Detail, String> {
    if !valid_hash(hash) {
        return Err("Invalid Git commit.".into());
    }
    let message = repo.run(
        None,
        &[
            "show",
            "--no-show-signature",
            "--no-notes",
            "--no-patch",
            "--format=%B",
            hash,
            "--",
        ],
        stopped,
    )?;
    detail(message, &files(repo, hash, stopped)?)
}
pub fn diff(
    repo: Repository,
    hash: &str,
    path: &str,
    stopped: &AtomicBool,
) -> Result<String, String> {
    if !valid_hash(hash) || !valid_path(path) {
        return Err("Invalid Git history file.".into());
    }
    if !parse_files(&files(repo, hash, stopped)?)?
        .iter()
        .any(|file| file.path == path)
    {
        return Err("File is not part of this commit.".into());
    }
    // Scope porcelain paths to the repository root, even when the pane is in a subdirectory.
    let root = repo.run(None, &["rev-parse", "--show-toplevel"], stopped)?;
    repo.run(
        Some(root.trim_end_matches('\n')),
        &[
            "show",
            "--no-show-signature",
            "--no-notes",
            "--format=",
            // A path filter on older Git can otherwise simplify away a merge.
            if cfg!(target_os = "linux") && matches!(repo, Repository::Local(_)) {
                "--first-parent"
            } else {
                "--diff-merges=first-parent"
            },
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-relative",
            "--unified=3",
            "--ignore-submodules=all",
            hash,
            "--",
            path,
        ],
        stopped,
    )
}

#[cfg(test)]
#[path = "tests/history.rs"]
mod ported_tests;
