// Ported from RaKit `git/branches.rs`.
use super::*;
#[test]
fn branch_catalog_validates_full_refs_tip_hashes_and_current_marker() {
    let hash = "a".repeat(40);
    let text = format!(
        "refs/heads/main\0{hash}\0*\0\nrefs/remotes/origin/HEAD\0{hash}\0 \0refs/remotes/origin/main\nrefs/remotes/origin/main\0{hash}\0 \0\n"
    );
    let branches = parse(&text).unwrap();
    assert_eq!(branches.len(), 2);
    assert!(branches[0].current);
    assert_eq!(branches[0].name, "main");
    assert!(branches[1].remote);
    assert_eq!(branches[1].name, "origin/main");
    assert!(parse("").unwrap().is_empty());
    let maximum = (0..500)
        .map(|n| format!("refs/heads/branch{n}\0{hash}\0 \0\n"))
        .collect::<String>();
    assert_eq!(parse(&maximum).unwrap().len(), 500);
    assert_eq!(
        parse(&(maximum + &format!("refs/heads/extra\0{hash}\0 \0\n"))).unwrap_err(),
        "Git branch list exceeds 500 references."
    );
    for invalid in [
        "truncated".into(),
        format!("refs/tags/x\0{hash}\0 \0\n"),
        "refs/heads/main\0bad\0*\0\n".to_string(),
        format!("refs/heads/main\0{hash}\0bad\0\n"),
        format!("refs/heads/main\0{hash}\0*\0\n").repeat(501),
    ] {
        assert!(parse(&invalid).is_err());
    }
}
