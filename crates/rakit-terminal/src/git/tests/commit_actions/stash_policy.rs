use super::*;

#[test]
fn confirmed_stash_preserves_staging_untracked_ignored_and_existing_stashes() {
    let stop = AtomicBool::new(false);
    for policy in ["apply", "keep"] {
        let repo = Repo::new();
        let head = repo.commit("base");
        fs::write(repo.path().join("file"), "earlier draft\n").unwrap();
        run(
            repo.cwd(),
            &["stash", "push", "-m", "existing backup"],
            &stop,
        )
        .unwrap();
        let previous_stash = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).unwrap();
        fs::write(repo.path().join("file"), "staged draft\n").unwrap();
        run(repo.cwd(), &["add", "file"], &stop).unwrap();
        fs::write(repo.path().join("file"), "unstaged draft\n").unwrap();
        fs::write(repo.path().join("new file 日本"), "untracked draft").unwrap();
        fs::write(repo.path().join(".git/info/exclude"), "ignored\n").unwrap();
        fs::write(repo.path().join("ignored"), "private ignored").unwrap();
        let status = run(repo.cwd(), &["status", "--porcelain"], &stop).unwrap();
        let cached = run(repo.cwd(), &["diff", "--cached"], &stop).unwrap();
        let request = stashed_request(&repo, "reword", &head, policy);
        let receipt = deliver(&repo, &request).unwrap();
        assert!(receipt.contains(if policy == "apply" {
            "reapplied"
        } else {
            "remain saved"
        }));
        assert_ne!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            head
        );
        assert_eq!(
            run(repo.cwd(), &["show", "-s", "--format=%s", "HEAD"], &stop)
                .unwrap()
                .trim(),
            "edited with dirty files"
        );
        assert_eq!(
            fs::read_to_string(repo.path().join("ignored")).unwrap(),
            "private ignored"
        );
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "stash@{1}"], &stop).unwrap(),
            previous_stash
        );
        assert!(
            run(
                repo.cwd(),
                &["show", "-s", "--format=%s", "refs/stash"],
                &stop
            )
            .unwrap()
            .contains("draft 日本 $() `literal`")
        );
        if policy == "apply" {
            assert_eq!(
                run(repo.cwd(), &["status", "--porcelain"], &stop).unwrap(),
                status
            );
            assert_eq!(
                run(repo.cwd(), &["diff", "--cached"], &stop).unwrap(),
                cached
            );
            assert_eq!(
                fs::read_to_string(repo.path().join("file")).unwrap(),
                "unstaged draft\n"
            );
            assert_eq!(
                fs::read_to_string(repo.path().join("new file 日本")).unwrap(),
                "untracked draft"
            );
        } else {
            assert!(
                run(repo.cwd(), &["status", "--porcelain"], &stop)
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(
                run(repo.cwd(), &["show", "refs/stash:file"], &stop).unwrap(),
                "unstaged draft\n"
            );
            assert_eq!(
                run(repo.cwd(), &["show", "refs/stash^2:file"], &stop).unwrap(),
                "staged draft\n"
            );
            assert_eq!(
                run(repo.cwd(), &["show", "refs/stash^3:new file 日本"], &stop).unwrap(),
                "untracked draft"
            );
        }
    }
}

#[test]
fn stashing_rejects_stale_pending_and_invalid_requests_and_retains_failure_backup() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let head = repo.commit("base");
    let mut request = stashed_request(&repo, "reword", &head, "apply");
    fs::write(repo.path().join("file"), "draft\n").unwrap();
    request.head = "a".repeat(40);
    assert!(
        deliver(&repo, &request)
            .unwrap_err()
            .contains("HEAD changed")
    );
    request.head = head.clone();
    fs::create_dir(repo.path().join(".git/rebase-merge")).unwrap();
    assert!(
        deliver(&repo, &request)
            .unwrap_err()
            .contains("existing Git operation")
    );
    fs::remove_dir(repo.path().join(".git/rebase-merge")).unwrap();
    assert!(run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).is_err());
    assert_eq!(
        fs::read_to_string(repo.path().join("file")).unwrap(),
        "draft\n"
    );
    request.stash_message = "x".repeat(129);
    assert!(request.payload().is_err());
    request.stash_message = "bad\nmessage".into();
    assert!(request.payload().is_err());
    request.stash_message.clear();
    request.stash = "invalid".into();
    assert!(request.payload().is_err());
    request.stash = "apply".into();
    request.action = "info".into();
    assert!(request.payload().is_err());
    request.action = "reword".into();
    run(repo.cwd(), &["config", "commit.gpgsign", "true"], &stop).unwrap();
    run(
        repo.cwd(),
        &["config", "gpg.program", "/usr/bin/false"],
        &stop,
    )
    .unwrap();
    assert!(
        deliver(&repo, &request)
            .unwrap_err()
            .contains("saved in Stashes")
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim(),
        head
    );
    assert_eq!(
        run(repo.cwd(), &["show", "refs/stash:file"], &stop).unwrap(),
        "draft\n"
    );
    assert!(
        run(repo.cwd(), &["status", "--porcelain"], &stop)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn development_stash_guard_covers_nested_symlink_and_parent_checkouts() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    repo.commit("base");
    fs::create_dir_all(repo.path().join("app/src")).unwrap();
    let source = repo.path().join("app");
    fs::write(repo.path().join("file"), "KEEP DRAFT\n").unwrap();
    let index = fs::read(repo.path().join(".git/index")).unwrap();
    for cwd in [repo.path().to_owned(), source.join("src")] {
        assert!(
            protect_development_checkout(cwd.to_str().unwrap(), &source, &stop)
                .unwrap_err()
                .contains("cannot change its own source")
        );
    }
    let link = repo.path().join("app-link");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    assert!(protect_development_checkout(link.to_str().unwrap(), &link, &stop).is_err());
    let other = Repo::new();
    other.commit("another checkout");
    assert!(protect_development_checkout(other.cwd(), &source, &stop).is_ok());
    // A nested repository is still inside watched source.
    run(source.to_str().unwrap(), &["init", "-q"], &stop).unwrap();
    assert!(protect_development_checkout(source.to_str().unwrap(), repo.path(), &stop).is_err());
    assert_eq!(
        fs::read_to_string(repo.path().join("file")).unwrap(),
        "KEEP DRAFT\n"
    );
    assert_eq!(fs::read(repo.path().join(".git/index")).unwrap(), index);
    assert!(run(repo.cwd(), &["rev-parse", "--verify", "refs/stash"], &stop).is_err());
    if cfg!(debug_assertions) {
        let own = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap();
        for payload in ["context:::::::stash-v1:apply:", "stash-apply::::::"] {
            let error = local(own.to_str().unwrap(), payload, "", &stop).unwrap_err();
            assert!(error.contains("cannot change its own source"));
        }
    }
}

#[test]
fn a_dirty_checkout_can_be_retried_with_a_stash_that_is_reapplied() {
    let repo = Repo::new();
    let first = repo.commit("first");
    repo.commit("second");
    fs::write(repo.path().join("local"), "kept\n").unwrap();
    let stop = AtomicBool::new(false);
    let run_it =
        |mode: &str| crate::git::commit_action(repo.cwd(), "checkout", &first, "", mode, "", &stop);
    assert_eq!(
        run_it("").unwrap_err(),
        "Commit or stash changes before changing revisions."
    );
    assert!(
        run_it("\u{1f}apply")
            .unwrap()
            .starts_with("Operation completed")
    );
    assert_eq!(
        fs::read_to_string(repo.path().join("local")).unwrap(),
        "kept\n"
    );
}
