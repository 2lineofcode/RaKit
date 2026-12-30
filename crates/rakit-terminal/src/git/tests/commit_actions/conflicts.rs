use super::*;

#[test]
fn a_rebase_conflict_is_not_automatically_aborted() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let root = repo.commit("root");
    let source = repo.commit("source");
    run(repo.cwd(), &["branch", "source"], &stop).unwrap();
    run(repo.cwd(), &["checkout", "-b", "destination", &root], &stop).unwrap();
    let destination = repo.commit("destination");
    run(repo.cwd(), &["checkout", "source"], &stop).unwrap();
    assert!(
        perform(
            &repo,
            "rebase",
            std::slice::from_ref(&source),
            &destination,
            "",
            ""
        )
        .is_err()
    );
    assert!(repo.path().join(".git/rebase-merge").exists());
    let message = perform(&repo, "reset", &[root], "", "", "hard").unwrap_err();
    assert!(message.contains("Finish or abort"));
    assert!(repo.path().join(".git/rebase-merge").exists());
}

#[test]
fn reword_refuses_an_unmerged_index_even_without_a_sequencer_marker() {
    use std::io::Write;
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    repo.commit("base");
    let head = repo.commit("head");
    let blob = run(repo.cwd(), &["rev-parse", "HEAD:file"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    let mut child = std::process::Command::new("/usr/bin/git")
        .args(["update-index", "--index-info"])
        .current_dir(repo.path())
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    write!(
        child.stdin.take().unwrap(),
        "0 {}\tfile\n100644 {blob} 1\tfile\n100644 {blob} 2\tfile\n100644 {blob} 3\tfile\n",
        "0".repeat(40)
    )
    .unwrap();
    assert!(child.wait().unwrap().success());
    let index = fs::read(repo.path().join(".git/index")).unwrap();
    assert!(
        reword(&repo, &head, "refuse conflict")
            .unwrap_err()
            .contains("existing Git operation")
    );
    assert_eq!(fs::read(repo.path().join(".git/index")).unwrap(), index);
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim(),
        head
    );
}

#[test]
fn failed_stash_apply_preserves_backup_and_conflicts_for_manual_resolution() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    repo.commit("base");
    fs::write(repo.path().join("file"), "saved edit\n").unwrap();
    run(repo.cwd(), &["stash", "push", "-m", "saved"], &stop).unwrap();
    let hash = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).unwrap();
    let head = repo.commit("conflicting committed value");
    assert!(
        perform(&repo, "stash-apply", &[hash.trim().into()], "", "", "")
            .unwrap_err()
            .contains("stash is kept")
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).unwrap(),
        hash
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim(),
        head
    );
    assert!(
        !run(repo.cwd(), &["ls-files", "--unmerged"], &stop)
            .unwrap()
            .is_empty()
    );
}
#[test]
fn stash_reapply_conflict_keeps_backup_and_reports_completed_operation() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let old = repo.commit("old value");
    let head = repo.commit("new value");
    fs::write(repo.path().join("file"), "local draft\n").unwrap();
    let request = stashed_request(&repo, "checkout", &old, "apply");
    let error = deliver(&repo, &request).unwrap_err();
    assert!(error.contains("operation completed"), "{error}");
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim(),
        old
    );
    assert_ne!(head, old);
    assert_eq!(
        run(repo.cwd(), &["show", "refs/stash:file"], &stop).unwrap(),
        "local draft\n"
    );
    assert!(
        !run(repo.cwd(), &["status", "--porcelain"], &stop)
            .unwrap()
            .is_empty()
    );
}
