use super::*;

#[test]
fn compare_and_rebase_use_the_selected_revisions_and_captured_head() {
    let fixture = Repo::new();
    let root = fixture.commit_file("root", "base");
    fixture.git(&["switch", "-c", "destination"]);
    let destination = fixture.commit_file("destination", "onto");
    fixture.git(&["switch", "main"]);
    let old = fixture.commit_file("older", "older");
    let new = fixture.commit_file("newer", "newer");
    let range = format!("{new},{old}");
    let patch = fixture.action("compare", &range, "", "").unwrap();
    assert!(patch.contains("+++ b/newer"));
    assert!(!patch.contains("+++ b/older"));
    let captured = fixture.capture(&range);
    assert!(
        fixture
            .action("rebase", &captured, &new, "")
            .unwrap_err()
            .contains("outside")
    );
    fixture.file("untracked", "dirty");
    assert!(
        fixture
            .action("rebase", &captured, &destination, "")
            .unwrap_err()
            .contains("stash")
    );
    std::fs::remove_file(fixture.path().join("untracked")).unwrap();
    fixture.file(".git/info/exclude", "/destination\n");
    fixture.file("destination", "ignored");
    assert!(
        fixture
            .action("rebase", &captured, &destination, "")
            .unwrap_err()
            .contains("ignored")
    );
    assert_eq!(
        std::fs::read_to_string(fixture.path().join("destination")).unwrap(),
        "ignored"
    );
    std::fs::remove_file(fixture.path().join("destination")).unwrap();
    let wrong_range = fixture.capture(&format!("{new},{root}"));
    assert!(
        fixture
            .action("rebase", &wrong_range, &destination, "")
            .unwrap_err()
            .contains("linear")
    );
    fixture.git(&["branch", "other"]);
    fixture.git(&["switch", "other"]);
    assert!(
        fixture
            .action("rebase", &captured, &destination, "")
            .unwrap_err()
            .contains("HEAD changed")
    );
    fixture.git(&["switch", "main"]);
    fixture.git(&["config", "rebase.updateRefs", "true"]);
    fixture
        .action("rebase", &captured, "refs/heads/destination", "")
        .unwrap();
    assert_eq!(fixture.git(&["rev-parse", "HEAD~2"]), destination);
    assert_eq!(fixture.git(&["rev-parse", "other"]), new);
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");
}

#[test]
fn range_patch_revert_and_delete_use_the_same_ordered_selection() {
    let fixture = Repo::new();
    let base = fixture.commit_file("root", "base");
    let old = fixture.commit_file("older", "older");
    let new = fixture.commit_file("newer", "newer");
    let range = format!("{new},{old}");
    let patch = fixture.action("patch", &range, "", "").unwrap();
    assert!(patch.contains("Subject: [PATCH 1/2] older"));
    assert!(patch.contains("Subject: [PATCH 2/2] newer"));
    assert!(
        fixture
            .action("patch", &format!("{old},{new}"), "", "")
            .is_err()
    );
    let captured = fixture.capture(&range);
    fixture.action("revert", &captured, "", "").unwrap();
    assert_eq!(fixture.git(&["diff", &base, "HEAD"]), "");
    fixture.git(&["reset", "--hard", &new]);
    fixture.action("delete", &captured, "", "").unwrap();
    assert_eq!(fixture.git(&["rev-parse", "HEAD"]), base);
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");
}

#[test]
fn performs_every_commit_operation_using_real_git_fixtures() {
    for kind in [
        "revert", "rebase", "delete", "squash", "fixup", "checkout", "reset", "branch", "tag",
        "info", "compare", "patch",
    ] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let root = repo.commit("root");
        let one = repo.commit("first message");
        let two = repo.commit("second message");
        let hashes = if matches!(kind, "checkout" | "reset" | "branch" | "tag") {
            vec![one.clone()]
        } else {
            vec![two.clone(), one.clone()]
        };
        let file_before = fs::metadata(repo.path().join("file"))
            .unwrap()
            .modified()
            .unwrap();
        let out = perform(&repo, kind, &hashes, &root, "new-name", "mixed")
            .unwrap_or_else(|error| panic!("{kind}: {error}"));
        match kind {
            "delete" => assert_eq!(
                run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                    .unwrap()
                    .trim(),
                root
            ),
            "squash" | "fixup" => {
                assert_eq!(
                    fs::metadata(repo.path().join("file"))
                        .unwrap()
                        .modified()
                        .unwrap(),
                    file_before,
                    "{kind} must not rewrite working files"
                );
                let message =
                    run(repo.cwd(), &["show", "-s", "--format=%B", "HEAD"], &stop).unwrap();
                assert!(message.contains("first message"));
                assert_eq!(message.contains("second message"), kind == "squash");
                assert_eq!(
                    run(repo.cwd(), &["rev-list", "--count", "HEAD"], &stop)
                        .unwrap()
                        .trim(),
                    "2"
                );
            }
            "branch" => assert_eq!(
                run(repo.cwd(), &["rev-parse", "new-name"], &stop)
                    .unwrap()
                    .trim(),
                one
            ),
            "tag" => assert_eq!(
                run(repo.cwd(), &["rev-parse", "refs/tags/new-name"], &stop)
                    .unwrap()
                    .trim(),
                one
            ),
            "info" => assert!(out.contains("second message")),
            "patch" => assert!(out.contains("Subject:")),
            "checkout" | "reset" => assert_eq!(
                run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                    .unwrap()
                    .trim(),
                one
            ),
            _ => {}
        }
    }
}
#[test]
fn compare_patch_and_summary_cover_the_whole_repo_with_relative_diff_config() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let one = repo.commit("one");
    let two = repo.commit("two");
    fs::create_dir(repo.path().join("nested")).unwrap();
    run(repo.cwd(), &["config", "diff.relative", "true"], &stop).unwrap();
    for action in ["compare", "patch"] {
        let request = Request {
            stash: String::new(),
            stash_message: String::new(),
            action: action.into(),
            hashes: vec![two.clone(), one.clone()],
            head: String::new(),
            reference: String::new(),
            destination: String::new(),
            name: String::new(),
            message: String::new(),
            mode: String::new(),
        };
        let out = result(
            local(
                repo.path().join("nested").to_str().unwrap(),
                &request.payload().unwrap(),
                &request.message,
                &stop,
            )
            .unwrap(),
            action,
        )
        .unwrap();
        assert!(out.contains("diff --git a/file b/file"), "{action}");
    }
    fs::write(repo.path().join("file"), "draft\n").unwrap();
    let summary =
        crate::git::summary::inspect(repo.path().join("nested").to_str().unwrap(), &stop).unwrap();
    assert_eq!(summary.files, 1);
    assert!(summary.lines.unwrap().added > 0);
}
