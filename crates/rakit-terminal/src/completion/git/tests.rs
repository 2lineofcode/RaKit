// Ported from RaKit `terminal/git/{aliases_tests,completion_tests}.rs`.
// The alias frame case is RaKit's shell protocol, which the native app does not use.
use super::{RefScope, aliases::*, refs::*, run};
use crate::completion::cli_specs;
use std::sync::atomic::AtomicBool;

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).into()).collect()
}

#[test]
fn config_alias_records_preserve_precedence_case_and_bounds() {
    let aliases = decode(
        "alias.st\nstatus\0alias.st.command\nlog\0alias.st\ndiff\0alias.日本.command\ncheckout\0alias.invalid\nbad\nvalue\0alias.partial\nstatus",
        '\0',
    );
    assert_eq!(aliases.len(), 4);
    assert_eq!(
        resolve(&words(&["git", "ST"]), &aliases),
        words(&["git", "diff"])
    );
    assert_eq!(
        resolve(&words(&["git", "日本"]), &aliases),
        words(&["git", "checkout"])
    );
    let modern = decode("alias.Mixed.command\nstatus\0", '\0');
    assert_eq!(
        resolve(&words(&["git", "Mixed"]), &modern),
        words(&["git", "status"])
    );
    assert_eq!(
        resolve(&words(&["git", "mixed"]), &modern),
        words(&["git", "mixed"])
    );
    let aliases = decode(&"alias.st\x1fstatus\x1e".repeat(100), '\x1e');
    assert_eq!(aliases.len(), 80);
    assert!(decode(&format!("alias.large\n{}\0", "x".repeat(4097)), '\0').is_empty());
    assert!(decode("alias.bad\x1funsafe\x07value\x1e", '\x1e').is_empty());
}

#[test]
fn git_alias_resolution_is_literal_chained_and_cannot_replace_builtins() {
    let aliases = decode(
        "alias.st\nstatus\0alias.ss\nst --short\0alias.co\ncheckout\0alias.a\nb\0alias.b\na\0alias.danger\n!touch marker\0alias.status\ncheckout\0alias.quoted\nlog --format='a b' \"c\\q\"\0",
        '\0',
    );
    assert!(needed(&words(&["git"])));
    assert!(needed(&words(&["git", "ss"])));
    assert!(!needed(&words(&["git", "status"])));
    assert!(!needed(&words(&["git", "-C", "/elsewhere", "ss"])));
    assert_eq!(
        resolve(&words(&["git", "ss", "--branch"]), &aliases),
        words(&["git", "status", "--short", "--branch"])
    );
    assert_eq!(
        resolve(&words(&["git", "-P", "co"]), &aliases),
        words(&["git", "-P", "checkout"])
    );
    assert_eq!(
        resolve(&words(&["git", "status"]), &aliases),
        words(&["git", "status"])
    );
    assert_eq!(
        resolve(&words(&["git", "a"]), &aliases),
        words(&["git", "a"])
    );
    assert_eq!(
        resolve(&words(&["git", "danger"]), &aliases),
        words(&["git", "danger"])
    );
    assert_eq!(
        resolve(&words(&["git", "quoted"]), &aliases),
        words(&["git", "log", "--format=a b", "cq"])
    );
    assert_eq!(
        split("log 'a; $(touch marker)' \"\""),
        Some(words(&["log", "a; $(touch marker)", ""]))
    );
    assert!(split("log 'unfinished").is_none());
    assert!(split("log trailing\\").is_none());
    let candidates = candidates(&aliases, "s");
    assert!(
        candidates
            .iter()
            .any(|entry| entry.value == "st" && entry.kind == "git_alias")
    );
    assert!(!candidates.iter().any(|entry| entry.value == "status"));
    assert!(
        candidates
            .iter()
            .any(|entry| entry.value == "st" && entry.label == "status")
    );
}

#[test]
fn real_git_config_aliases_are_read_without_running_their_definitions() {
    let fixture = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("/usr/bin/git")
            .args(args)
            .env_clear()
            .env("HOME", fixture.path())
            .env("PATH", "/usr/bin:/bin")
            .current_dir(fixture.path())
            .output()
            .unwrap()
    };
    assert!(git(&["init", "--quiet"]).status.success());
    for (key, value) in [
        ("alias.st", "status"),
        ("alias.ss", "st --short"),
        ("alias.co", "checkout"),
        ("alias.danger", "!touch marker"),
    ] {
        assert!(git(&["config", key, value]).status.success());
    }
    let output = git(&[
        "--no-pager",
        "--no-optional-locks",
        "-c",
        "core.fsmonitor=false",
        "config",
        "--null",
        "--get-regexp",
        "^alias\\.",
    ]);
    assert!(output.status.success());
    let aliases = decode(std::str::from_utf8(&output.stdout).unwrap(), '\0');
    assert_eq!(
        resolve(&words(&["git", "ss"]), &aliases),
        words(&["git", "status", "--short"])
    );
    let plan = cli_specs::query(&resolve(&words(&["git", "co"]), &aliases), "", false)
        .unwrap()
        .unwrap();
    assert!(plan.refs.is_some());
    let wrapped = words(&["env", "FIRST=one", "SECOND=two", "git", "co"]);
    let start = cli_specs::query(&wrapped, "", false)
        .unwrap()
        .unwrap()
        .git_start
        .unwrap();
    let expanded = [
        wrapped[..start].to_vec(),
        resolve(&wrapped[start..], &aliases),
    ]
    .concat();
    assert_eq!(
        expanded,
        words(&["env", "FIRST=one", "SECOND=two", "git", "checkout"])
    );
    assert!(
        cli_specs::query(&expanded, "", false)
            .unwrap()
            .unwrap()
            .refs
            .is_some()
    );
    assert!(!fixture.path().join("marker").exists());
    assert!(local("/missing/git/fixture", &AtomicBool::new(false)).is_err());
    assert!(local(fixture.path().to_str().unwrap(), &AtomicBool::new(true)).is_err());
}

#[test]
fn references_are_literal_current_repository_metadata_without_mutation_or_callbacks() {
    let fixture = tempfile::tempdir().unwrap();
    let cwd = fixture.path().to_str().unwrap();
    let stopped = AtomicBool::new(false);
    run(cwd, &["init", "--quiet"], &stopped).unwrap();
    std::fs::create_dir(fixture.path().join("empty-hooks")).unwrap();
    run(
        cwd,
        &[
            "config",
            "core.hooksPath",
            fixture.path().join("empty-hooks").to_str().unwrap(),
        ],
        &stopped,
    )
    .unwrap();
    run(
        cwd,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "--no-verify",
            "-qm",
            "fixture",
        ],
        &stopped,
    )
    .unwrap();
    for name in [
        "feature/input",
        "feature/日本",
        "other",
        "literal;touch-marker",
    ] {
        run(cwd, &["branch", name], &stopped).unwrap();
    }
    run(cwd, &["tag", "feature/tag"], &stopped).unwrap();
    run(
        cwd,
        &["update-ref", "refs/remotes/origin/feature-remote", "HEAD"],
        &stopped,
    )
    .unwrap();
    run(
        cwd,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/feature-remote",
        ],
        &stopped,
    )
    .unwrap();
    run(
        cwd,
        &["config", "alias.feature-command", "!touch marker"],
        &stopped,
    )
    .unwrap();
    let head = std::fs::read(fixture.path().join(".git/HEAD")).unwrap();
    let entries = references(cwd, "feature/", RefScope::LocalBranches, &stopped).unwrap();
    assert_eq!(
        entries.iter().map(|e| e.value.as_str()).collect::<Vec<_>>(),
        ["feature/input", "feature/日本"]
    );
    assert!(entries.iter().all(|e| e.kind == "branch" && !e.is_dir));
    let revisions = references(cwd, "feature/", RefScope::Revisions, &stopped).unwrap();
    assert!(
        revisions
            .iter()
            .any(|e| e.value == "feature/tag" && e.kind == "tag")
    );
    let remotes = references(cwd, "origin/", RefScope::Revisions, &stopped).unwrap();
    assert_eq!(
        remotes.iter().map(|e| e.value.as_str()).collect::<Vec<_>>(),
        ["origin/HEAD", "origin/feature-remote"]
    );
    assert!(
        references(cwd, "origin/", RefScope::LocalBranches, &stopped)
            .unwrap()
            .is_empty()
    );
    let mut range = references(
        cwd,
        "feature/input...feature/tag",
        RefScope::Revisions,
        &stopped,
    )
    .unwrap();
    assert_eq!(range.len(), 1);
    assert_eq!(range[0].value, "feature/input...feature/tag");
    range_starts(&mut range, "feature/input...feature/tag");
    assert_eq!(range.len(), 1);
    let mut starts = references(cwd, "feature/", RefScope::Revisions, &stopped).unwrap();
    range_starts(&mut starts, "feature/");
    assert_eq!(starts.len(), revisions.len() * 2);
    assert!(
        starts
            .iter()
            .any(|e| e.value == "feature/tag.." && e.kind == "tag")
    );
    assert_eq!(
        references(cwd, "fip", RefScope::LocalBranches, &stopped).unwrap()[0].value,
        "feature/input"
    );
    assert!(
        references(cwd, "$(touch marker)", RefScope::Revisions, &stopped)
            .unwrap()
            .is_empty()
    );
    assert!(!fixture.path().join("marker").exists());
    assert_eq!(
        std::fs::read(fixture.path().join(".git/HEAD")).unwrap(),
        head
    );
    stopped.store(true, std::sync::atomic::Ordering::Release);
    assert!(references(cwd, "", RefScope::Revisions, &stopped).is_err());
}
