use crate::completion::{Candidate, git};
use fuzzy_matcher::{FuzzyMatcher, skim::SkimMatcherV2};
use std::cmp::Reverse;

fn fuzzy(value: &str, query: &str) -> Option<(i64, Vec<usize>)> {
    if !query.chars().any(char::is_alphanumeric) {
        return None;
    }
    // Start from a fresh matrix as Warp does. The crate can retain cell bonuses
    // when reusing a matrix, which makes scores depend on the preceding lookup.
    // shortcut: cap the scoring matrix at 64K cells; review after profiling long queries.
    SkimMatcherV2::default()
        .ignore_case()
        .element_limit(65536)
        .fuzzy_indices(value, query)
}

fn prefix_rank(value: &str, query: &str) -> Option<u8> {
    if value == query {
        Some(0)
    } else if value.eq_ignore_ascii_case(query) {
        Some(1)
    } else if value
        .get(..query.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(query))
    {
        Some(2)
    } else {
        None
    }
}

pub(in crate::completion) fn rank(value: &str, query: &str) -> (u8, Reverse<i64>) {
    if let Some(kind) = prefix_rank(value, query) {
        (kind, Reverse(0))
    } else if let Some((score, _)) = fuzzy(value, query) {
        (3, Reverse(score))
    } else {
        (4, Reverse(0))
    }
}

pub(in crate::completion) fn matches(value: &str, query: &str) -> bool {
    if prefix_rank(value, query).is_some() {
        return true;
    }
    if !query.chars().any(char::is_alphanumeric) {
        return false;
    }
    let mut value = value.chars();
    query
        .chars()
        .all(|needle| value.any(|character| character.eq_ignore_ascii_case(&needle)))
}

fn subject<'a>(candidate: &'a Candidate, fragment: &'a str) -> (&'a str, &'a str, usize) {
    let (value, query) = match candidate.kind.as_str() {
        "path" | "file" | "directory" => (
            candidate
                .value
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(""),
            fragment.rsplit('/').next().unwrap_or(fragment),
        ),
        "ssh" => (
            candidate
                .value
                .rsplit('@')
                .next()
                .unwrap_or(&candidate.value),
            fragment.rsplit('@').next().unwrap_or(fragment),
        ),
        "branch" | "tag" => {
            let (prefix, query) = git::refs::revision_query(fragment);
            (
                candidate
                    .value
                    .strip_prefix(prefix)
                    .unwrap_or(&candidate.value),
                query,
            )
        }
        _ => (candidate.value.as_str(), fragment),
    };
    let end = if matches!(candidate.kind.as_str(), "path" | "file" | "directory") {
        candidate.value.trim_end_matches('/').len()
    } else {
        candidate.value.len()
    };
    (value, query, end - value.len())
}

/// Byte ranges of `candidate.value` that `fragment` matched.
pub(in crate::completion) fn highlight(
    candidate: &Candidate,
    fragment: &str,
) -> Vec<std::ops::Range<usize>> {
    let (value, query, offset) = subject(candidate, fragment);
    if query.is_empty() {
        return Vec::new();
    }
    if prefix_rank(value, query).is_some() {
        return std::iter::once(offset..offset + query.len()).collect();
    }
    let Some((_, matched)) = fuzzy(value, query) else {
        return Vec::new();
    };
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    for (index, (at, character)) in value.char_indices().enumerate() {
        if !matched.contains(&index) {
            continue;
        }
        let (start, end) = (offset + at, offset + at + character.len_utf8());
        match ranges.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => ranges.push(start..end),
        }
    }
    ranges
}

pub(in crate::completion) fn candidate_rank(
    candidate: &Candidate,
    fragment: &str,
) -> (u8, Reverse<i64>) {
    let (value, query, _) = subject(candidate, fragment);
    rank(value, query)
}

pub(in crate::completion) fn display_order(candidate: &Candidate) -> (String, String) {
    let display = candidate.value.trim_end_matches('/');
    (display.to_lowercase(), display.to_owned())
}

pub(in crate::completion) fn rank_menu(candidates: &mut Vec<Candidate>, fragment: &str) {
    for (index, candidate) in candidates.iter_mut().enumerate() {
        candidate.source_order = index;
    }
    candidates.sort_by_cached_key(|candidate| {
        let matched = candidate_rank(candidate, fragment);
        // Warp reverses provider order on equal fuzzy scores.
        let order = if matched.0 == 3 {
            usize::MAX - candidate.source_order
        } else {
            candidate.source_order
        };
        (matched, order)
    });
    candidates.truncate(80);
}

#[cfg(test)]
#[path = "tests/matching.rs"]
mod ported_tests;
