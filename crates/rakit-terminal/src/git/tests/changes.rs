// Ported from RaKit `git/changes.rs`.
use super::*;
#[test]
fn validates_literal_bounded_changes_data() {
    let file = |path: &str, group: &str| DiscardFile {
        path: path.into(),
        group: group.into(),
    };
    assert_eq!(
        payload("stage", &[file("日本 $() :[x].txt", "modified")], "").unwrap(),
        "stage\0modified\0日本 $() :[x].txt\0".as_bytes()
    );
    assert!(payload("discard", &[file("../escape", "untracked")], "").is_err());
    assert!(payload("discard", &[file("a", "staged")], "").is_err());
    assert!(
        payload(
            "discard",
            &[file("a", "modified"), file("a", "modified")],
            ""
        )
        .is_err()
    );
    assert!(payload("commit", &[], " \n").is_err());
    assert!(payload("commit", &[], &"x".repeat(8193)).is_err());
    assert!(payload("commit", &[], "subject\n\nbody\n").is_ok());
    assert!(
        payload(
            "discard",
            &(0..500)
                .map(|n| file(&format!("{n}{}", "x".repeat(150)), "untracked"))
                .collect::<Vec<_>>(),
            ""
        )
        .is_err()
    );
    assert!(result("changes-v1\nok\n", "stage").is_ok());
    assert!(result("", "commit").is_err());
}
