use super::*;
use crate::git::{
    model, run, staging,
    status::{parse, snapshot},
};
use std::{fs, sync::atomic::Ordering};

#[test]
fn one_hunk_is_staged_and_unstaged_without_the_others() {
    let directory = tempfile::tempdir().unwrap();
    let cwd = directory.path().to_str().unwrap();
    let stopped = AtomicBool::new(false);
    run(cwd, &["init", "--quiet"], &stopped).unwrap();
    let lines: Vec<String> = (1..=20).map(|line| format!("line {line}\n")).collect();
    let file = directory.path().join("a.txt");
    fs::write(&file, lines.concat()).unwrap();
    run(cwd, &["add", "a.txt"], &stopped).unwrap();
    let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
    let commit = ["commit", "--quiet", "--no-gpg-sign", "-m", "root"];
    run(cwd, &[&identity[..], &commit].concat(), &stopped).unwrap();
    let changed = lines
        .concat()
        .replace("line 2\n", "two\n")
        .replace("line 18\n", "eighteen\n");
    fs::write(&file, &changed).unwrap();
    let diff = |group| crate::git::diff::inspect(cwd, "a.txt", group, &stopped).unwrap();
    let second = |text: &str| text[text.rfind("\n@@ ").unwrap() + 1..].to_owned();
    let hunk = second(&diff("modified"));
    staging::hunk(cwd, "a.txt", "modified", &hunk, &stopped).unwrap();
    assert!(diff("staged").contains("+eighteen") && !diff("staged").contains("+two"));
    assert!(diff("modified").contains("+two") && !diff("modified").contains("+eighteen"));
    // The hunk is no longer unstaged, so a second request is stale.
    assert!(staging::hunk(cwd, "a.txt", "modified", &hunk, &stopped).is_err());
    let hunk = second(&diff("staged"));
    staging::hunk(cwd, "a.txt", "staged", &hunk, &stopped).unwrap();
    assert!(diff("modified").contains("+eighteen"));
    assert_eq!(fs::read_to_string(&file).unwrap(), changed);
}

#[test]
fn status_preserves_literal_names_and_dual_groups() {
    let result =
        parse("AM folder/日本 <b>.txt\0R  new.txt\0old.txt\0?? -file.txt\0UU conflict\0").unwrap();
    assert_eq!(result.changes.len(), 5);
    assert_eq!(result.changes[0].path, "folder/日本 <b>.txt");
    assert_eq!(result.changes[0].group, "staged");
    assert_eq!(result.changes[1].group, "modified");
    assert_eq!(result.changes[2].path, "new.txt");
    for text in [
        "M  ../escape\0",
        "?? /absolute\0",
        "?? bad\nname\0",
        "R  new\0",
        "M  missing terminator",
        "XX unknown\0",
        "M\0",
    ] {
        assert!(parse(text).is_err(), "{text:?}");
    }
    assert!(parse(&"?? file\0".repeat(501)).is_err());
    assert!(parse("").unwrap().changes.is_empty());
    let ignored = parse("!! cache/\0").unwrap();
    assert_eq!(ignored.changes[0].status, "Ignored");
    assert_eq!(ignored.changes[0].group, "ignored");
}

#[test]
fn local_git_read_is_literal_bounded_and_cancellable() {
    let directory = std::env::temp_dir().join(format!(
        "rakit-git-inspector-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&directory).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(directory.clone());
    let stopped = AtomicBool::new(false);
    let cwd = directory.to_str().unwrap();
    run(cwd, &["init", "--quiet"], &stopped).unwrap();
    let path = "literal [x] 日本.txt";
    fs::write(directory.join(path), "old\n").unwrap();
    run(cwd, &["add", "--", path], &stopped).unwrap();
    fs::write(directory.join(path), "new\n").unwrap();
    fs::create_dir(directory.join("nested")).unwrap();
    fs::write(directory.join("nested/new.txt"), "new").unwrap();
    fs::write(directory.join(".git/info/exclude"), "cache/\n").unwrap();
    fs::create_dir(directory.join("nested/cache")).unwrap();
    fs::write(directory.join("nested/cache/ignored.txt"), "ignored").unwrap();
    let nested = status::explorer(directory.join("nested").to_str().unwrap(), &stopped).unwrap();
    assert_eq!(nested.changes.len(), 2);
    assert!(nested.changes.iter().any(|change| change.path == "new.txt"));
    assert!(
        nested
            .changes
            .iter()
            .any(|change| change.path == "cache/" && change.status == "Ignored")
    );
    fs::remove_dir_all(directory.join("nested/cache")).unwrap();
    fs::remove_file(directory.join("nested/new.txt")).unwrap();
    fs::remove_dir(directory.join("nested")).unwrap();
    let files = snapshot(cwd, &stopped).unwrap();
    assert_eq!(files.changes.len(), 2);
    assert!(files.changes.iter().all(|file| file.path == path));
    let diff = run(
        cwd,
        &["diff", "--no-ext-diff", "--no-textconv", "--", path],
        &stopped,
    )
    .unwrap();
    assert!(diff.contains("-old\n+new\n"));
    let preview = super::diff::inspect(cwd, path, "modified", &stopped).unwrap();
    assert!(preview.contains("-old\n+new\n"));
    assert!(
        super::diff::inspect(cwd, path, "staged", &stopped)
            .unwrap()
            .contains("+old\n")
    );
    assert!(super::diff::inspect(cwd, "../outside", "modified", &stopped).is_err());
    assert!(super::diff::inspect(cwd, "missing", "modified", &stopped).is_err());
    assert!(super::diff::inspect(cwd, path, "untracked", &stopped).is_err());
    fs::create_dir(directory.join("nested")).unwrap();
    assert!(
        super::diff::inspect(
            directory.join("nested").to_str().unwrap(),
            path,
            "modified",
            &stopped
        )
        .unwrap()
        .contains("-old\n+new\n")
    );
    // An external diff configured in the repository must never be executed.
    let marker = directory.join("external-driver-ran");
    let driver = directory.join("driver.sh");
    fs::write(
        &driver,
        format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&driver, fs::Permissions::from_mode(0o700)).unwrap();
    run(
        cwd,
        &["config", "diff.external", driver.to_str().unwrap()],
        &stopped,
    )
    .unwrap();
    assert!(
        super::diff::inspect(cwd, path, "modified", &stopped)
            .unwrap()
            .contains("+new")
    );
    assert!(!marker.exists());
    assert_eq!(
        snapshot(cwd, &stopped)
            .unwrap()
            .changes
            .iter()
            .filter(|file| file.path == path)
            .count(),
        2,
        "reading does not stage changes"
    );
    stopped.store(true, Ordering::Release);
    assert!(snapshot(cwd, &stopped).is_err());
    assert!(super::directory("/does/not/exist").is_err());
}

#[test]
fn stage_unstage_only_the_selected_file_including_unborn_head() {
    let directory = std::env::temp_dir().join(format!(
        "rakit-git-staging-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&directory).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(directory.clone());
    let cwd = directory.to_str().unwrap();
    let stopped = AtomicBool::new(false);
    run(cwd, &["init", "--quiet"], &stopped).unwrap();
    let path = "-literal [x] 日本.txt";
    fs::write(directory.join(path), "first\n").unwrap();
    fs::write(directory.join("other.txt"), "keep staged\n").unwrap();
    run(cwd, &["add", "--", "other.txt"], &stopped).unwrap();
    fs::write(directory.join(".git/index.lock"), "owned test lock").unwrap();
    assert!(super::staging::change(cwd, path, "untracked", &stopped).is_err());
    assert_eq!(fs::read_to_string(directory.join(path)).unwrap(), "first\n");
    fs::remove_file(directory.join(".git/index.lock")).unwrap();
    super::staging::change(cwd, path, "untracked", &stopped).unwrap();
    assert!(
        snapshot(cwd, &stopped)
            .unwrap()
            .changes
            .iter()
            .any(|file| file.path == path && file.group == "staged")
    );
    super::staging::change(cwd, path, "staged", &stopped).unwrap();
    assert_eq!(fs::read_to_string(directory.join(path)).unwrap(), "first\n");
    assert!(
        snapshot(cwd, &stopped)
            .unwrap()
            .changes
            .iter()
            .any(|file| file.path == "other.txt" && file.group == "staged")
    );
    assert!(
        super::staging::change(cwd, path, "staged", &stopped).is_err(),
        "stale membership is rejected"
    );
    for (path, group) in [
        ("../escape", "untracked"),
        ("/absolute", "modified"),
        ("missing", "modified"),
        (path, "conflicts"),
        (path, "ignored"),
    ] {
        assert!(super::staging::change(cwd, path, group, &stopped).is_err());
    }
    super::staging::change(cwd, path, "untracked", &stopped).unwrap();
    fs::write(directory.join("old-rename.txt"), "rename me\n").unwrap();
    run(cwd, &["add", "--", "old-rename.txt"], &stopped).unwrap();
    run(
        cwd,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "--quiet",
            "--no-gpg-sign",
            "-m",
            "fixture",
        ],
        &stopped,
    )
    .unwrap();
    fs::write(directory.join(path), "second\n").unwrap();
    fs::write(directory.join("other.txt"), "unrelated staged edit\n").unwrap();
    run(cwd, &["add", "--", "other.txt"], &stopped).unwrap();
    fs::create_dir(directory.join("nested")).unwrap();
    let nested = directory.join("nested");
    super::staging::change(nested.to_str().unwrap(), path, "modified", &stopped).unwrap();
    assert!(
        super::diff::inspect(cwd, path, "staged", &stopped)
            .unwrap()
            .contains("+second")
    );
    super::staging::change(nested.to_str().unwrap(), path, "staged", &stopped).unwrap();
    assert_eq!(
        fs::read_to_string(directory.join(path)).unwrap(),
        "second\n"
    );
    assert!(
        snapshot(cwd, &stopped)
            .unwrap()
            .changes
            .iter()
            .any(|file| file.path == "other.txt" && file.group == "staged")
    );
    fs::remove_file(directory.join(path)).unwrap();
    super::staging::change(cwd, path, "modified", &stopped).unwrap();
    super::staging::change(cwd, path, "staged", &stopped).unwrap();
    assert!(
        !directory.join(path).exists(),
        "unstage deletion does not restore the file"
    );
    run(
        cwd,
        &["mv", "--", "old-rename.txt", "renamed.txt"],
        &stopped,
    )
    .unwrap();
    super::staging::change(cwd, "renamed.txt", "staged", &stopped).unwrap();
    assert_eq!(
        fs::read_to_string(directory.join("renamed.txt")).unwrap(),
        "rename me\n"
    );
    assert_eq!(
        run(cwd, &["diff", "--cached", "--name-only"], &stopped).unwrap(),
        "other.txt\n"
    );
}

#[test]
fn stage_all_includes_modified_deleted_and_untracked_without_replacing_staged_content() {
    let directory = std::env::temp_dir().join(format!(
        "rakit-git-all-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&directory).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(directory.clone());
    let stopped = AtomicBool::new(false);
    let cwd = directory.to_str().unwrap();
    run(cwd, &["init", "--quiet"], &stopped).unwrap();
    for path in ["edit.txt", "delete.txt"] {
        fs::write(directory.join(path), "base\n").unwrap();
    }
    run(cwd, &["add", "--", "edit.txt", "delete.txt"], &stopped).unwrap();
    run(
        cwd,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "--quiet",
            "--no-gpg-sign",
            "-m",
            "fixture",
        ],
        &stopped,
    )
    .unwrap();
    fs::write(directory.join("edit.txt"), "edited\n").unwrap();
    fs::remove_file(directory.join("delete.txt")).unwrap();
    fs::write(directory.join("-new [x] 日本.txt"), "new\n").unwrap();
    fs::write(directory.join("keep.txt"), "already staged\n").unwrap();
    run(cwd, &["add", "--", "keep.txt"], &stopped).unwrap();
    fs::create_dir(directory.join("nested")).unwrap();
    staging::all(directory.join("nested").to_str().unwrap(), &stopped).unwrap();
    let changes = snapshot(cwd, &stopped).unwrap().changes;
    assert_eq!(changes.len(), 4);
    assert!(changes.iter().all(|file| file.group == "staged"));
    assert_eq!(
        run(cwd, &["show", ":keep.txt"], &stopped).unwrap(),
        "already staged\n"
    );
    assert_eq!(
        fs::read_to_string(directory.join("edit.txt")).unwrap(),
        "edited\n"
    );
    assert!(!directory.join("delete.txt").exists());
    staging::all(cwd, &stopped).unwrap(); // No remaining Changes is a no-op.
    let request = |path: &str, group: &str| model::DiscardFile {
        path: path.into(),
        group: group.into(),
    };
    let path = "-new [x] 日本.txt";
    staging::selected(
        cwd,
        "unstage-selected",
        &[request("edit.txt", "staged"), request(path, "staged")],
        &stopped,
    )
    .unwrap();
    let selected = [request("edit.txt", "modified"), request(path, "untracked")];
    assert!(
        staging::selected(cwd, "stash", &selected, &stopped).is_err(),
        "unrelated staged paths cannot enter the stash"
    );
    assert!(
        staging::selected(
            cwd,
            "stage-selected",
            &[
                request("edit.txt", "modified"),
                request("missing.txt", "untracked")
            ],
            &stopped
        )
        .is_err()
    );
    staging::selected(cwd, "stage-selected", &selected, &stopped).unwrap();
    staging::unstage_all(cwd, &stopped).unwrap();
    run(cwd, &["config", "user.name", "Fixture"], &stopped).unwrap();
    run(
        cwd,
        &["config", "user.email", "fixture@example.invalid"],
        &stopped,
    )
    .unwrap();
    staging::selected(
        directory.join("nested").to_str().unwrap(),
        "stash",
        &selected,
        &stopped,
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(directory.join("edit.txt")).unwrap(),
        "base\n"
    );
    assert!(!directory.join(path).exists());
    assert!(!directory.join("delete.txt").exists());
    assert!(directory.join("keep.txt").exists());
    let saved = run(
        cwd,
        &["stash", "show", "--include-untracked", "--name-only", "-z"],
        &stopped,
    )
    .unwrap();
    assert_eq!(
        saved
            .split_terminator('\0')
            .collect::<std::collections::BTreeSet<_>>(),
        std::collections::BTreeSet::from(["edit.txt", path])
    );
}
