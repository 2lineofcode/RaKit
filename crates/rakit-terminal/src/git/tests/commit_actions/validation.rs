use super::*;

#[test]
fn validates_bounded_explicit_selection() {
    let mut request = Request {
        stash: String::new(),
        stash_message: String::new(),
        action: "reset".into(),
        hashes: vec!["a".repeat(40)],
        head: "b".repeat(40),
        reference: "refs/heads/main".into(),
        destination: String::new(),
        name: String::new(),
        message: String::new(),
        mode: "mixed".into(),
    };
    assert!(request.payload().is_ok());
    request.name = "bad:field".into();
    assert!(request.payload().is_err());
    request.name.clear();
    request.hashes = vec!["a".repeat(40); 11];
    assert!(request.payload().is_err());
    assert!(result("commit-action-v1\nfailed\n".into(), "reset").is_err());
    assert_eq!(
        result(
            "commit-message-v1\ncommit-action-v1\nok\n".into(),
            "message"
        )
        .unwrap(),
        "commit-action-v1\nok\n"
    );
    request.action = "reword".into();
    request.hashes = vec!["a".repeat(40)];
    request.message = "edited".into();
    request.mode.clear();
    assert!(request.payload().is_ok());
    request.hashes.push("c".repeat(40));
    assert!(request.payload().is_err());
    for action in ["stash-apply", "stash-delete"] {
        request.action = action.into();
        request.message.clear();
        request.hashes.truncate(1);
        assert!(request.payload().is_ok());
        request.stash = "apply".into();
        assert!(request.payload().is_err());
        request.stash.clear();
        request.hashes.push("c".repeat(40));
        assert!(request.payload().is_err());
    }
}

#[test]
fn rejects_dirty_stale_and_noncontiguous_history_without_mutation() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let root = repo.commit("root");
    let one = repo.commit("one");
    let two = repo.commit("two");
    assert!(perform(&repo, "delete", &[two.clone(), root.clone()], "", "", "").is_err());
    fs::write(repo.path().join("draft"), "preserve").unwrap();
    assert!(perform(&repo, "reset", std::slice::from_ref(&root), "", "", "hard").is_err());
    assert_eq!(
        fs::read_to_string(repo.path().join("draft")).unwrap(),
        "preserve"
    );
    fs::remove_file(repo.path().join("draft")).unwrap();
    let request = Request {
        stash: String::new(),
        stash_message: String::new(),
        action: "delete".into(),
        hashes: vec![two.clone(), one],
        head: root,
        reference: run(repo.cwd(), &["symbolic-ref", "HEAD"], &stop)
            .unwrap()
            .trim()
            .into(),
        destination: String::new(),
        name: String::new(),
        message: String::new(),
        mode: String::new(),
    };
    assert!(
        result(
            local(
                repo.cwd(),
                &request.payload().unwrap(),
                &request.message,
                &stop
            )
            .unwrap(),
            "delete"
        )
        .unwrap_err()
        .contains("HEAD changed")
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim(),
        two
    );
}

#[test]
fn batched_metadata_requires_commit_objects_and_an_exact_ordered_range() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let root = repo.commit("root");
    let one = repo.commit("one");
    let two = repo.commit("two");
    fs::write(repo.path().join(".git/blob"), "not a commit").unwrap();
    let blob = run(repo.cwd(), &["hash-object", "-w", "--", ".git/blob"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    run(
        repo.cwd(),
        &[
            "-c",
            "tag.gpgsign=false",
            "tag",
            "-a",
            "-m",
            "tag body",
            "annotated",
        ],
        &stop,
    )
    .unwrap();
    let tag = run(repo.cwd(), &["rev-parse", "refs/tags/annotated"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    for hashes in [
        vec![blob],
        vec![tag],
        vec![two.clone(), root],
        vec![one.clone(), two.clone()],
        vec![two.clone(), two.clone()],
    ] {
        assert!(
            perform(&repo, "patch", &hashes, "", "", "").is_err(),
            "invalid object/range must be refused"
        );
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            two
        );
    }
    run(repo.cwd(), &["config", "log.follow", "true"], &stop).unwrap();
    assert!(
        perform(&repo, "info", &[two.clone(), one.clone()], "", "", "")
            .unwrap()
            .contains("one")
    );
    assert!(
        perform(&repo, "patch", &[two, one], "", "", "")
            .unwrap()
            .contains("Subject:")
    );
}
