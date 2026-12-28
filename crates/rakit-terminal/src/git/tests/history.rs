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
            "rakit-history-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&repo.0).unwrap();
        for args in [
            vec!["init", "--quiet", "-b", "main"],
            vec!["config", "user.name", "Fixture"],
            vec!["config", "user.email", "fixture@example.invalid"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["config", "core.hooksPath", "/dev/null"],
        ] {
            repo.git(&args);
        }
        repo
    }
    fn cwd(&self) -> &str {
        self.0.to_str().unwrap()
    }
    fn git(&self, args: &[&str]) -> String {
        run(self.cwd(), args, &AtomicBool::new(false)).unwrap()
    }
    fn commit(&self, message: &str) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"]).trim().into()
    }
}
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn history_validates_hash_cursor_and_framed_metadata() {
    for hash in ["", "HEAD", "--all", &"f".repeat(39), &"g".repeat(40)] {
        assert!(!valid_hash(hash));
    }
    assert!(valid_hash(&"a".repeat(64)));
    assert!(page_request("", 0).is_ok());
    for (anchor, offset) in [
        ("", 50),
        ("HEAD", 0),
        (&"a".repeat(40), 1),
        (&"a".repeat(40), 1000),
    ] {
        assert!(page_request(anchor, offset).is_err());
    }
    assert!(parse_page("truncated", "").is_err());
    assert!(
        parse_page(
            &format!("{}\0\0author\0bad-time\0subject\0\0", "a".repeat(40)),
            ""
        )
        .is_err()
    );
    assert!(parse_files("M\0../outside\0").is_err());
    assert!(parse_files("R100\0old\0new\0").is_err());
    assert!(parse_files("A\0file\0M\0file\0").is_err());
    assert!(detail("control\u{1b}".into(), "").is_err());
}
#[test]
fn history_opens_large_changesets_with_a_bounded_file_list() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    for index in 0..553 {
        fs::write(repo.0.join(format!("file-{index:03}.txt")), "fixture\n").unwrap();
    }
    let hash = repo.commit("large changeset");
    let changeset = inspect(repo.cwd(), &hash, &stop).unwrap();
    assert_eq!(changeset.files.len(), 553);
    assert!(
        diff(repo.cwd(), &hash, "file-552.txt", &stop)
            .unwrap()
            .contains("+fixture")
    );

    let at_limit: String = (0..1_000)
        .map(|index| format!("M\0file-{index}\0"))
        .collect();
    assert_eq!(parse_files(&at_limit).unwrap().len(), 1_000);
    assert!(parse_files(&(at_limit + "M\0overflow\0")).is_err());
}

#[test]
fn root_history_detail_and_literal_diff_are_read_only_and_root_scoped() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    assert!(
        list(repo.cwd(), &Request::default(), &stop)
            .unwrap()
            .commits
            .is_empty()
    );
    fs::create_dir(repo.0.join("nested")).unwrap();
    let path = "nested/日本 $(touch MARKER)[x]:file.txt";
    fs::write(repo.0.join(path), "old\n").unwrap();
    fs::write(repo.0.join("z-root.txt"), "root file\n").unwrap();
    let root = repo.commit("root 日本\n\nmessage body");
    fs::write(repo.0.join(path), "new\n").unwrap();
    let latest = repo.commit("change");
    fs::write(repo.0.join(path), "unstaged\n").unwrap();
    let index = repo.git(&["ls-files", "--stage", "-z"]);
    let page = list(repo.cwd(), &Request::default(), &stop).unwrap();
    assert_eq!(page.commits.len(), 2);
    assert_eq!(page.anchor, latest);
    assert_eq!(page.commits[0].parents, vec![root.clone()]);
    assert!(page.commits[1].parents.is_empty());
    let initial = inspect(repo.cwd(), &root, &stop).unwrap();
    assert!(initial.message.contains("message body"));
    assert_eq!(initial.files[0].path, path);
    assert_eq!(initial.files[0].status, "A");
    repo.git(&["config", "diff.relative", "true"]);
    let nested = repo.0.join("nested");
    let nested_detail = inspect(nested.to_str().unwrap(), &root, &stop).unwrap();
    assert_eq!(nested_detail.files[0].path, path);
    assert_eq!(nested_detail.files.len(), 2);
    assert_eq!(nested_detail.files[1].path, "z-root.txt");
    assert!(
        diff(repo.0.join("nested").to_str().unwrap(), &root, path, &stop)
            .unwrap()
            .contains("+old")
    );
    assert!(
        diff(repo.cwd(), &latest, path, &stop)
            .unwrap()
            .contains("+new")
    );
    assert!(diff(repo.cwd(), &latest, "other", &stop).is_err());
    assert_eq!(repo.git(&["ls-files", "--stage", "-z"]), index);
    assert_eq!(fs::read_to_string(repo.0.join(path)).unwrap(), "unstaged\n");
    assert!(!repo.0.join("MARKER").exists());
    repo.git(&["checkout", "--quiet", "--detach", &latest]);
    assert_eq!(
        list(repo.cwd(), &Request::default(), &stop).unwrap().anchor,
        latest
    );
}
#[test]
fn pagination_stays_anchored_when_the_branch_moves() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    for i in 0..52 {
        repo.commit(&format!("commit {i}"));
    }
    repo.git(&["checkout", "--quiet", "-b", "side"]);
    repo.commit("side branch");
    repo.git(&["checkout", "--quiet", "main"]);
    let first = list(repo.cwd(), &Request::default(), &stop).unwrap();
    assert_eq!(first.commits.len(), 50);
    assert!(first.has_more);
    repo.commit("arrived later");
    repo.git(&["checkout", "--quiet", "side"]);
    repo.commit("side arrived later");
    repo.git(&["checkout", "--quiet", "main"]);
    let second = list(
        repo.cwd(),
        &Request {
            anchor: first.anchor.clone(),
            offset: 50,
            ..Request::default()
        },
        &stop,
    )
    .unwrap();
    assert_eq!(second.commits.len(), 3);
    assert!(!second.has_more);
    assert!(
        second
            .commits
            .iter()
            .all(|entry| !first.commits.iter().any(|old| old.hash == entry.hash))
    );
    assert!(
        second
            .commits
            .iter()
            .all(|entry| !entry.subject.contains("arrived later"))
    );
}
#[test]
fn merge_history_compares_only_the_first_parent() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    fs::write(repo.0.join("base"), "base\n").unwrap();
    repo.commit("base");
    repo.git(&["checkout", "--quiet", "-b", "side"]);
    fs::write(repo.0.join("side"), "side\n").unwrap();
    repo.commit("side");
    repo.git(&["checkout", "--quiet", "main"]);
    fs::write(repo.0.join("main"), "main\n").unwrap();
    repo.commit("main");
    repo.git(&["merge", "--quiet", "--no-ff", "-m", "merge", "side"]);
    let hash = repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    let detail = inspect(repo.cwd(), &hash, &stop).unwrap();
    assert_eq!(detail.files.len(), 1);
    assert_eq!(detail.files[0].path, "side");
    assert!(
        diff(repo.cwd(), &hash, "side", &stop)
            .unwrap()
            .contains("+side")
    );
}

#[test]
fn unborn_head_still_lists_existing_branches() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    repo.commit("base");
    repo.git(&["branch", "unborn/child"]);
    repo.git(&["symbolic-ref", "HEAD", "refs/heads/unborn"]);
    assert_eq!(
        list(repo.cwd(), &Request::default(), &stop)
            .unwrap()
            .commits
            .len(),
        1
    );
}

#[test]
fn one_search_matches_message_author_hash_and_file_name() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    fs::create_dir(repo.0.join("nested")).unwrap();
    fs::write(repo.0.join("nested/Widget.rs"), "root\n").unwrap();
    repo.git(&["config", "user.name", "Grace"]);
    let root = repo.commit("first");
    repo.git(&["config", "user.name", "Other"]);
    let head = repo.commit("mentions grace and more");
    let found = |search: &str| {
        let request = Request {
            field: SearchField::Any,
            search: search.into(),
            ..Request::default()
        };
        list(repo.cwd(), &request, &stop)
            .unwrap()
            .commits
            .into_iter()
            .map(|commit| commit.hash)
            .collect::<Vec<_>>()
    };
    let mut both = found("grace");
    both.sort();
    let mut expected = vec![root.clone(), head.clone()];
    expected.sort();
    assert_eq!(both, expected);
    assert_eq!(found("MENTIONS"), [head]);
    assert_eq!(found("widget"), std::slice::from_ref(&root));
    assert_eq!(found(&root[..8]), [root]);
    assert!(found("../nothing [x]").is_empty());
}

#[test]
fn search_filters_full_messages_authors_hashes_and_literal_root_paths() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    fs::create_dir(repo.0.join("nested")).unwrap();
    let path = "nested/literal [x] $(touch MARKER):日本.txt";
    fs::write(repo.0.join(path), "root\n").unwrap();
    repo.git(&["config", "user.name", "Author [literal]"]);
    let root = repo.commit("initial\n\nbody NEEDLE [x].*");
    repo.git(&["config", "user.name", "Different"]);
    let head = repo.commit("latest without match");
    let request = |field, search: &str| Request {
        field,
        search: search.into(),
        ..Request::default()
    };
    let body = list(
        repo.cwd(),
        &request(SearchField::Message, "needle [x].*"),
        &stop,
    )
    .unwrap();
    assert_eq!(body.commits.len(), 1);
    assert_eq!(body.commits[0].hash, root);
    assert_eq!(body.anchor, head);
    assert_eq!(
        list(
            repo.cwd(),
            &request(SearchField::Author, "author [literal]"),
            &stop
        )
        .unwrap()
        .commits[0]
            .hash,
        root
    );
    assert!(
        list(repo.cwd(), &request(SearchField::Author, "Author.*"), &stop)
            .unwrap()
            .commits
            .is_empty()
    );
    assert_eq!(
        list(repo.cwd(), &request(SearchField::Path, path), &stop)
            .unwrap()
            .commits[0]
            .hash,
        root
    );
    assert_eq!(
        list(
            repo.0.join("nested").to_str().unwrap(),
            &request(SearchField::Path, path),
            &stop
        )
        .unwrap()
        .commits[0]
            .hash,
        root
    );
    assert!(
        list(
            repo.cwd(),
            &request(SearchField::Path, "nested/literal *.txt"),
            &stop
        )
        .unwrap()
        .commits
        .is_empty()
    );
    assert_eq!(
        list(repo.cwd(), &request(SearchField::Hash, &root[..8]), &stop)
            .unwrap()
            .commits[0]
            .hash,
        root
    );
    repo.git(&["checkout", "--quiet", "-b", "other"]);
    let foreign = repo.commit("other branch");
    repo.git(&["checkout", "--quiet", "main"]);
    assert_eq!(
        list(repo.cwd(), &request(SearchField::Hash, &foreign), &stop)
            .unwrap()
            .commits[0]
            .hash,
        foreign
    );
    for (field, search) in [
        (SearchField::Hash, "HEAD"),
        (SearchField::Hash, "abc"),
        (SearchField::Path, "../outside"),
        (SearchField::Message, "bad\nquery"),
        (SearchField::Message, &"界".repeat(43)),
    ] {
        assert!(request(field, search).validate().is_err());
    }
    assert!(!repo.0.join("MARKER").exists());
}
#[test]
fn filtered_pagination_counts_matches_and_keeps_the_reference_snapshot() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    for i in 0..53 {
        repo.commit(&format!("MATCH {i}"));
    }
    let head = repo.commit("no keyword here");
    let request = Request {
        search: "match".into(),
        ..Request::default()
    };
    let first = list(repo.cwd(), &request, &stop).unwrap();
    assert_eq!(first.commits.len(), 50);
    assert!(first.has_more);
    assert_eq!(first.anchor, head);
    let oldest = list(
        repo.cwd(),
        &Request {
            search: "MATCH 0".into(),
            ..Request::default()
        },
        &stop,
    )
    .unwrap();
    assert_eq!(oldest.commits.len(), 1);
    assert!(
        !list(repo.cwd(), &Request::default(), &stop)
            .unwrap()
            .commits
            .iter()
            .any(|entry| entry.hash == oldest.commits[0].hash)
    );
    repo.commit("MATCH arrived later");
    let second = list(
        repo.cwd(),
        &Request {
            anchor: first.anchor,
            offset: 50,
            ..request
        },
        &stop,
    )
    .unwrap();
    assert_eq!(second.commits.len(), 3);
    assert!(!second.has_more);
    assert!(
        second
            .commits
            .iter()
            .all(|entry| !first.commits.iter().any(|old| old.hash == entry.hash))
    );
}

#[test]
fn history_refs_include_head_branches_tags_and_remote_refs_only_when_present() {
    let repo = Repo::new();
    let old = repo.commit("old");
    let head = repo.commit("latest");
    repo.git(&["tag", "v1.0.5"]);
    repo.git(&["tag", "-a", "annotated", "-m", "tag message"]);
    repo.git(&["branch", "feature,comma"]);
    repo.git(&["update-ref", "refs/remotes/origin/main", &head]);
    repo.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ]);
    let page = list(repo.cwd(), &Request::default(), &AtomicBool::new(false)).unwrap();
    let refs: Vec<_> = page.commits[0]
        .refs
        .iter()
        .map(|reference| (reference.kind.as_str(), reference.name.as_str()))
        .collect();
    for reference in [
        ("head", "HEAD"),
        ("branch", "main"),
        ("branch", "feature,comma"),
        ("tag", "v1.0.5"),
        ("tag", "annotated"),
        ("remote", "origin/main"),
        ("remote", "origin/HEAD"),
    ] {
        assert!(refs.contains(&reference), "{refs:?} missing {reference:?}");
    }
    assert_eq!(page.commits[1].hash, old);
    assert!(page.commits[1].refs.is_empty());
    repo.git(&["checkout", "--detach", "--quiet", &old]);
    let detached = list(repo.cwd(), &Request::default(), &AtomicBool::new(false)).unwrap();
    let detached_head = detached
        .commits
        .iter()
        .find(|commit| commit.hash == old)
        .unwrap();
    assert_eq!(detached_head.refs[0].kind, "head");
    assert_eq!(detached_head.refs[0].name, "HEAD");
}

#[test]
fn history_refs_reject_unsupported_control_and_excessive_metadata() {
    for text in [
        "refs/heads/",
        "refs/unknown/x",
        "refs/heads/a\n",
        &"a".repeat(8193),
        &vec!["refs/heads/a"; 65].join(", "),
    ] {
        assert!(parse_refs(text).is_err());
    }
    assert!(parse_refs("").unwrap().is_empty());
    assert_eq!(parse_refs("HEAD -> refs/heads/main").unwrap().len(), 2);
}

#[test]
fn all_reference_tips_include_unmerged_local_remote_tag_and_detached_commits() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let base = repo.commit("base");
    repo.git(&["checkout", "--quiet", "-b", "side"]);
    let side = repo.commit("branch-only needle");
    repo.git(&["checkout", "--quiet", "--detach", &base]);
    let remote = repo.commit("remote-only needle");
    repo.git(&["update-ref", "refs/remotes/origin/other", &remote]);
    repo.git(&["checkout", "--quiet", "--detach", &base]);
    let tag = repo.commit("tag-only needle");
    repo.git(&["tag", "-a", "archived", "-m", "annotated"]);
    repo.git(&["checkout", "--quiet", "--detach", &base]);
    let detached = repo.commit("detached needle");
    let page = list(repo.cwd(), &Request::default(), &stop).unwrap();
    assert_eq!(page.commits.len(), 5);
    for hash in [&base, &side, &remote, &tag, &detached] {
        assert!(page.commits.iter().any(|commit| &commit.hash == hash));
    }
    let filtered = list(
        repo.cwd(),
        &Request {
            search: "needle".into(),
            ..Request::default()
        },
        &stop,
    )
    .unwrap();
    assert_eq!(filtered.commits.len(), 4);
    assert_eq!(filtered.anchor, page.anchor);
    for hash in [&side, &remote, &tag] {
        assert_eq!(
            list(
                repo.cwd(),
                &Request {
                    search: hash[..8].into(),
                    field: SearchField::Hash,
                    ..Request::default()
                },
                &stop
            )
            .unwrap()
            .commits[0]
                .hash,
            *hash
        );
    }
    assert!(roots(&page.anchor).unwrap().len() >= 4);
    assert!(snapshot("HEAD\n").is_err());
    assert!(roots(&vec![base.as_str(); 257].join(",")).is_err());
    assert!(roots(&format!("{base},--all")).is_err());
}

#[test]
fn selected_branch_tip_filters_history_search_and_stays_anchored() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    let base = repo.commit("base");
    repo.git(&["checkout", "--quiet", "-b", "side"]);
    let side = repo.commit("needle side");
    repo.git(&["checkout", "--quiet", "main"]);
    let main = repo.commit("needle main");
    repo.git(&["update-ref", "refs/remotes/origin/side", &side]);
    let index = repo.git(&["ls-files", "--stage", "-z"]);
    let branches =
        crate::git::branches::list(crate::git::Repository::Local(repo.cwd()), &stop).unwrap();
    assert_eq!(branches.len(), 3);
    assert!(
        branches
            .iter()
            .any(|branch| branch.name == "main" && branch.current && branch.hash == main)
    );
    assert!(
        branches
            .iter()
            .any(|branch| branch.name == "origin/side" && branch.remote && branch.hash == side)
    );
    let request = Request {
        tip: side.clone(),
        ..Request::default()
    };
    let page = list(repo.cwd(), &request, &stop).unwrap();
    assert_eq!(page.anchor, side);
    assert_eq!(page.commits.len(), 2);
    assert_eq!(page.commits[0].hash, side);
    assert_eq!(page.commits[1].hash, base);
    let filtered = list(
        repo.cwd(),
        &Request {
            search: "needle".into(),
            ..request
        },
        &stop,
    )
    .unwrap();
    assert_eq!(filtered.commits.len(), 1);
    assert_eq!(filtered.commits[0].hash, side);
    assert!(
        list(
            repo.cwd(),
            &Request {
                tip: side.clone(),
                search: main[..8].into(),
                field: SearchField::Hash,
                ..Request::default()
            },
            &stop
        )
        .unwrap()
        .commits
        .is_empty()
    );
    repo.git(&["checkout", "--quiet", "side"]);
    repo.commit("new side tip");
    assert_eq!(
        list(
            repo.cwd(),
            &Request {
                tip: side.clone(),
                anchor: side.clone(),
                ..Request::default()
            },
            &stop
        )
        .unwrap()
        .commits[0]
            .hash,
        side
    );
    assert!(
        Request {
            tip: "HEAD".into(),
            ..Request::default()
        }
        .validate()
        .is_err()
    );
    assert!(
        Request {
            tip: side,
            anchor: main,
            ..Request::default()
        }
        .validate()
        .is_err()
    );
    assert_eq!(repo.git(&["ls-files", "--stage", "-z"]), index);
}

#[test]
fn stash_view_reads_tracked_and_untracked_without_mutation() {
    let repo = Repo::new();
    let stop = AtomicBool::new(false);
    fs::write(repo.0.join("tracked.txt"), "before\n").unwrap();
    repo.commit("base");
    assert!(
        crate::git::stashes::list(
            crate::git::Repository::Local(repo.cwd()),
            &Request::default(),
            &stop
        )
        .unwrap()
        .commits
        .is_empty()
    );
    fs::write(repo.0.join("tracked.txt"), "after\n").unwrap();
    fs::write(repo.0.join("untracked.txt"), "private new file\n").unwrap();
    repo.git(&["stash", "push", "-u", "-m", "literal stash <b>"]);
    let page = crate::git::stashes::list(
        crate::git::Repository::Local(repo.cwd()),
        &Request::default(),
        &stop,
    )
    .unwrap();
    assert_eq!(page.commits.len(), 1);
    let hash = &page.commits[0].hash;
    assert!(page.commits[0].subject.contains("literal stash <b>"));
    let before = repo.git(&["status", "--porcelain"]);
    let files = parse_files(
        &crate::git::stashes::files(crate::git::Repository::Local(repo.cwd()), hash, &stop)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(files.len(), 2);
    assert!(
        crate::git::stashes::diff(
            crate::git::Repository::Local(repo.cwd()),
            hash,
            "tracked.txt",
            &stop
        )
        .unwrap()
        .contains("+after")
    );
    assert!(
        crate::git::stashes::diff(
            crate::git::Repository::Local(repo.cwd()),
            hash,
            "untracked.txt",
            &stop
        )
        .unwrap()
        .contains("+private new file")
    );
    assert!(
        crate::git::stashes::diff(
            crate::git::Repository::Local(repo.cwd()),
            hash,
            "outside.txt",
            &stop
        )
        .is_err()
    );
    assert_eq!(repo.git(&["status", "--porcelain"]), before);
    assert_eq!(repo.git(&["rev-parse", "refs/stash"]).trim(), hash);
    assert!(crate::git::stashes::page("broken", &Request::default()).is_err());
    assert!(
        crate::git::stashes::list(
            crate::git::Repository::Local(repo.cwd()),
            &Request {
                anchor: "a".repeat(40),
                ..Request::default()
            },
            &stop
        )
        .is_err()
    );
}

#[test]
fn hash_search_uses_object_prefixes_even_when_a_hex_named_branch_shadows_them() {
    let repo = Repo::new();
    let root = repo.commit("root");
    let latest = repo.commit("latest");
    repo.git(&["branch", &latest[..8], &root]);
    let query = Request {
        search: latest[..8].to_ascii_uppercase(),
        field: SearchField::Hash,
        ..Request::default()
    };
    let page = list(repo.cwd(), &query, &AtomicBool::new(false)).unwrap();
    assert_eq!(page.commits.len(), 1);
    assert_eq!(page.commits[0].hash, latest);
}

// The port takes a local or remote `Repository`; the legacy cases are local.
use crate::git::Repository;

fn list(
    cwd: &str,
    request: &Request,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<Page, String> {
    super::list(Repository::Local(cwd), request, stop)
}
fn inspect(cwd: &str, hash: &str, stop: &std::sync::atomic::AtomicBool) -> Result<Detail, String> {
    super::inspect(Repository::Local(cwd), hash, stop)
}
fn diff(
    cwd: &str,
    hash: &str,
    path: &str,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<String, String> {
    super::diff(Repository::Local(cwd), hash, path, stop)
}
