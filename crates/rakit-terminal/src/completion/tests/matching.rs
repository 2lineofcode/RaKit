// Ported from RaKit `completion/matching/tests.rs`.
use super::*;
use crate::completion::Candidate;
fn candidate(value: &str, kind: &str) -> Candidate {
    Candidate {
        value: value.into(),
        label: value.into(),
        is_dir: false,
        kind: kind.into(),
        matches: vec![],
        prefix_match: None,
        source_order: 0,
    }
}
#[test]
fn exact_prefix_case_and_skim_score_control_completion_order() {
    assert_eq!(rank("git", "git").0, 0);
    assert_eq!(rank("GIT", "git").0, 1);
    assert_eq!(rank("git-status", "git").0, 2);
    assert_eq!(rank("GitStatus", "git").0, 2);
    assert_eq!(rank("git_status", "gts").0, 3);
    assert!(rank("fooBar", "fb") < rank("xxfxxbxx", "fb"));
    assert_eq!(rank("日本語", "日語").0, 3);
    assert_eq!(rank("git", "zz").0, 4);
    assert!(!matches("foo--bar", "--"));
    assert!(matches("--help", "--"));
    assert!(!matches("word😀", "😀"));
    assert!(matches("😀word", "😀"));
    assert!(!matches("file[abc]", "["));
    assert!(matches("[abc]", "["));
    assert!(matches(
        &format!("{}b", "a".repeat(1023)),
        &format!("{}b", "a".repeat(128))
    ));
}
#[test]
fn path_order_matches_warp_casefolded_display_and_reversed_fuzzy_ties() {
    let mut entries =
        ["Zebra/", "beta/", "alpha", "Beta", "aardvark"].map(|name| candidate(name, "path"));
    entries.sort_by_cached_key(display_order);
    assert_eq!(
        entries.map(|entry| entry.value),
        ["aardvark", "alpha", "Beta", "beta/", "Zebra/"]
    );
    let mut entries = ["ax1b", "ax2b", "abacus", "ab", "AB"]
        .map(|name| candidate(name, "path"))
        .to_vec();
    assert_eq!(
        candidate_rank(&entries[0], "ab"),
        candidate_rank(&entries[1], "ab")
    );
    entries.sort_by_cached_key(display_order);
    rank_menu(&mut entries, "ab");
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.value.as_str())
            .collect::<Vec<_>>(),
        ["ab", "AB", "abacus", "ax2b", "ax1b"]
    );
}

#[test]
fn ranking_keeps_provider_order_for_prefixes_and_rescores_fuzzy_matches() {
    let mut entries = ["abz", "aba", "za-bc", "zabxc"]
        .map(|name| candidate(name, "path"))
        .to_vec();
    rank_menu(&mut entries, "ab");
    assert_eq!(
        entries
            .iter()
            .map(|entry| (entry.value.as_str(), entry.source_order))
            .collect::<Vec<_>>(),
        [("abz", 0), ("aba", 1), ("zabxc", 3), ("za-bc", 2)]
    );
    assert!(candidate_rank(&entries[3], "abc") < candidate_rank(&entries[2], "abc"));
}

#[test]
#[allow(clippy::single_range_in_vec_init)] // One highlighted range is a list of one.
fn highlights_use_the_scored_match_in_literal_paths_hosts_and_ranges() {
    for (text, query, kind, expected) in [
        ("alice@production", "alice@pro", "ssh", vec![6..9]),
        ("alice@production", "alice@[", "ssh", vec![]),
        ("alice@production", "", "ssh", vec![]),
    ] {
        assert_eq!(
            highlight(&candidate(text, kind), query),
            expected,
            "{text} / {query}"
        );
    }
}
