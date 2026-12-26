use super::*;
use std::{fs, os::unix::fs::symlink, path::PathBuf};
struct Repo(PathBuf);
impl Repo {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rakit-git-file-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        let repo = Self(path);
        run(repo.cwd(), &["init", "--quiet"], &AtomicBool::new(false)).unwrap();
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
fn new_files_preview_literal_worktree_or_index_text_without_modifying_either() {
    let repo = Repo::new();
    let stopped = AtomicBool::new(false);
    fs::create_dir(repo.0.join("nested")).unwrap();
    let path = "nested/-file [x] 日本.txt";
    let text = "const value = '<b>😀 �';\n\nnext\n";
    fs::write(repo.0.join(path), text).unwrap();
    assert_eq!(
        inspect(
            repo.0.join("nested").to_str().unwrap(),
            path,
            "untracked",
            &stopped
        )
        .unwrap(),
        text
    );
    fs::write(repo.0.join("empty.txt"), "").unwrap();
    assert_eq!(
        inspect(repo.cwd(), "empty.txt", "untracked", &stopped).unwrap(),
        ""
    );
    run(repo.cwd(), &["add", "--", path], &stopped).unwrap();
    let index = run(repo.cwd(), &["ls-files", "--stage"], &stopped).unwrap();
    fs::write(repo.0.join(path), "newer working tree\n").unwrap();
    assert_eq!(inspect(repo.cwd(), path, "staged", &stopped).unwrap(), text);
    assert_eq!(
        run(repo.cwd(), &["ls-files", "--stage"], &stopped).unwrap(),
        index
    );
    assert_eq!(
        fs::read_to_string(repo.0.join(path)).unwrap(),
        "newer working tree\n"
    );
    assert!(
        inspect(repo.cwd(), path, "untracked", &stopped).is_err(),
        "stale membership rejected"
    );
}

#[test]
fn preview_rejects_binary_limits_special_files_and_paths_outside_the_repo() {
    let repo = Repo::new();
    let stopped = AtomicBool::new(false);
    for (name, bytes) in [
        ("binary", vec![0, 1, 2]),
        ("invalid-utf8", vec![255]),
        ("big", vec![b'a'; LIMIT + 1]),
        ("many-lines", "x\n".repeat(4001).into_bytes()),
    ] {
        fs::write(repo.0.join(name), bytes).unwrap();
        assert!(
            inspect(repo.cwd(), name, "untracked", &stopped).is_err(),
            "{name}"
        );
    }
    fs::write(repo.0.join("target"), "private target").unwrap();
    symlink("target", repo.0.join("link")).unwrap();
    assert!(inspect(repo.cwd(), "link", "untracked", &stopped).is_err());
    fs::create_dir(repo.0.join("folder")).unwrap();
    symlink("folder", repo.0.join("folder-link")).unwrap();
    assert!(read(repo.cwd(), "folder-link/child", &stopped).is_err());
    for (path, group) in [
        ("../target", "untracked"),
        ("/etc/hosts", "untracked"),
        ("missing", "untracked"),
        ("target", "modified"),
        ("target", "staged"),
    ] {
        assert!(inspect(repo.cwd(), path, group, &stopped).is_err());
    }
    run(repo.cwd(), &["add", "--", "invalid-utf8"], &stopped).unwrap();
    assert!(
        inspect(repo.cwd(), "invalid-utf8", "staged", &stopped).is_err(),
        "invalid blob bytes must not become replacement characters in the preview"
    );
    stopped.store(true, Ordering::Release);
    assert!(inspect(repo.cwd(), "target", "untracked", &stopped).is_err());
}
