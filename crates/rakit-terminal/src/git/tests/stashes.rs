// Ported from RaKit `git/stashes.rs`.
use super::*;
#[test]
fn pagination_detects_changes_below_the_top_and_preserves_unique_objects() {
    let record = |n: usize| format!("{n:040x}\0\0Author\01700000000\0saved {n}\0\0");
    let text = (1..=53).map(record).collect::<String>();
    let first = page(&text, &history::Request::default()).unwrap();
    assert_eq!(first.commits.len(), 50);
    assert!(first.has_more);
    let query = history::Request {
        anchor: first.anchor,
        offset: 50,
        ..history::Request::default()
    };
    assert_eq!(page(&text, &query).unwrap().commits.len(), 3);
    assert!(page(&text.replace(&record(30), ""), &query).is_err());
    assert_eq!(
        page(&(record(1) + &record(1)), &history::Request::default())
            .unwrap()
            .commits
            .len(),
        1
    );
}
