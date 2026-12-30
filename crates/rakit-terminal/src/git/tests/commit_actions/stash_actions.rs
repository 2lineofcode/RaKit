use super::*;

#[test]
fn stash_actions_apply_with_index_and_delete_only_the_selected_backup() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let head = repo.commit("base");
    fs::write(repo.path().join("file"), "staged\n").unwrap();
    run(repo.cwd(), &["add", "file"], &stop).unwrap();
    fs::write(repo.path().join("file"), "working\n").unwrap();
    fs::write(repo.path().join("new file"), "untracked\n").unwrap();
    run(
        repo.cwd(),
        &[
            "--no-literal-pathspecs",
            "stash",
            "push",
            "-u",
            "-m",
            "older",
        ],
        &stop,
    )
    .unwrap();
    let old = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    fs::write(repo.path().join("file"), "newer\n").unwrap();
    run(repo.cwd(), &["stash", "push", "-m", "newer"], &stop).unwrap();
    let top = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).unwrap();
    let catalog = run(
        repo.cwd(),
        &["reflog", "show", "--format=%H", "refs/stash"],
        &stop,
    )
    .unwrap();
    let setup_status = run(repo.cwd(), &["status", "--porcelain"], &stop).unwrap();
    assert!(
        setup_status.is_empty(),
        "stash setup must be clean: {setup_status:?}"
    );
    perform(&repo, "stash-apply", std::slice::from_ref(&old), "", "", "").unwrap();
    assert_eq!(
        fs::read_to_string(repo.path().join("file")).unwrap(),
        "working\n"
    );
    assert_eq!(
        fs::read_to_string(repo.path().join("new file")).unwrap(),
        "untracked\n"
    );
    assert_eq!(
        run(repo.cwd(), &["show", ":file"], &stop).unwrap(),
        "staged\n"
    );
    assert_eq!(
        run(
            repo.cwd(),
            &["reflog", "show", "--format=%H", "refs/stash"],
            &stop
        )
        .unwrap(),
        catalog
    );
    let index = fs::read(repo.path().join(".git/index")).unwrap();
    assert!(
        perform(&repo, "stash-apply", std::slice::from_ref(&old), "", "", "")
            .unwrap_err()
            .contains("current changes")
    );
    perform(
        &repo,
        "stash-delete",
        std::slice::from_ref(&old),
        "",
        "",
        "",
    )
    .unwrap();
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).unwrap(),
        top
    );
    assert_eq!(
        run(
            repo.cwd(),
            &["reflog", "show", "--format=%H", "refs/stash"],
            &stop
        )
        .unwrap(),
        top
    );
    assert!(
        perform(&repo, "stash-delete", &[old], "", "", "")
            .unwrap_err()
            .contains("Stashes changed")
    );
    perform(&repo, "stash-delete", &[top.trim().into()], "", "", "").unwrap();
    assert!(
        run(
            repo.cwd(),
            &["for-each-ref", "--format=%H", "refs/stash"],
            &stop
        )
        .unwrap()
        .is_empty()
    );
    assert_eq!(fs::read(repo.path().join(".git/index")).unwrap(), index);
    assert_eq!(
        fs::read_to_string(repo.path().join("file")).unwrap(),
        "working\n"
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim(),
        head
    );
}

#[test]
fn stash_actions_reject_duplicate_entries_pending_operations_and_missing_targets() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let head = repo.commit("base");
    fs::write(repo.path().join("file"), "saved\n").unwrap();
    run(repo.cwd(), &["stash", "push", "-m", "saved"], &stop).unwrap();
    let hash = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    for action in ["stash-apply", "stash-delete"] {
        assert!(
            perform(&repo, action, std::slice::from_ref(&head), "", "", "")
                .unwrap_err()
                .contains("Stashes changed")
        );
        fs::create_dir(repo.path().join(".git/rebase-merge")).unwrap();
        assert!(
            perform(&repo, action, std::slice::from_ref(&hash), "", "", "")
                .unwrap_err()
                .contains("existing Git operation")
        );
        fs::remove_dir(repo.path().join(".git/rebase-merge")).unwrap();
    }
    fs::write(repo.path().join("file"), "another stash\n").unwrap();
    run(repo.cwd(), &["stash", "push", "-m", "another"], &stop).unwrap();
    run(
        repo.cwd(),
        &["stash", "store", "-m", "duplicate", &hash],
        &stop,
    )
    .unwrap();
    for action in ["stash-apply", "stash-delete"] {
        assert!(
            perform(&repo, action, std::slice::from_ref(&hash), "", "", "")
                .unwrap_err()
                .contains("Duplicate stash")
        );
    }
    assert_eq!(
        run(
            repo.cwd(),
            &["reflog", "show", "--format=%H", "refs/stash"],
            &stop
        )
        .unwrap()
        .lines()
        .count(),
        3
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim(),
        head
    );
}

#[test]
fn stash_delete_uses_git_locks_and_a_fresh_hash_match_in_bash_and_zsh() {
    use std::os::unix::fs::PermissionsExt;
    for race in ["push", "remove", "duplicate"] {
        for shell in ["/bin/bash", "/bin/zsh"] {
            let repo = Repo::new();
            let stop = AtomicBool::new(false);
            let head = repo.commit("base");
            fs::write(repo.path().join("file"), "selected\n").unwrap();
            run(repo.cwd(), &["stash", "push", "-m", "selected"], &stop).unwrap();
            let selected = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
                .unwrap()
                .trim()
                .to_owned();
            fs::write(repo.path().join("file"), "external\n").unwrap();
            run(repo.cwd(), &["stash", "push", "-m", "external"], &stop).unwrap();
            let external = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
                .unwrap()
                .trim()
                .to_owned();
            run(repo.cwd(), &["stash", "drop", "stash@{0}"], &stop).unwrap();
            fs::set_permissions(
                repo.path().join(".git/refs/stash"),
                fs::Permissions::from_mode(0o660),
            )
            .unwrap();
            fs::set_permissions(
                repo.path().join(".git/logs/refs/stash"),
                fs::Permissions::from_mode(0o640),
            )
            .unwrap();
            let reference = run(repo.cwd(), &["symbolic-ref", "HEAD"], &stop).unwrap();
            let work = repo.path().join(".git/action");
            fs::create_dir(&work).unwrap();
            let wrapper = repo.path().join(".git/git-wrapper");
            fs::write(
                &wrapper,
                r##"#!/bin/sh
case " $* " in
  *" config --get extensions.refStorage "*)
    # Add a new top entry after the old selector was validated, before locking.
    /usr/bin/git stash store -m external "$RAKIT_TEST_STASH" || exit 90
    case "$RAKIT_TEST_RACE" in
      remove) /usr/bin/git stash drop --quiet 'stash@{1}' || exit 93;;
      duplicate) /usr/bin/git stash store -m duplicate "$RAKIT_TEST_SELECTED" || exit 94;;
    esac
    chmod 660 .git/refs/stash
    chmod 640 .git/logs/refs/stash
    cp .git/logs/refs/stash .git/reflog-before;;
  *" rev-parse --verify refs/stash "*)
    # Both normal writers must refuse while RaKit owns the reference lock.
    /usr/bin/git stash store -m blocked "$RAKIT_TEST_SELECTED" >/dev/null 2>&1 && exit 91
    /usr/bin/git stash drop --quiet 'stash@{0}' >/dev/null 2>&1 && exit 92
    printf checked > .git/lock-checked;;
esac
exec /usr/bin/git "$@"
"##,
            )
            .unwrap();
            fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
            let payload = format!("stash-delete:{head}:{}:{selected}:::", reference.trim());
            let output = Command::new(shell)
                .current_dir(repo.cwd())
                .args([
                    "-c",
                    concat!(
                        include_str!("../../commit_actions.sh"),
                        "\n_rakit_commit_action \"$1\" \"$2\" \"$3\"\n"
                    ),
                    "fixture",
                    &payload,
                ])
                .arg(&wrapper)
                .arg(&work)
                .env("RAKIT_TEST_STASH", &external)
                .env("RAKIT_TEST_SELECTED", &selected)
                .env("RAKIT_TEST_RACE", race)
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                if race == "push" {
                    "commit-action-v1\nok\n"
                } else {
                    "commit-action-v1\nstash-stale\n"
                },
                "{shell}/{race}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                fs::read_to_string(repo.path().join(".git/lock-checked")).unwrap(),
                "checked"
            );
            let before = fs::read_to_string(repo.path().join(".git/reflog-before")).unwrap();
            let after = fs::read_to_string(repo.path().join(".git/logs/refs/stash")).unwrap();
            if race == "push" {
                assert_eq!(
                    &after[40..],
                    format!("{}\n", &before.lines().last().unwrap()[40..])
                );
                assert_eq!(&after[..40], "0".repeat(40));
            } else {
                assert_eq!(after, before);
            }
            assert_eq!(
                fs::metadata(repo.path().join(".git/refs/stash"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o660
            );
            assert_eq!(
                fs::metadata(repo.path().join(".git/logs/refs/stash"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o640
            );
            assert_eq!(
                run(
                    repo.cwd(),
                    &["reflog", "show", "--format=%H", "refs/stash"],
                    &stop
                )
                .unwrap(),
                if race == "duplicate" {
                    format!("{selected}\n{external}\n{selected}\n")
                } else {
                    format!("{external}\n")
                }
            );
            assert_eq!(
                run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
                    .unwrap()
                    .trim(),
                if race == "duplicate" {
                    selected
                } else {
                    external
                }
            );
            assert_eq!(
                run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                    .unwrap()
                    .trim(),
                head
            );
            assert!(
                run(repo.cwd(), &["status", "--porcelain"], &stop)
                    .unwrap()
                    .is_empty()
            );
            for path in [".git/refs", ".git/logs/refs", ".git"] {
                assert!(fs::read_dir(repo.path().join(path)).unwrap().all(|entry| {
                    let entry = entry.unwrap();
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    !name.contains(".rakit.") && !name.ends_with(".lock")
                }));
            }
        }
    }
}

#[test]
fn stash_delete_preserves_foreign_locks_and_removes_the_last_packed_stash() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    repo.commit("base");
    fs::write(repo.path().join("file"), "saved\n").unwrap();
    run(repo.cwd(), &["stash", "push", "-m", "saved"], &stop).unwrap();
    let selected = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    run(repo.cwd(), &["pack-refs", "--all"], &stop).unwrap();
    assert!(
        fs::read_to_string(repo.path().join(".git/packed-refs"))
            .unwrap()
            .contains("refs/stash")
    );
    for lock in [
        "refs/stash.lock",
        "packed-refs.lock",
        "logs/refs/stash.lock",
    ] {
        let path = repo.path().join(".git").join(lock);
        fs::write(&path, "FOREIGN LOCK\n").unwrap();
        assert!(
            perform(
                &repo,
                "stash-delete",
                std::slice::from_ref(&selected),
                "",
                "",
                ""
            )
            .unwrap_err()
            .contains("busy")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "FOREIGN LOCK\n");
        fs::remove_file(path).unwrap();
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
                .unwrap()
                .trim(),
            selected
        );
    }
    perform(&repo, "stash-delete", &[selected], "", "", "").unwrap();
    assert!(
        run(
            repo.cwd(),
            &["for-each-ref", "--format=%(refname)", "refs/stash"],
            &stop
        )
        .unwrap()
        .is_empty()
    );
    assert!(
        !fs::read_to_string(repo.path().join(".git/packed-refs"))
            .unwrap()
            .contains("refs/stash")
    );
    assert!(run(repo.cwd(), &["rev-parse", "--verify", "HEAD"], &stop).is_ok());
}

#[test]
fn stash_delete_from_a_worktree_subdirectory_updates_the_common_store() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let head = repo.commit("base");
    fs::write(repo.path().join("file"), "saved\n").unwrap();
    run(repo.cwd(), &["stash", "push", "-m", "saved"], &stop).unwrap();
    let selected = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    let tree = repo.path().join(".git/fixture-worktree");
    run(
        repo.cwd(),
        &[
            "worktree",
            "add",
            "-b",
            "fixture-worktree",
            tree.to_str().unwrap(),
            "HEAD",
        ],
        &stop,
    )
    .unwrap();
    let nested = Repo(tempfile::tempdir_in(&tree).unwrap());
    run(repo.cwd(), &["pack-refs", "--all"], &stop).unwrap();
    perform(&nested, "stash-delete", &[selected], "", "", "").unwrap();
    assert!(
        run(
            repo.cwd(),
            &["for-each-ref", "--format=%(refname)", "refs/stash"],
            &stop
        )
        .unwrap()
        .is_empty()
    );
    for reference in ["HEAD", "refs/heads/fixture-worktree"] {
        assert_eq!(
            run(repo.cwd(), &["rev-parse", reference], &stop)
                .unwrap()
                .trim(),
            head
        );
    }
    assert_eq!(fs::read_to_string(tree.join("file")).unwrap(), "base\n");
}
