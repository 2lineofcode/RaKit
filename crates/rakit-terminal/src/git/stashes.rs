use super::{Repository, history};
use std::{
    hash::{Hash, Hasher},
    sync::atomic::AtomicBool,
};
pub const FORMAT: &str = "--format=%H%x00%P%x00%an%x00%at%x00%gs%x00";
pub fn page(text: &str, query: &history::Request) -> Result<history::Page, String> {
    query.validate()?;
    if text.len() > 256 * 1024 || (!text.is_empty() && !text.ends_with('\0')) {
        return Err("Unsupported Git stash list.".into());
    }
    let fields: Vec<_> = text.split_terminator('\0').collect();
    if fields.len() % 6 != 0 || fields.len() > 1001 * 6 {
        return Err("Unsupported Git stash list.".into());
    }
    let mut fingerprint = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut fingerprint);
    let anchor = if fields.is_empty() {
        String::new()
    } else {
        format!("{:040x}", fingerprint.finish())
    };
    if !query.anchor.is_empty() && query.anchor != anchor {
        return Err("Stashes changed. Refresh the stash list.".into());
    }
    let mut entries = Vec::new();
    for row in fields.as_chunks::<6>().0 {
        let record = row.join("\0") + "\0";
        let mut parsed = history::parse_page(&record, &anchor)?;
        let entry = parsed.commits.remove(0);
        if (query.search.is_empty()
            || entry
                .subject
                .to_lowercase()
                .contains(&query.search.to_lowercase()))
            && !entries
                .iter()
                .any(|old: &history::Entry| old.hash == entry.hash)
        {
            entries.push(entry);
        }
    }
    let has_more = entries.len() > query.offset + 50;
    Ok(history::Page {
        commits: entries.into_iter().skip(query.offset).take(50).collect(),
        anchor,
        has_more,
    })
}
pub fn list(
    repo: Repository,
    query: &history::Request,
    stopped: &AtomicBool,
) -> Result<history::Page, String> {
    page(
        &repo.run(
            None,
            &[
                "log",
                "-g",
                "--glob=refs/stas[h]",
                "--no-show-signature",
                "--no-notes",
                "--no-patch",
                "--no-color",
                "-z",
                "--max-count=1001",
                FORMAT,
            ],
            stopped,
        )?,
        query,
    )
}
pub fn files(repo: Repository, hash: &str, stopped: &AtomicBool) -> Result<String, String> {
    if !history::valid_hash(hash) {
        return Err("Invalid Git stash.".into());
    }
    repo.run(
        None,
        &[
            "stash",
            "show",
            "--include-untracked",
            "--name-status",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "-z",
            hash,
        ],
        stopped,
    )
}
pub fn diff(
    repo: Repository,
    hash: &str,
    path: &str,
    stopped: &AtomicBool,
) -> Result<String, String> {
    if !history::parse_files(&files(repo, hash, stopped)?)?
        .iter()
        .any(|file| file.path == path)
    {
        return Err("File is not part of this stash.".into());
    }
    if history::parse_files(&history::files(repo, hash, stopped)?)?
        .iter()
        .any(|file| file.path == path)
    {
        return history::diff(repo, hash, path, stopped);
    }
    let root = repo.run(None, &["rev-parse", "--show-toplevel"], stopped)?;
    repo.run(
        Some(root.trim_end_matches('\n')),
        &[
            "show",
            "--root",
            "--format=",
            "--no-show-signature",
            "--no-notes",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            "--no-relative",
            &format!("{hash}^3"),
            "--",
            path,
        ],
        stopped,
    )
}

#[cfg(test)]
#[path = "tests/stashes.rs"]
mod ported_tests;
