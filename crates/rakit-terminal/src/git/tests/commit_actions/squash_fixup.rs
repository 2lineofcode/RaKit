use super::*;

#[test]
fn squash_and_fixup_preserve_descendant_tree_and_block_pending_operations() {
    let fixture = Repo::new();
    fixture.commit_file("root", "base");
    let old = fixture.commit_file("older", "older");
    let new = fixture.commit_file("newer", "newer");
    let descendant = fixture.commit_file("descendant", "descendant");
    let tree = fixture.git(&["rev-parse", "HEAD^{tree}"]);
    let range = format!("{new},{old}");
    let captured = fixture.capture(&range);
    let draft = fixture.action("message", &range, "", "").unwrap();
    assert!(draft.find("older").unwrap() < draft.find("newer").unwrap());
    assert_eq!(draft.matches("message body").count(), 2);
    fixture.file(".git/MERGE_HEAD", &new);
    assert!(
        fixture
            .action("squash", &captured, "", &draft)
            .unwrap_err()
            .contains("existing Git operation")
    );
    std::fs::remove_file(fixture.path().join(".git/MERGE_HEAD")).unwrap();
    assert!(
        fixture
            .action("squash", &captured, "", &"a".repeat(8193))
            .is_err()
    );
    fixture
        .action("squash", &captured, "", "Combined\n\nFull message")
        .unwrap();
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%B", "HEAD^"]),
        "Combined\n\nFull message"
    );
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%B"]),
        "descendant\n\nmessage body"
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD^{tree}"]), tree);
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    fixture.git(&["reset", "--hard", &descendant]);
    fixture.action("fixup", &captured, "", "").unwrap();
    assert_eq!(
        fixture.git(&["log", "-1", "--format=%B", "HEAD^"]),
        "older\n\nmessage body"
    );
    assert_eq!(fixture.git(&["rev-parse", "HEAD^{tree}"]), tree);
    assert_eq!(fixture.git(&["status", "--porcelain"]), "");
}

#[test]
fn squash_and_fixup_can_include_the_root() {
    for kind in ["squash", "fixup"] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let root = repo.commit("root");
        let one = repo.commit("one");
        let two = repo.commit("two");
        perform(&repo, kind, &[two, one, root], "", "", "").unwrap();
        assert_eq!(
            run(repo.cwd(), &["rev-list", "--count", "HEAD"], &stop)
                .unwrap()
                .trim(),
            "1"
        );
    }
}

#[test]
fn squash_and_fixup_older_ranges_preserve_descendants_and_only_publish_current_branch() {
    for action in ["squash", "fixup"] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let original: Vec<_> = (0..=5).map(|n| repo.commit(&format!("body {n}"))).collect();
        run(repo.cwd(), &["branch", "preserved"], &stop).unwrap();
        let index = fs::read(repo.path().join(".git/index")).unwrap();
        let worktree = fs::read(repo.path().join("file")).unwrap();

        perform(
            &repo,
            action,
            &[original[3].clone(), original[1].clone()],
            "",
            "",
            "",
        )
        .expect_err("non-contiguous ranges must be rejected");
        perform(
            &repo,
            action,
            &[
                original[3].clone(),
                original[2].clone(),
                original[1].clone(),
            ],
            "",
            "",
            "",
        )
        .unwrap();

        let rewritten = run(repo.cwd(), &["rev-list", "--reverse", "HEAD"], &stop).unwrap();
        let rewritten: Vec<_> = rewritten.lines().collect();
        assert_eq!(rewritten.len(), 4);
        assert_eq!(rewritten[0], original[0]);
        let message =
            |hash: &str| run(repo.cwd(), &["show", "-s", "--format=%B", hash], &stop).unwrap();
        if action == "fixup" {
            assert_eq!(message(rewritten[1]), message(&original[1]));
        } else {
            assert!(message(rewritten[1]).starts_with("first message\n\nsecond message"));
        }
        for (new, prior) in rewritten[1..].iter().zip(&original[3..]) {
            let tree = |hash: &str| {
                run(
                    repo.cwd(),
                    &["rev-parse", &format!("{hash}^{{tree}}")],
                    &stop,
                )
                .unwrap()
            };
            assert_ne!(*new, prior);
            assert_eq!(tree(new), tree(prior));
        }
        for (new, prior) in rewritten[2..].iter().zip(&original[4..]) {
            let metadata = |hash: &str| {
                run(
                    repo.cwd(),
                    &["show", "-s", "--format=%an%x00%ae%x00%aI%x00%B", hash],
                    &stop,
                )
                .unwrap()
            };
            assert_eq!(metadata(new), metadata(prior));
        }
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "preserved"], &stop)
                .unwrap()
                .trim(),
            original[5]
        );
        assert_eq!(fs::read(repo.path().join(".git/index")).unwrap(), index);
        assert_eq!(fs::read(repo.path().join("file")).unwrap(), worktree);
    }
}

#[test]
fn older_rewrites_refuse_new_work_before_publishing() {
    use std::os::unix::fs::PermissionsExt;
    for (action, shell, change, error) in [
        (
            "squash",
            "/bin/bash",
            "printf external >file",
            "Commit or stash",
        ),
        (
            "fixup",
            "/bin/zsh",
            "touch .git/MERGE_HEAD",
            "existing Git operation",
        ),
    ] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let oldest = repo.commit("oldest");
        let selected = repo.commit("selected");
        let head = repo.commit("head");
        let ctx = context(&local(repo.cwd(), "context::::::", "", &stop).unwrap()).unwrap();
        let request = Request {
            action: action.into(),
            hashes: vec![selected, oldest],
            head: ctx.head,
            reference: ctx.reference,
            message: if action == "squash" {
                "combined".into()
            } else {
                String::new()
            },
            destination: String::new(),
            name: String::new(),
            mode: String::new(),
            stash: String::new(),
            stash_message: String::new(),
        };
        let wrapper = repo.path().join(".git/git-wrapper");
        fs::write(&wrapper, format!("#!/bin/sh\nfor arg do\n  if [ \"$arg\" = commit-tree ]; then\n    /usr/bin/git \"$@\" || exit\n    {change}\n    exit\n  fi\ndone\nexec /usr/bin/git \"$@\"\n")).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
        let work = repo.path().join(".git/action");
        fs::create_dir(&work).unwrap();
        let mut command = std::process::Command::new(shell);
        command
            .current_dir(repo.cwd())
            .args([
                "-c",
                concat!(
                    include_str!("../../commit_actions.sh"),
                    "\n_rakit_commit_action \"$1\" \"$2\" \"$3\"\n"
                ),
                "fixture",
                &request.payload().unwrap(),
            ])
            .arg(&wrapper)
            .arg(&work)
            .env("RAKIT_COMMIT_MESSAGE_HEX", hex_message(&request.message));
        let index = fs::read(repo.path().join(".git/index")).unwrap();
        let output = crate::process_wait::run_prepared_grouped(
            command,
            &stop,
            std::time::Duration::from_secs(15),
        )
        .unwrap();
        let reason = result(output.stdout, action).unwrap_err();
        assert!(reason.contains(error), "{action}: {reason}");
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            head
        );
        assert_eq!(fs::read(repo.path().join(".git/index")).unwrap(), index);
        if action == "squash" {
            assert_eq!(
                fs::read_to_string(repo.path().join("file")).unwrap(),
                "external"
            );
        } else {
            assert!(repo.path().join(".git/MERGE_HEAD").exists());
        }
    }
}

#[test]
fn five_commit_squash_uses_edited_message_and_preserves_tree_and_other_refs() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let base = repo.commit("base");
    let mut hashes: Vec<_> = (1..=5)
        .map(|n| repo.commit(&format!("message {n}\n\nbody {n}")))
        .collect();
    let old_head = hashes.last().unwrap().clone();
    run(repo.cwd(), &["branch", "preserved", &old_head], &stop).unwrap();
    run(repo.cwd(), &["config", "rebase.updateRefs", "true"], &stop).unwrap();
    let tree = run(repo.cwd(), &["rev-parse", "HEAD^{tree}"], &stop).unwrap();
    hashes.reverse();
    let ctx = context(&local(repo.cwd(), "context::::::", "", &stop).unwrap()).unwrap();
    let mut request = Request {
        stash: String::new(),
        stash_message: String::new(),
        action: "message".into(),
        hashes,
        head: ctx.head,
        reference: ctx.reference,
        destination: String::new(),
        name: String::new(),
        mode: String::new(),
        message: String::new(),
    };
    let draft = result(
        local(repo.cwd(), &request.payload().unwrap(), "", &stop).unwrap(),
        "message",
    )
    .unwrap();
    assert!(draft.find("body 1").unwrap() < draft.find("body 5").unwrap());
    let file_before = fs::metadata(repo.path().join("file"))
        .unwrap()
        .modified()
        .unwrap();
    let index_before = fs::metadata(repo.path().join(".git/index"))
        .unwrap()
        .modified()
        .unwrap();
    let author = run(
        repo.cwd(),
        &["show", "-s", "--format=%an%n%ae%n%aI", &request.hashes[4]],
        &stop,
    )
    .unwrap();
    run(
        repo.cwd(),
        &["config", "user.name", "Current Committer"],
        &stop,
    )
    .unwrap();
    request.action = "squash".into();
    request.message = format!(
        "Edited 日本 squash\n\n# intentional comment\n{}\n",
        "literal $() `text` : ' body\n".repeat(80)
    );
    result(
        local(
            repo.cwd(),
            &request.payload().unwrap(),
            &request.message,
            &stop,
        )
        .unwrap(),
        "squash",
    )
    .unwrap();
    assert_eq!(
        run(repo.cwd(), &["show", "-s", "--format=%B", "HEAD"], &stop)
            .unwrap()
            .trim_end(),
        request.message.trim_end()
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD^{tree}"], &stop).unwrap(),
        tree
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD^"], &stop)
            .unwrap()
            .trim(),
        base
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "preserved"], &stop)
            .unwrap()
            .trim(),
        old_head
    );
    assert_eq!(
        fs::metadata(repo.path().join("file"))
            .unwrap()
            .modified()
            .unwrap(),
        file_before,
        "squash must not replay working files through dev watchers"
    );
    assert_eq!(
        fs::metadata(repo.path().join(".git/index"))
            .unwrap()
            .modified()
            .unwrap(),
        index_before,
        "squash must leave the index untouched"
    );
    assert_eq!(
        run(
            repo.cwd(),
            &["show", "-s", "--format=%an%n%ae%n%aI", "HEAD"],
            &stop
        )
        .unwrap(),
        author
    );
    assert_eq!(
        run(repo.cwd(), &["show", "-s", "--format=%cn", "HEAD"], &stop)
            .unwrap()
            .trim(),
        "Current Committer"
    );
    assert!(!repo.path().join(".git/rebase-merge").exists());
    request.message = " ".into();
    assert!(request.payload().is_err());
    request.message = "x".repeat(8193);
    assert!(request.payload().is_err());
    request.message = "nul\0message".into();
    assert!(request.payload().is_err());
}

#[test]
fn squash_preparation_and_reference_failures_preserve_the_original_head_and_index() {
    use std::os::unix::fs::PermissionsExt;
    for failure in ["signing", "reference"] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        repo.commit("base");
        let one = repo.commit("one");
        let two = repo.commit("two");
        let index = fs::read(repo.path().join(".git/index")).unwrap();
        let file_before = fs::metadata(repo.path().join("file"))
            .unwrap()
            .modified()
            .unwrap();
        if failure == "signing" {
            run(repo.cwd(), &["config", "commit.gpgsign", "true"], &stop).unwrap();
            run(
                repo.cwd(),
                &["config", "gpg.program", "/usr/bin/false"],
                &stop,
            )
            .unwrap();
        } else {
            let hook = repo.path().join(".git/hooks/reference-transaction");
            fs::write(&hook, "#!/bin/sh\n[ \"$1\" != prepared ]\n").unwrap();
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
            run(
                repo.cwd(),
                &["config", "core.hooksPath", ".git/hooks"],
                &stop,
            )
            .unwrap();
        }
        assert!(
            perform(&repo, "squash", &[two.clone(), one.clone()], "", "", "").is_err(),
            "{failure} must fail"
        );
        assert!(
            reword(&repo, &one, "edited ancestor").is_err(),
            "{failure}: reword must fail without moving HEAD"
        );
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            two,
            "{failure}: branch must remain unchanged"
        );
        assert_eq!(fs::read(repo.path().join(".git/index")).unwrap(), index);
        assert_eq!(
            fs::metadata(repo.path().join("file"))
                .unwrap()
                .modified()
                .unwrap(),
            file_before
        );
        assert!(!repo.path().join(".git/rebase-merge").exists());
    }
}
