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
            "rakit-commit-{}-{}",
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
fn validates_bounded_messages() {
    for message in [
        "",
        " \n",
        "bad\0message",
        "bad\u{1b}message",
        &"x".repeat(8193),
        &"界".repeat(2731),
    ] {
        assert!(validate_message(message).is_err());
    }
    assert!(validate_message("title\n\nbody\t$(literal)").is_ok());
}

#[test]
fn commits_only_index_and_preserves_literal_multiline_message() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    fs::write(repo.0.join("file"), "staged\n").unwrap();
    run(repo.cwd(), &["add", "--", "file"], &stop).unwrap();
    fs::write(repo.0.join("file"), "unstaged\n").unwrap();
    fs::write(repo.0.join("untracked"), "keep\n").unwrap();
    fs::create_dir(repo.0.join("nested")).unwrap();
    let message = "--amend $(literal) `literal`\n\nbody 日本";
    commit(repo.0.join("nested").to_str().unwrap(), message, &stop).unwrap();
    assert_eq!(
        run(repo.cwd(), &["show", "HEAD:file"], &stop).unwrap(),
        "staged\n"
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("file")).unwrap(),
        "unstaged\n"
    );
    assert!(run(repo.cwd(), &["show", "HEAD:untracked"], &stop).is_err());
    assert_eq!(
        run(repo.cwd(), &["log", "-1", "--format=%B"], &stop)
            .unwrap()
            .trim_end(),
        message
    );
    assert!(commit(repo.cwd(), "nothing staged", &stop).is_err());
}

#[test]
fn rejecting_hook_keeps_index_and_does_not_create_commit() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let hooks = repo.0.join("hooks");
    fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
    run(
        repo.cwd(),
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
        &stop,
    )
    .unwrap();
    fs::write(repo.0.join("file"), "staged\n").unwrap();
    run(repo.cwd(), &["add", "--", "file"], &stop).unwrap();
    let index = run(repo.cwd(), &["ls-files", "--stage", "-z"], &stop).unwrap();
    assert!(commit(repo.cwd(), "keep message", &stop).is_err());
    assert!(run(repo.cwd(), &["rev-parse", "--verify", "HEAD"], &stop).is_err());
    assert_eq!(
        run(repo.cwd(), &["ls-files", "--stage", "-z"], &stop).unwrap(),
        index
    );
}

#[test]
fn refuses_unresolved_conflicts() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    fs::write(repo.0.join("file"), "base\n").unwrap();
    run(repo.cwd(), &["add", "--", "file"], &stop).unwrap();
    commit(repo.cwd(), "base", &stop).unwrap();
    run(repo.cwd(), &["branch", "other"], &stop).unwrap();
    fs::write(repo.0.join("file"), "main\n").unwrap();
    run(repo.cwd(), &["add", "--", "file"], &stop).unwrap();
    commit(repo.cwd(), "main", &stop).unwrap();
    let main = run(repo.cwd(), &["rev-parse", "HEAD"], &stop).unwrap();
    run(repo.cwd(), &["switch", "--quiet", "other"], &stop).unwrap();
    fs::write(repo.0.join("file"), "other\n").unwrap();
    run(repo.cwd(), &["add", "--", "file"], &stop).unwrap();
    commit(repo.cwd(), "other", &stop).unwrap();
    assert!(run(repo.cwd(), &["merge", "--no-edit", main.trim()], &stop).is_err());
    assert_eq!(
        commit(repo.cwd(), "blocked", &stop).unwrap_err(),
        "Resolve Git conflicts before committing."
    );
}

#[test]
fn nested_commit_preserves_relative_hooks_and_commits_the_root_index() {
    use std::os::unix::fs::PermissionsExt;
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let nested = repo.0.join("nested space 日本");
    fs::create_dir(&nested).unwrap();
    let hook = repo.0.join(".git/hooks/pre-commit");
    fs::write(&hook, "#!/bin/sh\npwd > .git/hook-cwd\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o700)).unwrap();
    run(
        repo.cwd(),
        &["config", "core.hooksPath", ".git/hooks"],
        &stop,
    )
    .unwrap();
    fs::write(repo.0.join("root-file"), "staged root\n").unwrap();
    fs::write(nested.join("nested-file"), "staged nested\n").unwrap();
    run(
        repo.cwd(),
        &["add", "root-file", "nested space 日本/nested-file"],
        &stop,
    )
    .unwrap();
    fs::write(repo.0.join("draft"), "keep unstaged\n").unwrap();
    commit(nested.to_str().unwrap(), "nested commit", &stop).unwrap();
    assert_eq!(
        run(repo.cwd(), &["show", "HEAD:root-file"], &stop).unwrap(),
        "staged root\n"
    );
    assert_eq!(
        run(
            repo.cwd(),
            &["show", "HEAD:nested space 日本/nested-file"],
            &stop
        )
        .unwrap(),
        "staged nested\n"
    );
    assert!(run(repo.cwd(), &["show", "HEAD:draft"], &stop).is_err());
    let hook_cwd = fs::read_to_string(repo.0.join(".git/hook-cwd")).unwrap();
    assert_eq!(
        fs::canonicalize(hook_cwd.trim_end()).unwrap(),
        fs::canonicalize(&repo.0).unwrap()
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("draft")).unwrap(),
        "keep unstaged\n"
    );
}
