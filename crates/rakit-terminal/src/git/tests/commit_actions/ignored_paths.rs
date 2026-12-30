use super::*;

#[test]
fn rewrites_refuse_ignored_files_in_intermediate_trees_before_mutating() {
    for kind in ["squash", "fixup", "rebase"] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        let base = repo.commit("base");
        fs::write(repo.path().join("private"), "tracked").unwrap();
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
        fs::write(repo.path().join(".git/info/exclude"), "private\n").unwrap();
        fs::write(repo.path().join("private"), "KEEP PRIVATE").unwrap();
        let error = perform(&repo, kind, &[two.clone(), one], &base, "", "").unwrap_err();
        assert!(error.contains("Rewrite refused"), "{kind}: {error}");
        assert_eq!(
            fs::read_to_string(repo.path().join("private")).unwrap(),
            "KEEP PRIVATE"
        );
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            two
        );
        assert!(!repo.path().join(".git/rebase-merge").exists());
    }
}

#[test]
fn ignored_path_validation_batches_git_calls_and_keeps_literal_paths() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    repo.commit("base");
    fs::create_dir_all(repo.path().join("src/nested")).unwrap();
    let mut hashes = Vec::new();
    for version in 0..5 {
        for n in 0..20 {
            let name = if n == 0 {
                "literal\n日本.txt".to_owned()
            } else {
                format!("file-{n}.txt")
            };
            fs::write(
                repo.path().join("src/nested").join(name),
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
    let work = repo.path().join(".git/action");
    fs::create_dir(&work).unwrap();
    let wrapper = repo.path().join(".git/git-wrapper");
    fs::write(&wrapper,"#!/bin/sh\nprintf x >> .git/all-git.calls\nfor arg in \"$@\"; do [ \"$arg\" != check-ignore ] || printf x >> .git/check-ignore.calls; done\nexec /usr/bin/git \"$@\"\n").unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o700)).unwrap();
    let mut command = Command::new("/bin/bash");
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
    let output =
        crate::process_wait::run_prepared_grouped(command, &stop, Duration::from_secs(15)).unwrap();
    result(output.stdout, "squash").unwrap();
    assert!(
        fs::read(repo.path().join(".git/check-ignore.calls"))
            .unwrap()
            .len()
            <= 6,
        "at most one check-ignore process per tree, never per file/folder"
    );
    assert!(
        fs::read(repo.path().join(".git/all-git.calls"))
            .unwrap()
            .len()
            <= 32,
        "metadata and operation guards must be batched as well"
    );
    assert_eq!(
        fs::read_to_string(repo.path().join("src/nested/literal\n日本.txt")).unwrap(),
        "version 4\n"
    );
}

#[test]
fn deep_shared_parents_do_not_exhaust_the_batch_but_each_file_remains_checked() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    repo.commit("base");
    let mut folder = repo.path().to_owned();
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
    fs::write(repo.path().join(".git/info/exclude"), "z-private\n").unwrap();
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

#[test]
fn hard_reset_and_delete_do_not_overwrite_ignored_local_files() {
    for action in ["reset", "delete"] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        repo.commit("base");
        fs::write(repo.path().join("private.env"), "old tracked value\n").unwrap();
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
        fs::write(repo.path().join(".git/info/exclude"), "private.env\n").unwrap();
        fs::write(repo.path().join("private.env"), "KEEP IGNORED DRAFT\n").unwrap();
        let index = fs::read(repo.path().join(".git/index")).unwrap();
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
            fs::read_to_string(repo.path().join("private.env")).unwrap(),
            "KEEP IGNORED DRAFT\n"
        );
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            head
        );
        assert_eq!(fs::read(repo.path().join(".git/index")).unwrap(), index);
        fs::remove_file(repo.path().join("private.env")).unwrap();
        perform(&repo, action, &[selected], "", "", "hard").unwrap();
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
                .unwrap()
                .trim(),
            old
        );
        assert_eq!(
            fs::read_to_string(repo.path().join("private.env")).unwrap(),
            "old tracked value\n"
        );
    }
}

#[test]
fn stash_apply_never_overwrites_existing_ignored_files() {
    for tracked in [false, true] {
        let repo = Repo::new();
        let stop = AtomicBool::new(false);
        repo.commit("base");
        fs::write(repo.path().join("private.env"), "saved private\n").unwrap();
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
        fs::write(repo.path().join(".git/info/exclude"), "private.env\n").unwrap();
        fs::write(repo.path().join("private.env"), "KEEP PRIVATE\n").unwrap();
        let result = perform(&repo, "stash-apply", &[hash.trim().into()], "", "", "");
        assert!(
            result.is_err(),
            "ignored collision must be refused, tracked={tracked}"
        );
        assert_eq!(
            fs::read_to_string(repo.path().join("private.env")).unwrap(),
            "KEEP PRIVATE\n"
        );
        assert_eq!(
            run(repo.cwd(), &["rev-parse", "refs/stash"], &stop).unwrap(),
            hash
        );
    }
}
