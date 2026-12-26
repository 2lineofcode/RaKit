use super::*;
use crate::git::run;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
struct Repo(PathBuf);
impl Repo {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let repo = Self(std::env::temp_dir().join(format!(
            "rakit-commit-ops-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&repo.0).unwrap();
        let stop = AtomicBool::new(false);
        for args in [
            vec!["init", "--quiet"],
            vec!["config", "user.name", "Fixture"],
            vec!["config", "user.email", "fixture@example.invalid"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["config", "core.hooksPath", "/dev/null"],
        ] {
            run(repo.cwd(), &args, &stop).unwrap();
        }
        repo
    }
    fn cwd(&self) -> &str {
        self.0.to_str().unwrap()
    }
}
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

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

fn perform(
    repo: &Repo,
    action: &str,
    hashes: &[String],
    destination: &str,
    name: &str,
    mode: &str,
) -> Result<String, String> {
    let stop = AtomicBool::new(false);
    let ctx = context(&local(repo.cwd(), "context::::::", "", &stop)?)?;
    let request = Request {
        stash: String::new(),
        stash_message: String::new(),
        action: action.into(),
        hashes: hashes.to_vec(),
        head: ctx.head,
        reference: ctx.reference,
        destination: destination.into(),
        name: name.into(),
        message: if action == "squash" {
            "first message\n\nsecond message".into()
        } else {
            String::new()
        },
        mode: mode.into(),
    };
    result(
        local(repo.cwd(), &request.payload()?, &request.message, &stop)?,
        action,
    )
}
fn commit(repo: &Repo, name: &str) -> String {
    let stop = AtomicBool::new(false);
    fs::write(repo.0.join("file"), format!("{name}\n")).unwrap();
    run(repo.cwd(), &["add", "file"], &stop).unwrap();
    run(repo.cwd(), &["commit", "--allow-empty", "-m", name], &stop).unwrap();
    run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
        .unwrap()
        .trim()
        .into()
}
#[test]
fn performs_every_commit_operation_using_real_git_fixtures() {
    for kind in [
        "revert", "rebase", "delete", "squash", "fixup", "checkout", "reset", "branch", "tag",
        "info", "compare", "patch",
    ] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let root = commit(&repo, "root");
        let one = commit(&repo, "first message");
        let two = commit(&repo, "second message");
        let hashes = if matches!(kind, "checkout" | "reset" | "branch" | "tag") {
            vec![one.clone()]
        } else {
            vec![two.clone(), one.clone()]
        };
        let file_before = fs::metadata(repo.0.join("file"))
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
                    fs::metadata(repo.0.join("file"))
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
fn rejects_dirty_stale_and_noncontiguous_history_without_mutation() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let root = commit(&repo, "root");
    let one = commit(&repo, "one");
    let two = commit(&repo, "two");
    assert!(perform(&repo, "delete", &[two.clone(), root.clone()], "", "", "").is_err());
    fs::write(repo.0.join("draft"), "preserve").unwrap();
    assert!(perform(&repo, "reset", std::slice::from_ref(&root), "", "", "hard").is_err());
    assert_eq!(
        fs::read_to_string(repo.0.join("draft")).unwrap(),
        "preserve"
    );
    fs::remove_file(repo.0.join("draft")).unwrap();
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
fn root_squash_and_fixup_work_and_conflicts_are_not_automatically_aborted() {
    for kind in ["squash", "fixup"] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let root = commit(&repo, "root");
        let one = commit(&repo, "one");
        let two = commit(&repo, "two");
        perform(&repo, kind, &[two, one, root], "", "", "").unwrap();
        assert_eq!(
            run(repo.cwd(), &["rev-list", "--count", "HEAD"], &stop)
                .unwrap()
                .trim(),
            "1"
        );
    }
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let root = commit(&repo, "root");
    let source = commit(&repo, "source");
    run(repo.cwd(), &["branch", "source"], &stop).unwrap();
    run(repo.cwd(), &["checkout", "-b", "destination", &root], &stop).unwrap();
    let destination = commit(&repo, "destination");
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
    assert!(repo.0.join(".git/rebase-merge").exists());
    let message = perform(&repo, "reset", &[root], "", "", "hard").unwrap_err();
    assert!(message.contains("Finish or abort"));
    assert!(repo.0.join(".git/rebase-merge").exists());
}

#[test]
fn compare_patch_and_summary_cover_the_whole_repo_with_relative_diff_config() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let one = commit(&repo, "one");
    let two = commit(&repo, "two");
    fs::create_dir(repo.0.join("nested")).unwrap();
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
                repo.0.join("nested").to_str().unwrap(),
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
    fs::write(repo.0.join("file"), "draft\n").unwrap();
    let summary =
        crate::git::summary::inspect(repo.0.join("nested").to_str().unwrap(), &stop).unwrap();
    assert_eq!(summary.files, 1);
    assert!(summary.lines.unwrap().added > 0);
}

#[test]
fn squash_and_fixup_older_ranges_preserve_descendants_and_only_publish_current_branch() {
    for action in ["squash", "fixup"] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let original: Vec<_> = (0..=5)
            .map(|n| commit(&repo, &format!("body {n}")))
            .collect();
        run(repo.cwd(), &["branch", "preserved"], &stop).unwrap();
        let index = fs::read(repo.0.join(".git/index")).unwrap();
        let worktree = fs::read(repo.0.join("file")).unwrap();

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
        assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), index);
        assert_eq!(fs::read(repo.0.join("file")).unwrap(), worktree);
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
        let oldest = commit(&repo, "oldest");
        let selected = commit(&repo, "selected");
        let head = commit(&repo, "head");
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
        let wrapper = repo.0.join(".git/git-wrapper");
        fs::write(&wrapper, format!("#!/bin/sh\nfor arg do\n  if [ \"$arg\" = commit-tree ]; then\n    /usr/bin/git \"$@\" || exit\n    {change}\n    exit\n  fi\ndone\nexec /usr/bin/git \"$@\"\n")).unwrap();
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
        let work = repo.0.join(".git/action");
        fs::create_dir(&work).unwrap();
        let mut command = std::process::Command::new(shell);
        command
            .current_dir(repo.cwd())
            .args([
                "-c",
                concat!(
                    include_str!("../commit_actions.sh"),
                    "\n_rakit_commit_action \"$1\" \"$2\" \"$3\"\n"
                ),
                "fixture",
                &request.payload().unwrap(),
            ])
            .arg(&wrapper)
            .arg(&work)
            .env("RAKIT_COMMIT_MESSAGE_HEX", hex_message(&request.message));
        let index = fs::read(repo.0.join(".git/index")).unwrap();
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
        assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), index);
        if action == "squash" {
            assert_eq!(fs::read_to_string(repo.0.join("file")).unwrap(), "external");
        } else {
            assert!(repo.0.join(".git/MERGE_HEAD").exists());
        }
    }
}

#[test]
fn five_commit_squash_uses_edited_message_and_preserves_tree_and_other_refs() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let base = commit(&repo, "base");
    let mut hashes: Vec<_> = (1..=5)
        .map(|n| commit(&repo, &format!("message {n}\n\nbody {n}")))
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
    let file_before = fs::metadata(repo.0.join("file"))
        .unwrap()
        .modified()
        .unwrap();
    let index_before = fs::metadata(repo.0.join(".git/index"))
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
        fs::metadata(repo.0.join("file"))
            .unwrap()
            .modified()
            .unwrap(),
        file_before,
        "squash must not replay working files through dev watchers"
    );
    assert_eq!(
        fs::metadata(repo.0.join(".git/index"))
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
    assert!(!repo.0.join(".git/rebase-merge").exists());
    request.message = " ".into();
    assert!(request.payload().is_err());
    request.message = "x".repeat(8193);
    assert!(request.payload().is_err());
    request.message = "nul\0message".into();
    assert!(request.payload().is_err());
}

#[test]
fn cancelled_local_commit_action_terminates_its_signing_process_group() {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    let repo = Repo::new();
    let base = commit(&repo, "base");
    let one = commit(&repo, "one");
    let two = commit(&repo, "two");
    let stop = Arc::new(AtomicBool::new(false));
    let hook = repo.0.join(".git/fake-gpg");
    fs::write(
        &hook,
        "#!/bin/sh\nprintf '%s' \"$$\" >hook.pid\nexec /bin/sleep 30\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
    run(
        repo.cwd(),
        &["config", "gpg.program", hook.to_str().unwrap()],
        &stop,
    )
    .unwrap();
    run(repo.cwd(), &["config", "commit.gpgsign", "true"], &stop).unwrap();
    run(repo.cwd(), &["config", "user.signingkey", "fixture"], &stop).unwrap();
    let ctx = context(&local(repo.cwd(), "context::::::", "", &stop).unwrap()).unwrap();
    let request = Request {
        stash: String::new(),
        stash_message: String::new(),
        action: "squash".into(),
        hashes: vec![two.clone(), one],
        head: ctx.head,
        reference: ctx.reference,
        destination: String::new(),
        name: String::new(),
        mode: String::new(),
        message: "edited".into(),
    };
    let cwd = repo.cwd().to_owned();
    let cancelled = stop.clone();
    let task = std::thread::spawn(move || {
        local(
            &cwd,
            &request.payload().unwrap(),
            &request.message,
            &cancelled,
        )
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !repo.0.join("hook.pid").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let pid: i32 = fs::read_to_string(repo.0.join("hook.pid"))
        .unwrap()
        .parse()
        .unwrap();
    stop.store(true, Ordering::Release);
    assert!(task.join().unwrap().is_err());
    let deadline = Instant::now() + Duration::from_secs(2);
    while unsafe { libc::kill(pid, 0) } == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        -1,
        "hook must not survive cancellation"
    );
    stop.store(false, Ordering::Release);
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim(),
        two
    );
    assert_ne!(base, two);
}

#[test]
fn rewrites_refuse_ignored_files_in_intermediate_trees_before_mutating() {
    for kind in ["squash", "fixup", "rebase"] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let base = commit(&repo, "base");
        fs::write(repo.0.join("private"), "tracked").unwrap();
        run(repo.cwd(), &["add", "private"], &stop).unwrap();
        run(repo.cwd(), &["commit", "-m", "add private"], &stop).unwrap();
        let one = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim()
            .to_owned();
        run(repo.cwd(), &["rm", "private"], &stop).unwrap();
        run(repo.cwd(), &["commit", "-m", "remove private"], &stop).unwrap();
        let two = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim()
            .to_owned();
        fs::write(repo.0.join(".git/info/exclude"), "private\n").unwrap();
        fs::write(repo.0.join("private"), "KEEP PRIVATE").unwrap();
        let error = perform(&repo, kind, &[two.clone(), one], &base, "", "").unwrap_err();
        assert!(error.contains("Rewrite refused"), "{kind}: {error}");
        assert_eq!(
            fs::read_to_string(repo.0.join("private")).unwrap(),
            "KEEP PRIVATE"
        );
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            two
        );
        assert!(!repo.0.join(".git/rebase-merge").exists());
    }
}

#[test]
fn squash_preparation_and_reference_failures_preserve_the_original_head_and_index() {
    use std::os::unix::fs::PermissionsExt;
    for failure in ["signing", "reference"] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        commit(&repo, "base");
        let one = commit(&repo, "one");
        let two = commit(&repo, "two");
        let index = fs::read(repo.0.join(".git/index")).unwrap();
        let file_before = fs::metadata(repo.0.join("file"))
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
            let hook = repo.0.join(".git/hooks/reference-transaction");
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
        assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), index);
        assert_eq!(
            fs::metadata(repo.0.join("file"))
                .unwrap()
                .modified()
                .unwrap(),
            file_before
        );
        assert!(!repo.0.join(".git/rebase-merge").exists());
    }
}

#[test]
fn ignored_path_validation_batches_git_calls_and_keeps_literal_paths() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    commit(&repo, "base");
    fs::create_dir_all(repo.0.join("src/nested")).unwrap();
    let mut hashes = Vec::new();
    for version in 0..5 {
        for n in 0..20 {
            let name = if n == 0 {
                "literal\n日本.txt".to_owned()
            } else {
                format!("file-{n}.txt")
            };
            fs::write(
                repo.0.join("src/nested").join(name),
                format!("version {version}\n"),
            )
            .unwrap();
        }
        run(repo.cwd(), &["add", "src"], &stop).unwrap();
        run(
            repo.cwd(),
            &["commit", "-m", &format!("version {version}")],
            &stop,
        )
        .unwrap();
        hashes.push(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim()
                .to_owned(),
        );
    }
    hashes.reverse();
    let ctx = context(&local(repo.cwd(), "context::::::", "", &stop).unwrap()).unwrap();
    let request = Request {
        stash: String::new(),
        stash_message: String::new(),
        action: "squash".into(),
        hashes,
        head: ctx.head,
        reference: ctx.reference,
        destination: String::new(),
        name: String::new(),
        mode: String::new(),
        message: "batched".into(),
    };
    let work = repo.0.join(".git/action");
    fs::create_dir(&work).unwrap();
    let wrapper = repo.0.join(".git/git-wrapper");
    fs::write(&wrapper,"#!/bin/sh\nprintf x >> .git/all-git.calls\nfor arg in \"$@\"; do [ \"$arg\" != check-ignore ] || printf x >> .git/check-ignore.calls; done\nexec /usr/bin/git \"$@\"\n").unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = Command::new("/bin/bash");
    command
        .current_dir(repo.cwd())
        .args([
            "-c",
            concat!(
                include_str!("../commit_actions.sh"),
                "\n_rakit_commit_action \"$1\" \"$2\" \"$3\"\n"
            ),
            "fixture",
            &request.payload().unwrap(),
        ])
        .arg(&wrapper)
        .arg(&work)
        .env("RAKIT_COMMIT_MESSAGE_HEX", hex_message(&request.message));
    let output =
        crate::process_wait::run_prepared_grouped(command, &stop, Duration::from_secs(15)).unwrap();
    result(output.stdout, "squash").unwrap();
    assert!(
        fs::read(repo.0.join(".git/check-ignore.calls"))
            .unwrap()
            .len()
            <= 6,
        "at most one check-ignore process per tree, never per file/folder"
    );
    assert!(
        fs::read(repo.0.join(".git/all-git.calls")).unwrap().len() <= 32,
        "metadata and operation guards must be batched as well"
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("src/nested/literal\n日本.txt")).unwrap(),
        "version 4\n"
    );
}

#[test]
fn batched_metadata_requires_commit_objects_and_an_exact_ordered_range() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let root = commit(&repo, "root");
    let one = commit(&repo, "one");
    let two = commit(&repo, "two");
    fs::write(repo.0.join(".git/blob"), "not a commit").unwrap();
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

#[test]
fn deep_shared_parents_do_not_exhaust_the_batch_but_each_file_remains_checked() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    commit(&repo, "base");
    let mut folder = repo.0.clone();
    for n in 0..6 {
        folder = folder.join(format!("{n}{}", "a".repeat(69)));
    }
    fs::create_dir_all(&folder).unwrap();
    let mut hashes = Vec::new();
    for version in 0..2 {
        for n in 0..150 {
            fs::write(
                folder.join(format!("file-{n}.txt")),
                format!("version {version}\n"),
            )
            .unwrap();
        }
        run(repo.cwd(), &["add", "."], &stop).unwrap();
        run(
            repo.cwd(),
            &["commit", "-m", &format!("version {version}")],
            &stop,
        )
        .unwrap();
        hashes.push(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim()
                .to_owned(),
        );
    }
    hashes.reverse();
    let before = fs::metadata(folder.join("file-0.txt"))
        .unwrap()
        .modified()
        .unwrap();
    perform(&repo, "squash", &hashes, "", "", "").unwrap();
    assert_eq!(
        fs::metadata(folder.join("file-0.txt"))
            .unwrap()
            .modified()
            .unwrap(),
        before
    );
    assert_eq!(
        fs::read_to_string(folder.join("file-149.txt")).unwrap(),
        "version 1\n"
    );
    // An ignored sibling after an already-seen parent must still refuse replay.
    fs::write(folder.join("z-private"), "tracked").unwrap();
    run(repo.cwd(), &["add", "."], &stop).unwrap();
    run(repo.cwd(), &["commit", "-m", "add sibling"], &stop).unwrap();
    let older = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    fs::write(folder.join("file-149.txt"), "new sibling value\n").unwrap();
    fs::remove_file(folder.join("z-private")).unwrap();
    run(repo.cwd(), &["add", "."], &stop).unwrap();
    run(repo.cwd(), &["commit", "-m", "remove sibling"], &stop).unwrap();
    let newer = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    fs::write(repo.0.join(".git/info/exclude"), "z-private\n").unwrap();
    fs::write(folder.join("z-private"), "KEEP PRIVATE").unwrap();
    assert!(
        perform(&repo, "fixup", &[newer.clone(), older], "", "", "")
            .unwrap_err()
            .contains("Rewrite refused")
    );
    assert_eq!(
        fs::read_to_string(folder.join("z-private")).unwrap(),
        "KEEP PRIVATE"
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim(),
        newer
    );
}

fn reword(repo: &Repo, target: &str, message: &str) -> Result<String, String> {
    let stop = AtomicBool::new(false);
    let ctx = context(&local(repo.cwd(), "context::::::", "", &stop)?)?;
    let request = Request {
        stash: String::new(),
        stash_message: String::new(),
        action: "reword".into(),
        hashes: vec![target.into()],
        head: ctx.head,
        reference: ctx.reference,
        destination: String::new(),
        name: String::new(),
        mode: String::new(),
        message: message.into(),
    };
    result(
        local(repo.cwd(), &request.payload()?, message, &stop)?,
        "reword",
    )
}

#[test]
fn reword_head_old_commit_and_root_preserves_trees_authors_and_other_refs() {
    for selected in 0..3 {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let mut original = [
            commit(&repo, "root body"),
            commit(&repo, "one body"),
            commit(&repo, "two body"),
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
        let file_before = fs::metadata(repo.0.join("file"))
            .unwrap()
            .modified()
            .unwrap();
        let index_before = fs::read(repo.0.join(".git/index")).unwrap();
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
            fs::metadata(repo.0.join("file"))
                .unwrap()
                .modified()
                .unwrap(),
            file_before
        );
        assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), index_before);
        assert!(!repo.0.join(".git/rebase-merge").exists());
    }
}

#[test]
fn reword_refuses_invalid_messages_detached_unreachable_and_merge_histories() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let root = commit(&repo, "root");
    let head = commit(&repo, "head");
    for invalid in [" ".to_owned(), "x".repeat(8193), "bad\0message".to_owned()] {
        assert!(reword(&repo, &head, &invalid).is_err());
    }

    let reference = run(repo.cwd(), &["symbolic-ref", "--short", "HEAD"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    run(repo.cwd(), &["switch", "-c", "side", &root], &stop).unwrap();
    fs::write(repo.0.join("side-file"), "side").unwrap();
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
    let root = commit(&repo, "root");
    let reference = run(repo.cwd(), &["symbolic-ref", "HEAD"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    let mut input = String::new();
    for n in 1..=1000 {
        writeln!(input,"commit {reference}\nmark :{n}\nauthor Fixture <fixture@example.invalid> 1700000000 +0000\ncommitter Fixture <fixture@example.invalid> 1700000000 +0000\ndata 2\nm\nfrom {}\n",if n==1 {root.clone()} else {format!(":{}",n-1)}).unwrap();
    }
    let path = repo.0.join(".git/import-fixture");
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
    commit(&repo, "base");
    fs::write(repo.0.join("private"), "tracked before").unwrap();
    run(repo.cwd(), &["add", "private"], &stop).unwrap();
    run(repo.cwd(), &["commit", "-m", "old subject"], &stop).unwrap();
    let selected = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    run(repo.cwd(), &["rm", "private"], &stop).unwrap();
    run(repo.cwd(), &["commit", "-m", "remove private"], &stop).unwrap();
    fs::write(repo.0.join(".git/info/exclude"), "private\n").unwrap();
    fs::write(repo.0.join("private"), "KEEP PRIVATE").unwrap();
    let before = fs::metadata(repo.0.join("private"))
        .unwrap()
        .modified()
        .unwrap();
    reword(&repo, &selected, "new subject").unwrap();
    assert_eq!(
        fs::read_to_string(repo.0.join("private")).unwrap(),
        "KEEP PRIVATE"
    );
    assert_eq!(
        fs::metadata(repo.0.join("private"))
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
        let root = commit(&repo, "root");
        commit(&repo, "head");
        let object = run(repo.cwd(), &["cat-file", "commit", "HEAD"], &stop).unwrap();
        let headers = object.split_once("\n\n").unwrap().0;
        let mut raw = format!("{headers}\n\n").into_bytes();
        if binary {
            raw.extend_from_slice(b"descendant\0message\n");
        } else {
            raw.extend(vec![b'x'; 131073]);
        }
        fs::write(repo.0.join(".git/raw-commit"), raw).unwrap();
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
        let index = fs::read(repo.0.join(".git/index")).unwrap();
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
        assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), index);
    }
}

fn stashed_request(repo: &Repo, action: &str, target: &str, policy: &str) -> Request {
    let ctx =
        context(&local(repo.cwd(), "context::::::", "", &AtomicBool::new(false)).unwrap()).unwrap();
    Request {
        action: action.into(),
        hashes: vec![target.into()],
        head: ctx.head,
        reference: ctx.reference,
        destination: String::new(),
        name: String::new(),
        mode: String::new(),
        message: if action == "reword" {
            "edited with dirty files".into()
        } else {
            String::new()
        },
        stash: policy.into(),
        stash_message: "draft 日本 $() `literal`".into(),
    }
}
fn deliver_stashed(repo: &Repo, request: &Request) -> Result<String, String> {
    result(
        local(
            repo.cwd(),
            &request.payload()?,
            &request.message,
            &AtomicBool::new(false),
        )?,
        &request.action,
    )
}

#[test]
fn confirmed_stash_preserves_staging_untracked_ignored_and_existing_stashes() {
    let stop = AtomicBool::new(false);
    for policy in ["apply", "keep"] {
        let repo = Repo::new();
        let head = commit(&repo, "base");
        fs::write(repo.0.join("file"), "earlier draft\n").unwrap();
        run(
            repo.cwd(),
            &["stash", "push", "-m", "existing backup"],
            &stop,
        )
        .unwrap();
        let previous_stash = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).unwrap();
        fs::write(repo.0.join("file"), "staged draft\n").unwrap();
        run(repo.cwd(), &["add", "file"], &stop).unwrap();
        fs::write(repo.0.join("file"), "unstaged draft\n").unwrap();
        fs::write(repo.0.join("new file 日本"), "untracked draft").unwrap();
        fs::write(repo.0.join(".git/info/exclude"), "ignored\n").unwrap();
        fs::write(repo.0.join("ignored"), "private ignored").unwrap();
        let status = run(repo.cwd(), &["status", "--porcelain"], &stop).unwrap();
        let cached = run(repo.cwd(), &["diff", "--cached"], &stop).unwrap();
        let request = stashed_request(&repo, "reword", &head, policy);
        let receipt = deliver_stashed(&repo, &request).unwrap();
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
            fs::read_to_string(repo.0.join("ignored")).unwrap(),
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
                fs::read_to_string(repo.0.join("file")).unwrap(),
                "unstaged draft\n"
            );
            assert_eq!(
                fs::read_to_string(repo.0.join("new file 日本")).unwrap(),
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
    let head = commit(&repo, "base");
    let mut request = stashed_request(&repo, "reword", &head, "apply");
    fs::write(repo.0.join("file"), "draft\n").unwrap();
    request.head = "a".repeat(40);
    assert!(
        deliver_stashed(&repo, &request)
            .unwrap_err()
            .contains("HEAD changed")
    );
    request.head = head.clone();
    fs::create_dir(repo.0.join(".git/rebase-merge")).unwrap();
    assert!(
        deliver_stashed(&repo, &request)
            .unwrap_err()
            .contains("existing Git operation")
    );
    fs::remove_dir(repo.0.join(".git/rebase-merge")).unwrap();
    assert!(run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).is_err());
    assert_eq!(fs::read_to_string(repo.0.join("file")).unwrap(), "draft\n");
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
        deliver_stashed(&repo, &request)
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
fn stash_reapply_conflict_keeps_backup_and_reports_completed_operation() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let old = commit(&repo, "old value");
    let head = commit(&repo, "new value");
    fs::write(repo.0.join("file"), "local draft\n").unwrap();
    let request = stashed_request(&repo, "checkout", &old, "apply");
    let error = deliver_stashed(&repo, &request).unwrap_err();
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

#[test]
fn development_stash_guard_covers_nested_symlink_and_parent_checkouts() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    commit(&repo, "base");
    fs::create_dir_all(repo.0.join("app/src")).unwrap();
    let source = repo.0.join("app");
    fs::write(repo.0.join("file"), "KEEP DRAFT\n").unwrap();
    let index = fs::read(repo.0.join(".git/index")).unwrap();
    for cwd in [repo.0.clone(), source.join("src")] {
        assert!(
            protect_development_checkout(cwd.to_str().unwrap(), &source, &stop)
                .unwrap_err()
                .contains("cannot change its own source")
        );
    }
    let link = repo.0.join("app-link");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    assert!(protect_development_checkout(link.to_str().unwrap(), &link, &stop).is_err());
    let other = Repo::new();
    commit(&other, "another checkout");
    assert!(protect_development_checkout(other.cwd(), &source, &stop).is_ok());
    // A nested repository is still inside watched source.
    run(source.to_str().unwrap(), &["init", "-q"], &stop).unwrap();
    assert!(protect_development_checkout(source.to_str().unwrap(), &repo.0, &stop).is_err());
    assert_eq!(
        fs::read_to_string(repo.0.join("file")).unwrap(),
        "KEEP DRAFT\n"
    );
    assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), index);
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
fn hard_reset_and_delete_do_not_overwrite_ignored_local_files() {
    for action in ["reset", "delete"] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        commit(&repo, "base");
        fs::write(repo.0.join("private.env"), "old tracked value\n").unwrap();
        run(repo.cwd(), &["add", "private.env"], &stop).unwrap();
        run(repo.cwd(), &["commit", "-m", "add private"], &stop).unwrap();
        let old = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim()
            .to_owned();
        run(repo.cwd(), &["rm", "private.env"], &stop).unwrap();
        run(repo.cwd(), &["commit", "-m", "remove private"], &stop).unwrap();
        let head = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim()
            .to_owned();
        fs::write(repo.0.join(".git/info/exclude"), "private.env\n").unwrap();
        fs::write(repo.0.join("private.env"), "KEEP IGNORED DRAFT\n").unwrap();
        let index = fs::read(repo.0.join(".git/index")).unwrap();
        let selected = if action == "reset" {
            old.clone()
        } else {
            head.clone()
        };
        let result = perform(
            &repo,
            action,
            std::slice::from_ref(&selected),
            "",
            "",
            "hard",
        );
        assert!(
            result.is_err(),
            "{action} must refuse an ignored-file collision"
        );
        assert_eq!(
            fs::read_to_string(repo.0.join("private.env")).unwrap(),
            "KEEP IGNORED DRAFT\n"
        );
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            head
        );
        assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), index);
        fs::remove_file(repo.0.join("private.env")).unwrap();
        perform(&repo, action, &[selected], "", "", "hard").unwrap();
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            old
        );
        assert_eq!(
            fs::read_to_string(repo.0.join("private.env")).unwrap(),
            "old tracked value\n"
        );
    }
}

#[test]
fn reword_dirty_head_and_ancestor_preserves_index_files_and_does_not_stash() {
    for ancestor in [false, true] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let root = commit(&repo, "root");
        let head = commit(&repo, "head");
        let target = if ancestor { root } else { head.clone() };
        fs::write(repo.0.join("file"), "STAGED DRAFT\n").unwrap();
        run(repo.cwd(), &["add", "file"], &stop).unwrap();
        fs::write(repo.0.join("file"), "UNSTAGED DRAFT\n").unwrap();
        fs::write(repo.0.join("new draft"), "UNTRACKED\n").unwrap();
        let before = fs::read(repo.0.join(".git/index")).unwrap();
        let modified = fs::metadata(repo.0.join("file"))
            .unwrap()
            .modified()
            .unwrap();
        let status = run(repo.cwd(), &["status", "--porcelain"], &stop).unwrap();
        let tree = run(repo.cwd(), &["rev-parse", "HEAD^{tree}"], &stop).unwrap();
        reword(&repo, &target, "edited without stash").unwrap();
        assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), before);
        assert_eq!(
            fs::metadata(repo.0.join("file"))
                .unwrap()
                .modified()
                .unwrap(),
            modified
        );
        assert_eq!(
            fs::read_to_string(repo.0.join("file")).unwrap(),
            "UNSTAGED DRAFT\n"
        );
        assert_eq!(
            fs::read_to_string(repo.0.join("new draft")).unwrap(),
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

#[test]
fn reword_refuses_an_unmerged_index_even_without_a_sequencer_marker() {
    use std::io::Write;
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    commit(&repo, "base");
    let head = commit(&repo, "head");
    let blob = run(repo.cwd(), &["rev-parse", "HEAD:file"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    let mut child = std::process::Command::new("/usr/bin/git")
        .args(["update-index", "--index-info"])
        .current_dir(&repo.0)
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
    let index = fs::read(repo.0.join(".git/index")).unwrap();
    assert!(
        reword(&repo, &head, "refuse conflict")
            .unwrap_err()
            .contains("existing Git operation")
    );
    assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), index);
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
            .unwrap()
            .trim(),
        head
    );
}

#[test]
fn stash_actions_apply_with_index_and_delete_only_the_selected_backup() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let head = commit(&repo, "base");
    fs::write(repo.0.join("file"), "staged\n").unwrap();
    run(repo.cwd(), &["add", "file"], &stop).unwrap();
    fs::write(repo.0.join("file"), "working\n").unwrap();
    fs::write(repo.0.join("new file"), "untracked\n").unwrap();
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
    fs::write(repo.0.join("file"), "newer\n").unwrap();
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
        fs::read_to_string(repo.0.join("file")).unwrap(),
        "working\n"
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("new file")).unwrap(),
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
    let index = fs::read(repo.0.join(".git/index")).unwrap();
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
    assert_eq!(fs::read(repo.0.join(".git/index")).unwrap(), index);
    assert_eq!(
        fs::read_to_string(repo.0.join("file")).unwrap(),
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
    let head = commit(&repo, "base");
    fs::write(repo.0.join("file"), "saved\n").unwrap();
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
        fs::create_dir(repo.0.join(".git/rebase-merge")).unwrap();
        assert!(
            perform(&repo, action, std::slice::from_ref(&hash), "", "", "")
                .unwrap_err()
                .contains("existing Git operation")
        );
        fs::remove_dir(repo.0.join(".git/rebase-merge")).unwrap();
    }
    fs::write(repo.0.join("file"), "another stash\n").unwrap();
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
fn failed_stash_apply_preserves_backup_and_conflicts_for_manual_resolution() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    commit(&repo, "base");
    fs::write(repo.0.join("file"), "saved edit\n").unwrap();
    run(repo.cwd(), &["stash", "push", "-m", "saved"], &stop).unwrap();
    let hash = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).unwrap();
    let head = commit(&repo, "conflicting committed value");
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
fn stash_apply_never_overwrites_existing_ignored_files() {
    for tracked in [false, true] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        commit(&repo, "base");
        fs::write(repo.0.join("private.env"), "saved private\n").unwrap();
        if tracked {
            run(repo.cwd(), &["add", "private.env"], &stop).unwrap();
        }
        run(
            repo.cwd(),
            &[
                "--no-literal-pathspecs",
                "stash",
                "push",
                "-u",
                "-m",
                "private",
            ],
            &stop,
        )
        .unwrap();
        let hash = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).unwrap();
        fs::write(repo.0.join(".git/info/exclude"), "private.env\n").unwrap();
        fs::write(repo.0.join("private.env"), "KEEP PRIVATE\n").unwrap();
        let result = perform(&repo, "stash-apply", &[hash.trim().into()], "", "", "");
        assert!(
            result.is_err(),
            "ignored collision must be refused, tracked={tracked}"
        );
        assert_eq!(
            fs::read_to_string(repo.0.join("private.env")).unwrap(),
            "KEEP PRIVATE\n"
        );
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).unwrap(),
            hash
        );
    }
}

#[test]
fn stash_delete_uses_git_locks_and_a_fresh_hash_match_in_bash_and_zsh() {
    use std::os::unix::fs::PermissionsExt;
    for race in ["push", "remove", "duplicate"] {
        for shell in ["/bin/bash", "/bin/zsh"] {
            let repo = Repo::new();
            let stop = AtomicBool::new(false);
            let head = commit(&repo, "base");
            fs::write(repo.0.join("file"), "selected\n").unwrap();
            run(repo.cwd(), &["stash", "push", "-m", "selected"], &stop).unwrap();
            let selected = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
                .unwrap()
                .trim()
                .to_owned();
            fs::write(repo.0.join("file"), "external\n").unwrap();
            run(repo.cwd(), &["stash", "push", "-m", "external"], &stop).unwrap();
            let external = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
                .unwrap()
                .trim()
                .to_owned();
            run(repo.cwd(), &["stash", "drop", "stash@{0}"], &stop).unwrap();
            fs::set_permissions(
                repo.0.join(".git/refs/stash"),
                fs::Permissions::from_mode(0o660),
            )
            .unwrap();
            fs::set_permissions(
                repo.0.join(".git/logs/refs/stash"),
                fs::Permissions::from_mode(0o640),
            )
            .unwrap();
            let reference = run(repo.cwd(), &["symbolic-ref", "HEAD"], &stop).unwrap();
            let work = repo.0.join(".git/action");
            fs::create_dir(&work).unwrap();
            let wrapper = repo.0.join(".git/git-wrapper");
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
                        include_str!("../commit_actions.sh"),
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
                fs::read_to_string(repo.0.join(".git/lock-checked")).unwrap(),
                "checked"
            );
            let before = fs::read_to_string(repo.0.join(".git/reflog-before")).unwrap();
            let after = fs::read_to_string(repo.0.join(".git/logs/refs/stash")).unwrap();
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
                fs::metadata(repo.0.join(".git/refs/stash"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o660
            );
            assert_eq!(
                fs::metadata(repo.0.join(".git/logs/refs/stash"))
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
                assert!(fs::read_dir(repo.0.join(path)).unwrap().all(|entry| {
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
    commit(&repo, "base");
    fs::write(repo.0.join("file"), "saved\n").unwrap();
    run(repo.cwd(), &["stash", "push", "-m", "saved"], &stop).unwrap();
    let selected = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    run(repo.cwd(), &["pack-refs", "--all"], &stop).unwrap();
    assert!(
        fs::read_to_string(repo.0.join(".git/packed-refs"))
            .unwrap()
            .contains("refs/stash")
    );
    for lock in [
        "refs/stash.lock",
        "packed-refs.lock",
        "logs/refs/stash.lock",
    ] {
        let path = repo.0.join(".git").join(lock);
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
        !fs::read_to_string(repo.0.join(".git/packed-refs"))
            .unwrap()
            .contains("refs/stash")
    );
    assert!(run(repo.cwd(), &["rev-parse", "--verify", "HEAD"], &stop).is_ok());
}

#[test]
fn stash_delete_from_a_worktree_subdirectory_updates_the_common_store() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let head = commit(&repo, "base");
    fs::write(repo.0.join("file"), "saved\n").unwrap();
    run(repo.cwd(), &["stash", "push", "-m", "saved"], &stop).unwrap();
    let selected = run(repo.cwd(), &["rev-parse", "refs/stash"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    let tree = repo.0.join(".git/fixture-worktree");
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
    fs::create_dir(tree.join("nested")).unwrap();
    let nested = Repo(tree.join("nested"));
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

#[test]
fn a_dirty_checkout_can_be_retried_with_a_stash_that_is_reapplied() {
    let repo = Repo::new();
    let first = commit(&repo, "first");
    commit(&repo, "second");
    fs::write(repo.0.join("local"), "kept\n").unwrap();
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
    assert_eq!(fs::read_to_string(repo.0.join("local")).unwrap(), "kept\n");
}
