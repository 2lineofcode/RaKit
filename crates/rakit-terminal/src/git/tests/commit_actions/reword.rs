use super::*;

#[test]
fn reword_head_old_commit_and_root_preserves_trees_authors_and_other_refs() {
    for selected in 0..3 {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let mut original = [
            repo.commit("root body"),
            repo.commit("one body"),
            repo.commit("two body"),
        ];
        run(
            repo.cwd(),
            &[
                "commit",
                "--amend",
                "--cleanup=verbatim",
                "-m",
                "two body\n\n\n",
            ],
            &stop,
        )
        .unwrap();
        original[2] = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim()
            .to_owned();
        run(repo.cwd(), &["branch", "preserved"], &stop).unwrap();
        run(repo.cwd(), &["config", "user.name", "New Committer"], &stop).unwrap();
        let file_before = fs::metadata(repo.path().join("file"))
            .unwrap()
            .modified()
            .unwrap();
        let index_before = fs::read(repo.path().join(".git/index")).unwrap();
        let message = "Edited 日本\n\n# literal $() `text` : ' body\n";
        reword(&repo, &original[selected], message).unwrap();
        let rewritten = run(repo.cwd(), &["rev-list", "--reverse", "HEAD"], &stop).unwrap();
        let rewritten: Vec<_> = rewritten.lines().collect();
        assert_eq!(rewritten.len(), 3);
        for n in 0..3 {
            if n < selected {
                assert_eq!(rewritten[n], original[n]);
            } else {
                assert_ne!(rewritten[n], original[n]);
            }
            assert_eq!(
                run(
                    repo.cwd(),
                    &["rev-parse", &format!("{}^{{tree}}", rewritten[n])],
                    &stop
                )
                .unwrap(),
                run(
                    repo.cwd(),
                    &["rev-parse", &format!("{}^{{tree}}", original[n])],
                    &stop
                )
                .unwrap()
            );
            assert_eq!(
                run(
                    repo.cwd(),
                    &["show", "-s", "--format=%an%n%ae%n%aI", rewritten[n]],
                    &stop
                )
                .unwrap(),
                run(
                    repo.cwd(),
                    &["show", "-s", "--format=%an%n%ae%n%aI", &original[n]],
                    &stop
                )
                .unwrap()
            );
            let object = run(repo.cwd(), &["cat-file", "commit", rewritten[n]], &stop).unwrap();
            let body = object.split_once("\n\n").unwrap().1;
            if n == selected {
                assert_eq!(body, message);
            } else {
                let old = run(repo.cwd(), &["cat-file", "commit", &original[n]], &stop).unwrap();
                assert_eq!(body, old.split_once("\n\n").unwrap().1);
            }
        }
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "preserved"], &stop)
                .unwrap()
                .trim(),
            original[2]
        );
        assert_eq!(
            fs::metadata(repo.path().join("file"))
                .unwrap()
                .modified()
                .unwrap(),
            file_before
        );
        assert_eq!(
            fs::read(repo.path().join(".git/index")).unwrap(),
            index_before
        );
        assert!(!repo.path().join(".git/rebase-merge").exists());
    }
}

#[test]
fn reword_refuses_invalid_messages_detached_unreachable_and_merge_histories() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let root = repo.commit("root");
    let head = repo.commit("head");
    for invalid in [" ".to_owned(), "x".repeat(8193), "bad\0message".to_owned()] {
        assert!(reword(&repo, &head, &invalid).is_err());
    }

    let reference = run(repo.cwd(), &["symbolic-ref", "--short", "HEAD"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    run(repo.cwd(), &["switch", "-c", "side", &root], &stop).unwrap();
    fs::write(repo.path().join("side-file"), "side").unwrap();
    run(repo.cwd(), &["add", "side-file"], &stop).unwrap();
    run(repo.cwd(), &["commit", "-m", "side"], &stop).unwrap();
    let side = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    run(repo.cwd(), &["switch", &reference], &stop).unwrap();
    assert!(
        reword(&repo, &side, "edited")
            .unwrap_err()
            .contains("linear history")
    );
    run(repo.cwd(), &["switch", "--detach", &head], &stop).unwrap();
    assert!(
        reword(&repo, &head, "edited")
            .unwrap_err()
            .contains("linear history")
    );
    run(repo.cwd(), &["switch", &reference], &stop).unwrap();
    run(
        repo.cwd(),
        &["merge", "--no-ff", "--no-edit", "side"],
        &stop,
    )
    .unwrap();
    let merged = run(repo.cwd(), &["rev-parse", "HEAD"], &stop).unwrap();
    assert!(
        reword(&repo, &root, "edited")
            .unwrap_err()
            .contains("linear history")
    );
    assert!(
        reword(&repo, merged.trim(), "edited")
            .unwrap_err()
            .contains("linear history")
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop).unwrap(),
        merged
    );
}

#[test]
fn reword_rejects_excessive_chain_before_moving_the_branch() {
    use std::fmt::Write as _;
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let root = repo.commit("root");
    let reference = run(repo.cwd(), &["symbolic-ref", "HEAD"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    let mut input = String::new();
    for n in 1..=1000 {
        writeln!(input,"commit {reference}\nmark :{n}\nauthor Fixture <fixture@example.invalid> 1700000000 +0000\ncommitter Fixture <fixture@example.invalid> 1700000000 +0000\ndata 2\nm\nfrom {}\n",if n==1 {root.clone()} else {format!(":{}",n-1)}).unwrap();
    }
    let path = repo.path().join(".git/import-fixture");
    fs::write(&path, input).unwrap();
    let output = Command::new("/usr/bin/git")
        .args(["fast-import", "--quiet"])
        .current_dir(repo.cwd())
        .stdin(fs::File::open(path).unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let before = run(repo.cwd(), &["rev-parse", "HEAD"], &stop).unwrap();
    assert!(
        reword(&repo, &root, "edited")
            .unwrap_err()
            .contains("at most 1,000")
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop).unwrap(),
        before
    );
}

#[test]
fn reword_preserves_ignored_files_present_in_old_commit_trees() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    repo.commit("base");
    fs::write(repo.path().join("private"), "tracked before").unwrap();
    run(repo.cwd(), &["add", "private"], &stop).unwrap();
    run(repo.cwd(), &["commit", "-m", "old subject"], &stop).unwrap();
    let selected = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    run(repo.cwd(), &["rm", "private"], &stop).unwrap();
    run(repo.cwd(), &["commit", "-m", "remove private"], &stop).unwrap();
    fs::write(repo.path().join(".git/info/exclude"), "private\n").unwrap();
    fs::write(repo.path().join("private"), "KEEP PRIVATE").unwrap();
    let before = fs::metadata(repo.path().join("private"))
        .unwrap()
        .modified()
        .unwrap();
    reword(&repo, &selected, "new subject").unwrap();
    assert_eq!(
        fs::read_to_string(repo.path().join("private")).unwrap(),
        "KEEP PRIVATE"
    );
    assert_eq!(
        fs::metadata(repo.path().join("private"))
            .unwrap()
            .modified()
            .unwrap(),
        before
    );
}

#[test]
fn reword_does_not_publish_partial_results_for_oversized_or_nul_descendant_messages() {
    for binary in [false, true] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let root = repo.commit("root");
        repo.commit("head");
        let object = run(repo.cwd(), &["cat-file", "commit", "HEAD"], &stop).unwrap();
        let headers = object.split_once("\n\n").unwrap().0;
        let mut raw = format!("{headers}\n\n").into_bytes();
        if binary {
            raw.extend_from_slice(b"descendant\0message\n");
        } else {
            raw.extend(vec![b'x'; 131073]);
        }
        fs::write(repo.path().join(".git/raw-commit"), raw).unwrap();
        let hash = run(
            repo.cwd(),
            &[
                "hash-object",
                "--literally",
                "-t",
                "commit",
                "-w",
                ".git/raw-commit",
            ],
            &stop,
        )
        .unwrap()
        .trim()
        .to_owned();
        run(repo.cwd(), &["update-ref", "HEAD", &hash], &stop).unwrap();
        let index = fs::read(repo.path().join(".git/index")).unwrap();
        assert!(
            reword(&repo, &root, "new root message").is_err(),
            "binary={binary}"
        );
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            hash
        );
        assert_eq!(fs::read(repo.path().join(".git/index")).unwrap(), index);
    }
}

#[test]
fn reword_dirty_head_and_ancestor_preserves_index_files_and_does_not_stash() {
    for ancestor in [false, true] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let root = repo.commit("root");
        let head = repo.commit("head");
        let target = if ancestor { root } else { head.clone() };
        fs::write(repo.path().join("file"), "STAGED DRAFT\n").unwrap();
        run(repo.cwd(), &["add", "file"], &stop).unwrap();
        fs::write(repo.path().join("file"), "UNSTAGED DRAFT\n").unwrap();
        fs::write(repo.path().join("new draft"), "UNTRACKED\n").unwrap();
        let before = fs::read(repo.path().join(".git/index")).unwrap();
        let modified = fs::metadata(repo.path().join("file"))
            .unwrap()
            .modified()
            .unwrap();
        let status = run(repo.cwd(), &["status", "--porcelain"], &stop).unwrap();
        let tree = run(repo.cwd(), &["rev-parse", "HEAD^{tree}"], &stop).unwrap();
        reword(&repo, &target, "edited without stash").unwrap();
        assert_eq!(fs::read(repo.path().join(".git/index")).unwrap(), before);
        assert_eq!(
            fs::metadata(repo.path().join("file"))
                .unwrap()
                .modified()
                .unwrap(),
            modified
        );
        assert_eq!(
            fs::read_to_string(repo.path().join("file")).unwrap(),
            "UNSTAGED DRAFT\n"
        );
        assert_eq!(
            fs::read_to_string(repo.path().join("new draft")).unwrap(),
            "UNTRACKED\n"
        );
        assert_eq!(
            run(repo.cwd(), &["show", ":file"], &stop).unwrap(),
            "STAGED DRAFT\n"
        );
        assert_eq!(
            run(repo.cwd(), &["status", "--porcelain"], &stop).unwrap(),
            status
        );
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "HEAD^{tree}"], &stop).unwrap(),
            tree
        );
        assert!(run(repo.cwd(), &["rev-parse", "--verify", "refs/stash"], &stop).is_err());
        assert_ne!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            head
        );
    }
}
