use super::{RefScope, directory, run};
use crate::completion::{Candidate, matching};
use std::sync::atomic::AtomicBool;

pub(in crate::completion) fn references(
    cwd: &str,
    fragment: &str,
    scope: RefScope,
    stopped: &AtomicBool,
) -> Result<Vec<Candidate>, String> {
    directory(cwd)?;
    // shortcut: scan at most 3000 refs; add paging before claiming exhaustive suggestions.
    let mut args = vec![
        "for-each-ref",
        "--count=3000",
        "--format=%(refname)",
        "refs/heads/",
    ];
    if scope == RefScope::Revisions {
        args.extend(["refs/remotes/", "refs/tags/"]);
    }
    let output = run(cwd, &args, stopped)?;
    Ok(from_output(&output, fragment))
}

pub(in crate::completion) fn from_output(output: &str, fragment: &str) -> Vec<Candidate> {
    let (prefix, query) = revision_query(fragment);
    let mut entries: Vec<_> = output
        .lines()
        .filter_map(|reference| {
            reference
                .strip_prefix("refs/heads/")
                .map(|name| (name, "branch"))
                .or_else(|| {
                    reference
                        .strip_prefix("refs/remotes/")
                        .map(|name| (name, "branch"))
                })
                .or_else(|| {
                    reference
                        .strip_prefix("refs/tags/")
                        .map(|name| (name, "tag"))
                })
        })
        .filter(|(name, _)| {
            !name.is_empty()
                && name.len() <= 1024
                && !name.chars().any(char::is_control)
                && matching::matches(name, query)
        })
        .take(3000)
        .map(|(name, kind)| Candidate {
            value: format!("{prefix}{name}"),
            label: String::new(),
            kind: kind.into(),
            is_dir: false,
            prefix_match: None,
            source_order: 0,
            matches: vec![],
        })
        .collect();
    matching::rank_menu(&mut entries, fragment);
    entries
}

pub(in crate::completion) fn revision_query(fragment: &str) -> (&str, &str) {
    fragment
        .rfind("..")
        .map_or(("", fragment), |at| fragment.split_at(at + 2))
}

pub(in crate::completion) fn range_starts(entries: &mut Vec<Candidate>, fragment: &str) {
    if revision_query(fragment).0.is_empty() {
        let ranges = entries
            .iter()
            .filter(|entry| matches!(entry.kind.as_str(), "branch" | "tag"))
            .cloned()
            .map(|mut entry| {
                entry.value.push_str("..");
                entry
            })
            .collect::<Vec<_>>();
        entries.extend(ranges);
    }
}
