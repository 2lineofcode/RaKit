use super::*;
use std::{fs, path::PathBuf, sync::atomic::Ordering};

#[test]
fn numstat_is_bounded_literal_and_preserves_binary_unknowns() {
    assert_eq!(
        line_counts("2\t3\t日本 file\0-\t-\tbinary\0").unwrap(),
        LineCounts {
            added: 2,
            removed: 3
        }
    );
    assert_eq!(
        line_counts("").unwrap(),
        LineCounts {
            added: 0,
            removed: 0
        }
    );
    for text in [
        "2\t3\tmissing terminator",
        "2\t3\t../escape\0",
        "-\t3\tfile\0",
        "1\t-1\tfile\0",
    ] {
        assert!(line_counts(text).is_err(), "{text:?}");
    }
    assert!(line_counts("18446744073709551615\t0\ta\0").is_ok());
    assert!(line_counts("18446744073709551615\t0\ta\x001\t0\tb\0").is_err());
}

#[test]
fn summary_detects_parent_repo_unborn_detached_and_combined_changes_without_writes() {
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let fixture =
        Fixture(std::env::temp_dir().join(format!("rakit-git-prompt-{}", uuid::Uuid::new_v4())));
    fs::create_dir(&fixture.0).unwrap();
    let cwd = fixture.0.to_str().unwrap();
    let stopped = AtomicBool::new(false);
    assert!(inspect(cwd, &stopped).is_err());
    run(cwd, &["init", "--quiet"], &stopped).unwrap();
    run(cwd, &["symbolic-ref", "HEAD", "refs/heads/main"], &stopped).unwrap();
    fs::write(fixture.0.join("tracked"), "one\ntwo\nthree\n").unwrap();
    let unborn = inspect(cwd, &stopped).unwrap();
    assert_eq!(unborn.branch, "main");
    assert_eq!(unborn.files, 1);
    assert_eq!(unborn.lines, None);
    run(cwd, &["add", "--", "tracked"], &stopped).unwrap();
    run(
        cwd,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "commit",
            "--quiet",
            "-m",
            "fixture",
        ],
        &stopped,
    )
    .unwrap();
    fs::write(fixture.0.join("tracked"), "one\ntwo\nthree\nstaged\n").unwrap();
    run(cwd, &["add", "--", "tracked"], &stopped).unwrap();
    fs::write(fixture.0.join("tracked"), "one\nlast\n").unwrap();
    fs::write(fixture.0.join("untracked"), "not included in line counts\n").unwrap();
    let index = fs::read(fixture.0.join(".git/index")).unwrap();
    fs::create_dir(fixture.0.join("nested")).unwrap();
    let summary = inspect(fixture.0.join("nested").to_str().unwrap(), &stopped).unwrap();
    assert_eq!(summary.branch, "main");
    assert_eq!(summary.files, 2);
    assert_eq!(
        summary.lines,
        Some(LineCounts {
            added: 1,
            removed: 2
        })
    );
    assert_eq!(fs::read(fixture.0.join(".git/index")).unwrap(), index);
    let linked = fixture.0.join("linked");
    run(
        cwd,
        &[
            "-c",
            "core.hooksPath=/dev/null",
            "worktree",
            "add",
            "--quiet",
            "--detach",
            linked.to_str().unwrap(),
            "HEAD",
        ],
        &stopped,
    )
    .unwrap();
    assert!(linked.join(".git").is_file());
    assert_eq!(
        inspect(linked.to_str().unwrap(), &stopped).unwrap().files,
        0
    );
    run(
        cwd,
        &[
            "-c",
            "core.hooksPath=/dev/null",
            "checkout",
            "--detach",
            "--quiet",
        ],
        &stopped,
    )
    .unwrap();
    assert_eq!(
        inspect(cwd, &stopped).unwrap().branch,
        run(cwd, &["rev-parse", "--short", "HEAD"], &stopped)
            .unwrap()
            .trim()
    );
    stopped.store(true, Ordering::Release);
    assert!(inspect(cwd, &stopped).is_err());
}

#[test]
fn remote_summary_validates_status_and_counts_unique_paths() {
    let summary =
        super::remote("## feature/test...origin/feature/test [ahead 1]\0MM 日本.txt\0?? new.txt\0")
            .unwrap();
    assert_eq!(summary.branch, "feature/test");
    assert_eq!(summary.files, 2);
    assert!(summary.lines.is_none());
    assert_eq!(
        super::remote("## No commits yet on main\0").unwrap().branch,
        "main"
    );
    assert_eq!(
        super::remote("## HEAD (no branch)\0").unwrap().branch,
        "HEAD (no branch)"
    );
    for invalid in [
        "## main",
        "main\0",
        "## \0",
        "## bad\nbranch\0",
        "## main\0?? ../escape\0",
        "## main\0?? partial",
    ] {
        assert!(super::remote(invalid).is_err(), "{invalid:?}");
    }
}
