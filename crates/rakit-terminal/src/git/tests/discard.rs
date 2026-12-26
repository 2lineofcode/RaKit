use super::*;
use std::{fs, os::unix::fs::symlink, path::PathBuf};
struct Repo(PathBuf);
impl Repo {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rakit-discard-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let result = Self(path);
        run(result.cwd(), &["init", "--quiet"], &AtomicBool::new(false)).unwrap();
        result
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
fn file(path: &str, group: &str) -> model::DiscardFile {
    model::DiscardFile {
        path: path.into(),
        group: group.into(),
    }
}

#[test]
fn discard_restores_index_version_and_deletes_only_confirmed_untracked_files() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    fs::write(repo.0.join("tracked.txt"), "index version\n").unwrap();
    fs::write(repo.0.join("keep.txt"), "keep staged\n").unwrap();
    run(repo.cwd(), &["add", "--", "tracked.txt", "keep.txt"], &stop).unwrap();
    fs::write(repo.0.join("tracked.txt"), "working edit\n").unwrap();
    fs::create_dir(repo.0.join("nested")).unwrap();
    fs::write(repo.0.join("nested/-new [x] 日本.txt"), "delete\n").unwrap();
    symlink("keep.txt", repo.0.join("link")).unwrap();
    let confirmed = vec![
        file("tracked.txt", "modified"),
        file("nested/-new [x] 日本.txt", "untracked"),
        file("link", "untracked"),
    ];
    fs::write(repo.0.join("arrived-later.txt"), "not confirmed\n").unwrap();
    discard::discard(repo.cwd(), &confirmed, &stop).unwrap();
    assert_eq!(
        fs::read_to_string(repo.0.join("tracked.txt")).unwrap(),
        "index version\n"
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("keep.txt")).unwrap(),
        "keep staged\n"
    );
    assert!(!repo.0.join("nested/-new [x] 日本.txt").exists());
    assert!(fs::symlink_metadata(repo.0.join("link")).is_err());
    assert!(repo.0.join("arrived-later.txt").exists());
    assert_eq!(
        run(repo.cwd(), &["show", ":tracked.txt"], &stop).unwrap(),
        "index version\n"
    );
    assert_eq!(
        snapshot(repo.cwd(), &stop)
            .unwrap()
            .changes
            .iter()
            .filter(|file| file.group == "staged")
            .count(),
        2
    );
    staging::unstage_all(repo.cwd(), &stop).unwrap();
    assert!(
        snapshot(repo.cwd(), &stop)
            .unwrap()
            .changes
            .iter()
            .all(|file| file.group == "untracked")
    );
    assert_eq!(
        fs::read_to_string(repo.0.join("tracked.txt")).unwrap(),
        "index version\n"
    );
    staging::unstage_all(repo.cwd(), &stop).unwrap();
}

#[test]
fn invalid_stale_and_directory_discard_requests_do_not_delete_files() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    fs::write(repo.0.join("keep.txt"), "keep\n").unwrap();
    for request in [
        vec![],
        vec![file("../keep.txt", "untracked")],
        vec![file("keep.txt", "staged")],
        vec![file("keep.txt", "modified")],
        vec![
            file("keep.txt", "untracked"),
            file("missing.txt", "untracked"),
        ],
        vec![file("keep.txt", "untracked"), file("keep.txt", "untracked")],
    ] {
        assert!(discard::discard(repo.cwd(), &request, &stop).is_err());
        assert_eq!(
            fs::read_to_string(repo.0.join("keep.txt")).unwrap(),
            "keep\n"
        );
    }
    fs::create_dir(repo.0.join("embedded")).unwrap();
    run(
        repo.0.join("embedded").to_str().unwrap(),
        &["init", "--quiet"],
        &stop,
    )
    .unwrap();
    assert!(
        discard::discard(
            repo.cwd(),
            &[
                file("keep.txt", "untracked"),
                file("embedded/", "untracked")
            ],
            &stop
        )
        .is_err()
    );
    assert!(repo.0.join("keep.txt").exists());
    stop.store(true, std::sync::atomic::Ordering::Release);
    assert!(discard::discard(repo.cwd(), &[file("keep.txt", "untracked")], &stop).is_err());
    assert!(repo.0.join("keep.txt").exists());
}
