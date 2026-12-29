use super::*;
use crate::git::conflict_text::{Choice, Status};
use std::os::unix::fs::PermissionsExt;

struct Repo(tempfile::TempDir);

impl Repo {
    fn new() -> Self {
        let repo = Self(tempfile::tempdir().unwrap());
        repo.git(&["init", "-q"]);
        repo.git(&["symbolic-ref", "HEAD", "refs/heads/main"]);
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@example.invalid"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "/dev/null"),
            ("core.autocrlf", "false"),
            ("merge.conflictStyle", "merge"),
        ] {
            repo.git(&["config", key, value]);
        }
        repo
    }

    fn cwd(&self) -> &str {
        self.0.path().to_str().unwrap()
    }

    /// Runs Git, which may fail where a conflict is expected.
    fn run(&self, args: &[&str]) -> (bool, String) {
        let output = crate::git::command(self.cwd())
            .args(args)
            .env("GIT_EDITOR", "true")
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    }

    fn git(&self, args: &[&str]) -> String {
        let (ok, output) = self.run(args);
        assert!(ok, "git {args:?}");
        output
    }

    fn write(&self, path: &str, bytes: impl AsRef<[u8]>) {
        std::fs::write(self.0.path().join(path), bytes).unwrap();
    }

    fn read(&self, path: &str) -> Vec<u8> {
        std::fs::read(self.0.path().join(path)).unwrap()
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
    }

    /// `main` and `topic` both change what `base` committed. `None` deletes.
    fn diverged(
        path: &str,
        base: Option<&[u8]>,
        ours: Option<&[u8]>,
        theirs: Option<&[u8]>,
    ) -> Self {
        let repo = Self::new();
        repo.write("keep", "keep\n");
        if let Some(base) = base {
            repo.write(path, base);
        }
        repo.commit("base");
        for (branch, content, message) in [("topic", theirs, "theirs"), ("main", ours, "ours")] {
            if branch == "topic" {
                repo.git(&["checkout", "-qb", "topic"]);
            } else {
                repo.git(&["checkout", "-q", "main"]);
            }
            match content {
                Some(content) => repo.write(path, content),
                None => std::fs::remove_file(repo.0.path().join(path)).unwrap(),
            }
            repo.commit(message);
        }
        repo
    }

    fn merged(path: &str, base: Option<&[u8]>, ours: Option<&[u8]>, theirs: Option<&[u8]>) -> Self {
        let repo = Self::diverged(path, base, ours, theirs);
        assert!(!repo.run(&["merge", "topic"]).0);
        repo
    }

    fn load(&self, path: &str) -> Conflict {
        load(self.cwd(), path, &stop()).unwrap()
    }

    fn unmerged(&self) -> String {
        self.git(&["ls-files", "-u"])
    }
}

fn stop() -> AtomicBool {
    AtomicBool::new(false)
}

fn resolve(conflict: &mut Conflict, choices: &[Choice]) -> String {
    for (index, choice) in choices.iter().enumerate() {
        let new = conflict.result.regions[index].block.replacement(*choice);
        conflict.result.replace(index, &new).unwrap();
    }
    conflict.result.text.clone()
}

const BASE: &[u8] = b"one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
const OURS: &[u8] = b"ONE ours\ntwo\nthree\nfour\nfive\nsix\nSEVEN ours\n";
const THEIRS: &[u8] = b"ONE theirs\ntwo\nthree\nfour\nfive\nsix\nSEVEN theirs\n";

#[test]
fn resolves_several_merge_conflicts_and_keeps_the_mode() {
    let repo = Repo::merged("a file.txt", Some(BASE), Some(OURS), Some(THEIRS));
    std::fs::set_permissions(
        repo.0.path().join("a file.txt"),
        std::fs::Permissions::from_mode(0o751),
    )
    .unwrap();
    let head = repo.git(&["rev-parse", "HEAD"]);
    let mut conflict = repo.load("a file.txt");
    assert_eq!(conflict.kind, Kind::BothModified);
    assert_eq!(conflict.form, Form::Text);
    assert_eq!(conflict.sides.operation, Operation::Merge);
    assert_eq!(conflict.sides.current, "main");
    assert_eq!(conflict.sides.incoming, "topic");
    assert!(!conflict.edited && conflict.rebuilt.is_none());
    assert_eq!(conflict.result.regions.len(), 2);
    assert_eq!(conflict.result.regions[0].block.ours, "ONE ours\n");
    assert_eq!(
        conflict.result.regions[0].block.base.as_deref(),
        Some("one\n")
    );
    let diff = compare(&conflict, &stop()).unwrap();
    assert!(diff.contains("-SEVEN ours\n+SEVEN theirs\n"), "{diff}");
    let text = resolve(&mut conflict, &[Choice::Ours, Choice::Both]);
    assert_eq!(
        conflict.result.status(1),
        Some(Status::Resolved(Choice::Both))
    );
    save(&mut conflict, &text, &stop()).unwrap();
    assert!(!repo.unmerged().is_empty(), "saving does not stage");
    stage(&conflict, &stop()).unwrap();
    assert!(repo.unmerged().is_empty());
    assert_eq!(
        repo.read("a file.txt"),
        b"ONE ours\ntwo\nthree\nfour\nfive\nsix\nSEVEN ours\nSEVEN theirs\n"
    );
    let mode = std::fs::metadata(repo.0.path().join("a file.txt"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o751);
    // Nothing was committed and the merge is still the user's to finish.
    assert_eq!(repo.git(&["rev-parse", "HEAD"]), head);
    assert!(repo.run(&["rev-parse", "--verify", "-q", "MERGE_HEAD"]).0);
    let left: Vec<_> = std::fs::read_dir(repo.0.path())
        .unwrap()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with(".rakit"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn keeps_crlf_unicode_and_a_missing_final_newline() {
    let repo = Repo::merged(
        "catatan-é-日本.txt",
        Some("awal\r\nsama\r\nx\r\nx\r\nx\r\nx\r\nakhir".as_bytes()),
        Some("kopi ☕\r\nsama\r\nx\r\nx\r\nx\r\nx\r\nakhir ours".as_bytes()),
        Some("teh 🍵\r\nsama\r\nx\r\nx\r\nx\r\nx\r\nakhir theirs".as_bytes()),
    );
    let mut conflict = repo.load("catatan-é-日本.txt");
    assert!(!conflict.edited);
    assert_eq!(conflict.result.regions.len(), 2);
    assert_eq!(conflict.result.regions[1].block.ours, "akhir ours");
    let text = resolve(&mut conflict, &[Choice::Theirs, Choice::Both]);
    // A line typed in the editor arrives with a bare newline.
    let text = text.replace("sama\r\n", "sama\r\nbaru\n");
    save(&mut conflict, &text, &stop()).unwrap();
    assert_eq!(
        repo.read("catatan-é-日本.txt"),
        "teh 🍵\r\nsama\r\nbaru\r\nx\r\nx\r\nx\r\nx\r\nakhir ours\r\nakhir theirs".as_bytes()
    );
}

#[test]
fn marker_lines_in_the_content_do_not_split_a_conflict() {
    let repo = Repo::merged(
        "doc.md",
        Some(b"Title\n=======\nbase\n"),
        Some(b"Title\n=======\n<<<<<<< not a marker here\n=======\n"),
        Some(b"Title\n=======\n>>>>>>> theirs text\n"),
    );
    let conflict = repo.load("doc.md");
    let regions = &conflict
        .rebuilt
        .as_ref()
        .unwrap_or(&conflict.result)
        .regions;
    assert_eq!(regions.len(), 1);
    assert_eq!(
        regions[0].block.ours,
        "<<<<<<< not a marker here\n=======\n"
    );
    assert_eq!(regions[0].block.theirs, ">>>>>>> theirs text\n");
}

#[test]
fn shows_hand_edits_and_offers_the_generated_merge() {
    let repo = Repo::merged("f", Some(BASE), Some(OURS), Some(THEIRS));
    let mine = "mine\ntwo\nthree\nfour\nfive\nsix\n<<<<<<< HEAD\nSEVEN ours\n=======\nSEVEN theirs\n>>>>>>> topic\n";
    repo.write("f", mine);
    let conflict = repo.load("f");
    assert!(conflict.edited);
    assert_eq!(conflict.result.text, mine);
    assert_eq!(conflict.result.regions.len(), 1);
    assert_eq!(conflict.rebuilt.as_ref().unwrap().regions.len(), 2);
    assert!(conflict.working_is_unique());
    assert_eq!(repo.read("f"), mine.as_bytes());
}

#[test]
fn refuses_to_write_after_outside_changes() {
    let repo = Repo::merged("f", Some(BASE), Some(OURS), Some(THEIRS));
    let mut conflict = repo.load("f");
    repo.write("f", "edited elsewhere\n");
    assert_eq!(save(&mut conflict, "mine\n", &stop()).unwrap_err(), STALE);
    assert_eq!(stage(&conflict, &stop()).unwrap_err(), STALE);
    assert_eq!(
        take(&mut conflict, Pick::Current, &stop()).unwrap_err(),
        STALE
    );
    assert_eq!(repo.read("f"), b"edited elsewhere\n");

    // A permission change, a moved HEAD and a changed index all count.
    let mut conflict = repo.load("f");
    std::fs::set_permissions(
        repo.0.path().join("f"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert_eq!(save(&mut conflict, "mine\n", &stop()).unwrap_err(), STALE);
    let mut conflict = repo.load("f");
    repo.git(&["update-ref", "HEAD", "HEAD~1"]);
    assert_eq!(save(&mut conflict, "mine\n", &stop()).unwrap_err(), STALE);
    let mut conflict = repo.load("f");
    repo.git(&["add", "f"]);
    assert_eq!(save(&mut conflict, "mine\n", &stop()).unwrap_err(), STALE);
    assert_eq!(repo.read("f"), b"edited elsewhere\n");
    assert!(load(repo.cwd(), "f", &stop()).is_err());
}

#[test]
fn never_writes_through_a_link() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("f"), "outside\n").unwrap();
    let repo = Repo::new();
    std::fs::create_dir(repo.0.path().join("dir")).unwrap();
    repo.write("dir/f", BASE);
    repo.commit("base");
    repo.git(&["checkout", "-qb", "topic"]);
    repo.write("dir/f", THEIRS);
    repo.commit("theirs");
    repo.git(&["checkout", "-q", "main"]);
    repo.write("dir/f", OURS);
    repo.commit("ours");
    assert!(!repo.run(&["merge", "topic"]).0);

    let mut conflict = repo.load("dir/f");
    std::fs::rename(repo.0.path().join("dir"), repo.0.path().join("moved")).unwrap();
    std::os::unix::fs::symlink(outside.path(), repo.0.path().join("dir")).unwrap();
    assert!(save(&mut conflict, "mine\n", &stop()).is_err());
    assert!(take(&mut conflict, Pick::Incoming, &stop()).is_err());
    let conflict = repo.load("dir/f");
    assert_eq!(conflict.form, Form::Unsupported(Why::NotAFile));
    assert!(conflict.picks().is_empty());
    assert_eq!(
        std::fs::read(outside.path().join("f")).unwrap(),
        b"outside\n"
    );

    // The file itself replaced by a link.
    std::fs::remove_file(repo.0.path().join("dir")).unwrap();
    std::fs::rename(repo.0.path().join("moved"), repo.0.path().join("dir")).unwrap();
    std::fs::remove_file(repo.0.path().join("dir/f")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("f"), repo.0.path().join("dir/f")).unwrap();
    let mut conflict = repo.load("dir/f");
    assert_eq!(conflict.form, Form::Unsupported(Why::NotAFile));
    assert!(save(&mut conflict, "mine\n", &stop()).is_err());
    assert_eq!(
        std::fs::read(outside.path().join("f")).unwrap(),
        b"outside\n"
    );
}

#[test]
fn a_binary_conflict_takes_a_whole_version() {
    let repo = Repo::merged(
        "image.bin",
        Some(b"\0base\xff"),
        Some(b"\0ours\xfe"),
        Some(b"\0theirs\xfd"),
    );
    let mut conflict = repo.load("image.bin");
    assert_eq!(conflict.form, Form::Choose);
    assert_eq!(conflict.versions[1], Version::Binary);
    assert_eq!(
        conflict.picks(),
        [Pick::Working, Pick::Current, Pick::Incoming]
    );
    assert!(save(&mut conflict, "text", &stop()).is_err());
    // The file is still Current's, so replacing it loses nothing.
    assert!(!conflict.working_is_unique());
    repo.write("image.bin", b"\0mine");
    assert!(repo.load("image.bin").working_is_unique());
    repo.write("image.bin", b"\0ours\xfe");
    let mut conflict = repo.load("image.bin");
    take(&mut conflict, Pick::Incoming, &stop()).unwrap();
    assert_eq!(repo.read("image.bin"), b"\0theirs\xfd");
    assert!(repo.unmerged().is_empty());
}

#[test]
fn modify_delete_keeps_or_deletes_the_file() {
    // Deleted by incoming: keeping the current file.
    let repo = Repo::merged("f", Some(b"base\n"), Some(b"changed\n"), None);
    let mut conflict = repo.load("f");
    assert_eq!(conflict.kind, Kind::DeletedByIncoming);
    assert_eq!(conflict.form, Form::Choose);
    assert_eq!(
        conflict.picks(),
        [Pick::Working, Pick::Current, Pick::Delete]
    );
    assert!(take(&mut conflict, Pick::Incoming, &stop()).is_err());
    take(&mut conflict, Pick::Current, &stop()).unwrap();
    assert_eq!(repo.read("f"), b"changed\n");
    assert!(repo.unmerged().is_empty());

    // Deleted by current: taking the deletion.
    let repo = Repo::merged("f", Some(b"base\n"), None, Some(b"changed\n"));
    let mut conflict = repo.load("f");
    assert_eq!(conflict.kind, Kind::DeletedByCurrent);
    take(&mut conflict, Pick::Delete, &stop()).unwrap();
    assert!(!repo.0.path().join("f").exists());
    assert!(repo.unmerged().is_empty());

    // Deleted by current, the file also gone from disk, then restored from incoming.
    let repo = Repo::merged("f", Some(b"base\n"), None, Some(b"changed\n"));
    std::fs::remove_file(repo.0.path().join("f")).unwrap();
    let mut conflict = repo.load("f");
    assert_eq!(conflict.picks(), [Pick::Incoming, Pick::Delete]);
    take(&mut conflict, Pick::Incoming, &stop()).unwrap();
    assert_eq!(repo.read("f"), b"changed\n");
    assert!(repo.unmerged().is_empty());
}

#[test]
fn add_add_has_no_base() {
    let repo = Repo::merged("new", None, Some(b"ours\n"), Some(b"theirs\n"));
    let mut conflict = repo.load("new");
    assert_eq!(conflict.kind, Kind::BothAdded);
    assert_eq!(conflict.versions[0], Version::Missing);
    assert_eq!(conflict.form, Form::Text);
    let text = resolve(&mut conflict, &[Choice::Reversed]);
    save(&mut conflict, &text, &stop()).unwrap();
    stage(&conflict, &stop()).unwrap();
    assert_eq!(repo.read("new"), b"theirs\nours\n");
}

#[test]
fn names_the_sides_of_rebase_cherry_pick_and_revert() {
    // During a rebase "current" is the new base and "incoming" the replayed commit.
    let repo = Repo::diverged("f", Some(b"base\n"), Some(b"main\n"), Some(b"topic\n"));
    repo.git(&["checkout", "-q", "topic"]);
    assert!(!repo.run(&["rebase", "main"]).0);
    let mut conflict = repo.load("f");
    assert_eq!(conflict.sides.operation, Operation::Rebase);
    assert_eq!(conflict.sides.current, "main");
    assert!(
        conflict.sides.incoming.ends_with("theirs (topic)"),
        "{:?}",
        conflict.sides
    );
    assert_eq!(conflict.result.regions[0].block.ours, "main\n");
    assert_eq!(conflict.result.regions[0].block.theirs, "topic\n");
    let text = resolve(&mut conflict, &[Choice::Theirs]);
    save(&mut conflict, &text, &stop()).unwrap();
    stage(&conflict, &stop()).unwrap();
    // The rebase is not continued.
    assert!(repo.0.path().join(".git/rebase-merge").exists());

    let repo = Repo::diverged("f", Some(b"base\n"), Some(b"main\n"), Some(b"topic\n"));
    assert!(!repo.run(&["cherry-pick", "topic"]).0);
    let conflict = repo.load("f");
    assert_eq!(conflict.sides.operation, Operation::CherryPick);
    assert_eq!(conflict.sides.current, "main");
    assert!(conflict.sides.incoming.ends_with("theirs"));

    let repo = Repo::new();
    for text in ["one\n", "two\n", "three\n"] {
        repo.write("f", text);
        repo.commit(text.trim());
    }
    assert!(!repo.run(&["revert", "--no-edit", "HEAD~1"]).0);
    let conflict = repo.load("f");
    assert_eq!(conflict.sides.operation, Operation::Revert);
    assert!(conflict.sides.incoming.ends_with("two"));
    assert_eq!(conflict.result.regions[0].block.theirs, "one\n");

    let repo = Repo::new();
    repo.write("f", "base\n");
    repo.commit("base");
    repo.write("f", "stashed\n");
    repo.git(&["stash"]);
    repo.write("f", "committed\n");
    repo.commit("committed");
    assert!(!repo.run(&["stash", "pop"]).0);
    assert_eq!(repo.load("f").sides.operation, Operation::Other);
}

#[test]
fn does_not_run_a_merge_driver() {
    let repo = Repo::diverged("f", Some(BASE), Some(OURS), Some(THEIRS));
    let marker = repo.0.path().join("driver-ran");
    repo.write(".git/info/attributes", "f merge=custom\n");
    assert!(!repo.run(&["merge", "topic"]).0);
    repo.git(&[
        "config",
        "merge.custom.driver",
        &format!("touch {}", marker.display()),
    ]);
    let mut conflict = repo.load("f");
    assert!(conflict.driver);
    let text = resolve(&mut conflict, &[Choice::Ours, Choice::Ours]);
    save(&mut conflict, &text, &stop()).unwrap();
    stage(&conflict, &stop()).unwrap();
    assert!(!marker.exists());
}

#[test]
fn large_files_are_chosen_whole() {
    let big = |line: &str| format!("{line}\n").repeat(TEXT_LIMIT / line.len() + 2);
    let repo = Repo::merged(
        "big",
        Some(big("base").as_bytes()),
        Some(big("ours").as_bytes()),
        Some(big("them").as_bytes()),
    );
    let mut conflict = repo.load("big");
    assert_eq!(conflict.form, Form::Choose);
    assert_eq!(conflict.versions[1], Version::TooLarge);
    take(&mut conflict, Pick::Current, &stop()).unwrap();
    assert_eq!(repo.read("big"), big("ours").as_bytes());
}
