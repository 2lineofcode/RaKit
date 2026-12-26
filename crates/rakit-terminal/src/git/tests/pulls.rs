// Ported from RaKit `git/pulls.rs`.
use super::*;
#[test]
fn chooses_origin_or_a_unique_github_remote_without_modifying_config() {
    assert!(
        remote_repository("")
            .unwrap_err()
            .starts_with("No GitHub remote")
    );
    assert_eq!(remote_repository("upstream\tgit@github.com:owner/repo.git (fetch)\nupstream\tgit@github.com:owner/repo.git (push)\n").unwrap(), "owner/repo");
    assert_eq!(remote_repository("fork\thttps://github.com/fork/repo (fetch)\norigin\thttps://github.com/owner/repo (fetch)\n").unwrap(), "owner/repo");
    assert!(
        remote_repository(
            "one\thttps://github.com/one/repo (fetch)\ntwo\thttps://github.com/two/repo (fetch)\n"
        )
        .is_err()
    );
    assert!(remote_repository("origin\thttps://evil.test/owner/repo (fetch)\n").is_err());
}
#[test]
fn patches_validate_paths_counts_and_missing_binary_previews() {
    assert!(
        parse_files(
            r#"[{"filename":"a.txt","status":"added","patch":"@@ -0,0 +1 @@\n+safe"}]"#,
            1
        )
        .is_ok()
    );
    assert!(
        parse_files(r#"[{"filename":"image.png","status":"added"}]"#, 1).unwrap()[0]
            .patch
            .is_none()
    );
    assert!(parse_files(r#"[{"filename":"../outside","status":"added"}]"#, 1).is_err());
    assert!(parse_files("[]", 1).is_err());
    assert!(parse_files("not json", 0).is_err());
}
#[test]
fn github_remote_parser_rejects_foreign_hosts_credentials_and_injection() {
    for url in [
        "git@github.com:owner/repo.git",
        "https://github.com/owner/repo",
        "ssh://git@github.com/owner/repo.git",
    ] {
        assert_eq!(repository(url).unwrap(), "owner/repo");
    }
    for url in [
        "https://evil.test/a/b",
        "https://github.com.evil.test/a/b",
        "https://token@github.com/a/b",
        "git@github.com:a/../b",
        "git@github.com:a/b;whoami",
        "https://github.com/a/b?x=y",
    ] {
        assert!(repository(url).is_err());
    }
    assert!(list("a/b", "invalid", &AtomicBool::new(false)).is_err());
    assert!(detail("a/b", 0, &AtomicBool::new(false)).is_err());
}
