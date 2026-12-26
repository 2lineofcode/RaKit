use super::*;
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
            "rakit-branch-action-{}-{}",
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

fn action(repo: &Repo, kind: &str, branch: &str, name: &str) -> Result<(), String> {
    let stopped = AtomicBool::new(false);
    let reference = format!("refs/heads/{branch}");
    let hash = run(repo.cwd(), &["rev-parse", &reference], &stopped)?;
    apply(
        repo.cwd(),
        &Request {
            target_reference: String::new(),
            target_hash: String::new(),
            checkout: false,
            force: false,
            action: kind.into(),
            reference,
            hash: hash.trim().into(),
            name: name.into(),
        },
        &stopped,
    )
}
fn seed(repo: &Repo) {
    let stopped = AtomicBool::new(false);
    run(repo.cwd(), &["checkout", "-b", "main"], &stopped).unwrap();
    run(
        repo.cwd(),
        &["commit", "--allow-empty", "-m", "initial"],
        &stopped,
    )
    .unwrap();
}
#[test]
fn rename_delete_and_validation_preserve_current_and_unmerged_work() {
    let repo = Repo::new();
    seed(&repo);
    let stopped = AtomicBool::new(false);
    run(repo.cwd(), &["branch", "topic"], &stopped).unwrap();
    assert!(action(&repo, "rename", "topic", "--bad").is_err());
    assert!(action(&repo, "rename", "topic", "../bad").is_err());
    assert!(action(&repo, "rename", "topic", "main").is_err());
    action(&repo, "rename", "topic", "renamed").unwrap();
    assert!(action(&repo, "delete", "main", "").is_err());
    action(&repo, "delete", "renamed", "").unwrap();
    action(&repo, "rename", "main", "renamed-current").unwrap();
    assert!(
        branches::list(crate::git::Repository::Local(repo.cwd()), &stopped)
            .unwrap()
            .iter()
            .any(|branch| branch.current && branch.name == "renamed-current")
    );
    action(&repo, "rename", "renamed-current", "main").unwrap();
    run(repo.cwd(), &["checkout", "-b", "unmerged"], &stopped).unwrap();
    run(
        repo.cwd(),
        &["commit", "--allow-empty", "-m", "unmerged"],
        &stopped,
    )
    .unwrap();
    run(repo.cwd(), &["checkout", "main"], &stopped).unwrap();
    assert!(action(&repo, "delete", "unmerged", "").is_err());
    assert!(action(&repo, "pull", "unmerged", "").is_err());
    assert!(action(&repo, "push", "main", "").is_err());
    assert!(
        apply(
            repo.cwd(),
            &Request {
                target_reference: String::new(),
                target_hash: String::new(),
                checkout: false,
                force: false,
                action: "delete".into(),
                reference: "refs/heads/unmerged".into(),
                hash: "a".repeat(40),
                name: String::new()
            },
            &stopped
        )
        .is_err()
    );
    assert_eq!(
        branches::list(crate::git::Repository::Local(repo.cwd()), &stopped)
            .unwrap()
            .len(),
        2
    );
}
#[test]
fn push_and_pull_use_selected_upstream_without_force_or_autostash() {
    let repo = Repo::new();
    seed(&repo);
    let upstream = Repo::new();
    let stopped = AtomicBool::new(false);
    run(upstream.cwd(), &["config", "core.bare", "true"], &stopped).unwrap();
    run(
        repo.cwd(),
        &["remote", "add", "origin", upstream.cwd()],
        &stopped,
    )
    .unwrap();
    run(repo.cwd(), &["push", "-u", "origin", "main"], &stopped).unwrap();
    run(
        repo.cwd(),
        &["commit", "--allow-empty", "-m", "next"],
        &stopped,
    )
    .unwrap();
    run(
        repo.cwd(),
        &["config", "remote.origin.mirror", "true"],
        &stopped,
    )
    .unwrap();
    run(repo.cwd(), &["branch", "not-pushed"], &stopped).unwrap();
    assert!(
        action(&repo, "push", "main", "").is_err(),
        "mirror configuration cannot push all refs"
    );
    run(
        repo.cwd(),
        &["config", "remote.origin.mirror", "false"],
        &stopped,
    )
    .unwrap();
    action(&repo, "push", "main", "").unwrap();
    assert!(
        run(
            upstream.cwd(),
            &["rev-parse", "--verify", "refs/heads/not-pushed"],
            &stopped
        )
        .is_err()
    );
    let tip = run(repo.cwd(), &["rev-parse", "HEAD"], &stopped).unwrap();
    assert_eq!(
        tip,
        run(upstream.cwd(), &["rev-parse", "main"], &stopped).unwrap()
    );
    run(repo.cwd(), &["reset", "--hard", "HEAD~1"], &stopped).unwrap();
    assert!(
        action(&repo, "push", "main", "").is_err(),
        "non-fast-forward push is rejected"
    );
    fs::write(repo.0.join("draft"), "keep me").unwrap();
    assert!(action(&repo, "pull", "main", "").is_err());
    assert_eq!(fs::read_to_string(repo.0.join("draft")).unwrap(), "keep me");
    fs::remove_file(repo.0.join("draft")).unwrap();
    action(&repo, "pull", "main", "").unwrap();
    assert_eq!(
        tip,
        run(repo.cwd(), &["rev-parse", "HEAD"], &stopped).unwrap()
    );
}

#[test]
fn reports_linked_worktree_and_bounds_remote_payloads() {
    let repo = Repo::new();
    seed(&repo);
    let stopped = AtomicBool::new(false);
    let linked = repo.0.join("linked");
    run(
        repo.cwd(),
        &["worktree", "add", "-b", "linked", linked.to_str().unwrap()],
        &stopped,
    )
    .unwrap();
    assert_eq!(
        action(&repo, "delete", "linked", "").unwrap_err(),
        "Branch is checked out in another worktree. Switch that worktree to another branch before deleting."
    );
    assert!(linked.join(".git").exists());
    let mut request = Request {
        target_reference: String::new(),
        target_hash: String::new(),
        checkout: false,
        force: false,
        action: "rename".into(),
        reference: "refs/heads/main".into(),
        hash: "a".repeat(40),
        name: "topic/日本'$(literal)".into(),
    };
    assert!(
        request
            .fragment()
            .unwrap()
            .ends_with("topic/日本'$(literal)")
    );
    request.name = "x".repeat(220);
    assert!(request.fragment().is_err());
    request.name = "bad:name".into();
    assert!(request.fragment().is_err());
    assert!(
        remote_result("ok\n").is_err(),
        "old or malformed helpers must never report success"
    );
    assert!(remote_result("branch-action-v1\nok\nextra\n").is_err());
    assert!(remote_result("branch-action-v1\nok\n").is_ok());
    assert!(
        remote_result("branch-action-v1\nunmerged\n")
            .unwrap_err()
            .contains("unmerged commits")
    );
}

#[test]
fn creates_at_selected_tip_without_switching_and_checkouts_without_discarding() {
    let repo = Repo::new();
    seed(&repo);
    let stop = AtomicBool::new(false);
    fs::write(repo.0.join("file"), "base\n").unwrap();
    run(repo.cwd(), &["add", "file"], &stop).unwrap();
    run(repo.cwd(), &["commit", "-m", "base file"], &stop).unwrap();
    let base = run(repo.cwd(), &["rev-parse", "HEAD"], &stop).unwrap();
    action(&repo, "create", "main", "topic").unwrap();
    assert_eq!(
        run(repo.cwd(), &["symbolic-ref", "HEAD"], &stop)
            .unwrap()
            .trim(),
        "refs/heads/main"
    );
    assert_eq!(
        base,
        run(repo.cwd(), &["rev-parse", "topic"], &stop).unwrap()
    );
    assert!(action(&repo, "create", "main", "topic").is_err());
    assert!(action(&repo, "create", "main", "../bad").is_err());
    action(&repo, "checkout", "topic", "").unwrap();
    fs::write(repo.0.join("file"), "topic\n").unwrap();
    run(repo.cwd(), &["commit", "-am", "topic file"], &stop).unwrap();
    action(&repo, "checkout", "main", "").unwrap();
    fs::write(repo.0.join("file"), "draft\n").unwrap();
    assert!(action(&repo, "checkout", "topic", "").is_err());
    assert_eq!(fs::read_to_string(repo.0.join("file")).unwrap(), "draft\n");
    assert_eq!(
        run(repo.cwd(), &["symbolic-ref", "HEAD"], &stop)
            .unwrap()
            .trim(),
        "refs/heads/main"
    );
    run(
        repo.cwd(),
        &["update-ref", "refs/remotes/origin/source", base.trim()],
        &stop,
    )
    .unwrap();
    apply(
        repo.cwd(),
        &Request {
            target_reference: String::new(),
            target_hash: String::new(),
            checkout: false,
            force: false,
            action: "create".into(),
            reference: "refs/remotes/origin/source".into(),
            hash: base.trim().into(),
            name: "from-remote".into(),
        },
        &stop,
    )
    .unwrap();
    assert_eq!(
        base,
        run(repo.cwd(), &["rev-parse", "from-remote"], &stop).unwrap()
    );
    assert!(
        run(
            repo.cwd(),
            &["rev-parse", "--verify", "from-remote@{upstream}"],
            &stop
        )
        .is_err()
    );
    let linked = repo.0.join("linked");
    run(
        repo.cwd(),
        &["worktree", "add", "-b", "linked", linked.to_str().unwrap()],
        &stop,
    )
    .unwrap();
    assert!(action(&repo, "checkout", "linked", "").is_err());
    assert_eq!(fs::read_to_string(repo.0.join("file")).unwrap(), "draft\n");
}

#[test]
fn optional_checkout_is_transactional_and_force_only_bypasses_merge_check() {
    let repo = Repo::new();
    seed(&repo);
    let stop = AtomicBool::new(false);
    fs::write(repo.0.join("file"), "base\n").unwrap();
    run(repo.cwd(), &["add", "file"], &stop).unwrap();
    run(repo.cwd(), &["commit", "-m", "base"], &stop).unwrap();
    action(&repo, "create", "main", "topic").unwrap();
    action(&repo, "checkout", "topic", "").unwrap();
    fs::write(repo.0.join("file"), "topic\n").unwrap();
    run(repo.cwd(), &["commit", "-am", "topic"], &stop).unwrap();
    let tip = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    action(&repo, "checkout", "main", "").unwrap();
    let mut request = Request {
        target_reference: String::new(),
        target_hash: String::new(),
        action: "create".into(),
        reference: "refs/heads/topic".into(),
        hash: tip.clone(),
        name: "new-topic".into(),
        checkout: true,
        force: false,
    };
    assert!(request.fragment().unwrap().starts_with("create-checkout:"));
    fs::write(repo.0.join("file"), "draft\n").unwrap();
    assert!(apply(repo.cwd(), &request, &stop).is_err());
    assert!(
        run(repo.cwd(), &["rev-parse", "--verify", "new-topic"], &stop).is_err(),
        "a rejected checkout must not create the branch"
    );
    assert_eq!(fs::read_to_string(repo.0.join("file")).unwrap(), "draft\n");
    fs::write(repo.0.join("file"), "base\n").unwrap();
    apply(repo.cwd(), &request, &stop).unwrap();
    assert_eq!(
        run(repo.cwd(), &["symbolic-ref", "HEAD"], &stop)
            .unwrap()
            .trim(),
        "refs/heads/new-topic"
    );
    action(&repo, "checkout", "main", "").unwrap();
    assert!(action(&repo, "delete", "topic", "").is_err());
    request = Request {
        target_reference: String::new(),
        target_hash: String::new(),
        action: "delete".into(),
        reference: "refs/heads/topic".into(),
        hash: tip,
        name: String::new(),
        checkout: false,
        force: true,
    };
    assert!(request.fragment().unwrap().starts_with("delete-force:"));
    apply(repo.cwd(), &request, &stop).unwrap();
    assert!(run(repo.cwd(), &["rev-parse", "--verify", "topic"], &stop).is_err());
    let main = run(repo.cwd(), &["rev-parse", "HEAD"], &stop)
        .unwrap()
        .trim()
        .to_owned();
    request.reference = "refs/heads/main".into();
    request.hash = main.clone();
    assert!(
        apply(repo.cwd(), &request, &stop).is_err(),
        "force cannot delete current branch"
    );
    let linked = repo.0.join("linked");
    run(
        repo.cwd(),
        &["worktree", "add", "-b", "linked", linked.to_str().unwrap()],
        &stop,
    )
    .unwrap();
    request.reference = "refs/heads/linked".into();
    assert!(
        apply(repo.cwd(), &request, &stop)
            .unwrap_err()
            .contains("another worktree")
    );
    request.checkout = true;
    assert!(request.validate().is_err());
    request.checkout = false;
    request.action = "create".into();
    assert!(request.validate().is_err());
    let default: Request = serde_json::from_value(
        serde_json::json!({"action":"delete","reference":"refs/heads/main","hash":main,"name":""}),
    )
    .unwrap();
    assert!(!default.checkout && !default.force);
}

fn merge_request(repo: &Repo, source: &str) -> Request {
    let stopped = AtomicBool::new(false);
    let reference = format!("refs/heads/{source}");
    Request {
        action: "merge".into(),
        hash: run(repo.cwd(), &["rev-parse", &reference], &stopped)
            .unwrap()
            .trim()
            .into(),
        reference,
        name: String::new(),
        checkout: false,
        force: false,
        target_reference: run(repo.cwd(), &["symbolic-ref", "HEAD"], &stopped)
            .unwrap()
            .trim()
            .into(),
        target_hash: run(repo.cwd(), &["rev-parse", "HEAD"], &stopped)
            .unwrap()
            .trim()
            .into(),
    }
}
#[test]
fn merges_selected_tip_into_captured_current_branch_without_switching_or_stashing() {
    let repo = Repo::new();
    seed(&repo);
    let stopped = AtomicBool::new(false);
    action(&repo, "create", "main", "topic").unwrap();
    action(&repo, "checkout", "topic", "").unwrap();
    run(
        repo.cwd(),
        &["commit", "--allow-empty", "-m", "topic"],
        &stopped,
    )
    .unwrap();
    action(&repo, "checkout", "main", "").unwrap();
    let mut request = merge_request(&repo, "topic");
    assert!(
        request
            .fragment()
            .unwrap()
            .ends_with(&format!("refs/heads/main:{}", request.target_hash))
    );
    fs::write(repo.0.join("draft"), "keep").unwrap();
    assert!(
        apply(repo.cwd(), &request, &stopped)
            .unwrap_err()
            .contains("before merging")
    );
    assert_eq!(fs::read_to_string(repo.0.join("draft")).unwrap(), "keep");
    fs::remove_file(repo.0.join("draft")).unwrap();
    let target = request.target_hash.clone();
    request.target_hash = "a".repeat(40);
    assert!(
        apply(repo.cwd(), &request, &stopped)
            .unwrap_err()
            .contains("Current branch changed")
    );
    request.target_hash = target;
    apply(repo.cwd(), &request, &stopped).unwrap();
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stopped)
            .unwrap()
            .trim(),
        request.hash
    );
    assert_eq!(
        run(repo.cwd(), &["symbolic-ref", "HEAD"], &stopped)
            .unwrap()
            .trim(),
        "refs/heads/main"
    );
    run(
        repo.cwd(),
        &["commit", "--allow-empty", "-m", "main advance"],
        &stopped,
    )
    .unwrap();
    action(&repo, "checkout", "topic", "").unwrap();
    run(
        repo.cwd(),
        &["commit", "--allow-empty", "-m", "topic advance"],
        &stopped,
    )
    .unwrap();
    action(&repo, "checkout", "main", "").unwrap();
    request = merge_request(&repo, "topic");
    run(repo.cwd(), &["config", "merge.ff", "only"], &stopped).unwrap();
    apply(repo.cwd(), &request, &stopped).unwrap();
    let parents = run(repo.cwd(), &["show", "-s", "--format=%P", "HEAD"], &stopped).unwrap();
    assert_eq!(
        parents.split_whitespace().collect::<Vec<_>>(),
        [request.target_hash.as_str(), request.hash.as_str()]
    );
    assert!(
        run(repo.cwd(), &["stash", "list"], &stopped)
            .unwrap()
            .is_empty()
    );
    request.target_hash = "bad".into();
    assert!(request.validate().is_err());
}
#[test]
fn merge_conflicts_remain_available_for_manual_resolution() {
    let repo = Repo::new();
    seed(&repo);
    let stopped = AtomicBool::new(false);
    fs::write(repo.0.join("file"), "base\n").unwrap();
    run(repo.cwd(), &["add", "file"], &stopped).unwrap();
    run(repo.cwd(), &["commit", "-m", "base"], &stopped).unwrap();
    action(&repo, "create", "main", "topic").unwrap();
    action(&repo, "checkout", "topic", "").unwrap();
    fs::write(repo.0.join("file"), "topic\n").unwrap();
    run(repo.cwd(), &["commit", "-am", "topic"], &stopped).unwrap();
    action(&repo, "checkout", "main", "").unwrap();
    fs::write(repo.0.join("file"), "main\n").unwrap();
    run(repo.cwd(), &["commit", "-am", "main"], &stopped).unwrap();
    let request = merge_request(&repo, "topic");
    let nested = repo.0.join("nested");
    fs::create_dir(&nested).unwrap();
    assert_eq!(
        apply(nested.to_str().unwrap(), &request, &stopped).unwrap_err(),
        MERGE_CONFLICT
    );
    assert!(repo.0.join(".git/MERGE_HEAD").exists());
    assert!(
        !run(repo.cwd(), &["ls-files", "--unmerged"], &stopped)
            .unwrap()
            .is_empty()
    );
    assert!(
        fs::read_to_string(repo.0.join("file"))
            .unwrap()
            .contains("<<<<<<<")
    );
    assert!(
        apply(repo.cwd(), &request, &stopped)
            .unwrap_err()
            .contains("Finish or abort")
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stopped)
            .unwrap()
            .trim(),
        request.target_hash
    );
}

#[test]
fn merge_does_not_overwrite_ignored_local_files() {
    let repo = Repo::new();
    seed(&repo);
    let stopped = AtomicBool::new(false);
    action(&repo, "create", "main", "topic").unwrap();
    action(&repo, "checkout", "topic", "").unwrap();
    fs::write(repo.0.join("ignored-local"), "source\n").unwrap();
    run(repo.cwd(), &["add", "ignored-local"], &stopped).unwrap();
    run(repo.cwd(), &["commit", "-m", "source file"], &stopped).unwrap();
    action(&repo, "checkout", "main", "").unwrap();
    fs::write(repo.0.join(".git/info/exclude"), "ignored-local\n").unwrap();
    fs::write(repo.0.join("ignored-local"), "private local draft\n").unwrap();
    let request = merge_request(&repo, "topic");
    assert!(apply(repo.cwd(), &request, &stopped).is_err());
    assert_eq!(
        fs::read_to_string(repo.0.join("ignored-local")).unwrap(),
        "private local draft\n"
    );
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stopped)
            .unwrap()
            .trim(),
        request.target_hash
    );
}

#[test]
fn checkout_create_and_pull_never_overwrite_ignored_local_files() {
    let repo = Repo::new();
    seed(&repo);
    let stop = AtomicBool::new(false);
    run(repo.cwd(), &["checkout", "-b", "source"], &stop).unwrap();
    fs::write(repo.0.join("private.env"), "tracked source\n").unwrap();
    run(repo.cwd(), &["add", "private.env"], &stop).unwrap();
    run(repo.cwd(), &["commit", "-m", "source env"], &stop).unwrap();
    run(repo.cwd(), &["checkout", "main"], &stop).unwrap();
    fs::write(repo.0.join(".git/info/exclude"), "private.env\n").unwrap();
    fs::write(repo.0.join("private.env"), "private local draft\n").unwrap();
    assert!(action(&repo, "checkout", "source", "").is_err());
    let mut request = Request {
        action: "create".into(),
        reference: "refs/heads/source".into(),
        hash: run(repo.cwd(), &["rev-parse", "source"], &stop)
            .unwrap()
            .trim()
            .into(),
        name: "new-source".into(),
        checkout: true,
        force: false,
        target_reference: String::new(),
        target_hash: String::new(),
    };
    assert!(apply(repo.cwd(), &request, &stop).is_err());
    assert!(run(repo.cwd(), &["rev-parse", "--verify", "new-source"], &stop).is_err());
    let upstream = Repo::new();
    run(upstream.cwd(), &["config", "core.bare", "true"], &stop).unwrap();
    run(
        repo.cwd(),
        &["remote", "add", "origin", upstream.cwd()],
        &stop,
    )
    .unwrap();
    run(repo.cwd(), &["push", "-u", "origin", "main"], &stop).unwrap();
    run(repo.cwd(), &["push", "origin", "source:main"], &stop).unwrap();
    assert!(action(&repo, "pull", "main", "").is_err());
    assert_eq!(
        fs::read_to_string(repo.0.join("private.env")).unwrap(),
        "private local draft\n"
    );
    assert_eq!(
        run(repo.cwd(), &["symbolic-ref", "HEAD"], &stop)
            .unwrap()
            .trim(),
        "refs/heads/main"
    );
    fs::remove_file(repo.0.join("private.env")).unwrap();
    action(&repo, "pull", "main", "").unwrap();
    assert_eq!(
        fs::read_to_string(repo.0.join("private.env")).unwrap(),
        "tracked source\n"
    );
    request.action = "checkout".into();
    request.checkout = false;
    request.name.clear();
    apply(repo.cwd(), &request, &stop).unwrap();
}

#[test]
fn branch_actions_never_interrupt_an_existing_sequencer_operation() {
    let repo = Repo::new();
    seed(&repo);
    let stopped = AtomicBool::new(false);
    run(repo.cwd(), &["branch", "source"], &stopped).unwrap();
    let original = run(repo.cwd(), &["rev-parse", "HEAD"], &stopped).unwrap();
    fs::create_dir(repo.0.join(".git/rebase-merge")).unwrap();
    for kind in ["checkout", "create", "rename", "delete", "pull", "push"] {
        let error = action(&repo, kind, "source", "new-name").unwrap_err();
        assert!(error.contains("Finish or abort"), "{kind}: {error}");
    }
    assert_eq!(
        run(repo.cwd(), &["rev-parse", "HEAD"], &stopped).unwrap(),
        original
    );
    assert!(repo.0.join(".git/rebase-merge").exists());
}

#[test]
fn batched_operation_guards_cover_every_marker_in_a_nested_linked_worktree() {
    use crate::git::commit_actions;
    let repo = Repo::new();
    seed(&repo);
    let stopped = AtomicBool::new(false);
    run(repo.cwd(), &["branch", "source"], &stopped).unwrap();
    let hash = run(repo.cwd(), &["rev-parse", "HEAD"], &stopped)
        .unwrap()
        .trim()
        .to_owned();
    let linked = repo.0.join("linked space");
    run(
        repo.cwd(),
        &["worktree", "add", "-b", "linked", linked.to_str().unwrap()],
        &stopped,
    )
    .unwrap();
    let nested = linked.join("nested");
    fs::create_dir(&nested).unwrap();
    let cwd = nested.to_str().unwrap();
    let request = Request {
        action: "create".into(),
        reference: "refs/heads/source".into(),
        hash: hash.clone(),
        name: "created".into(),
        checkout: false,
        force: false,
        target_reference: String::new(),
        target_hash: String::new(),
    };
    let revision = commit_actions::Request {
        stash: String::new(),
        stash_message: String::new(),
        action: "branch".into(),
        hashes: vec![hash.clone()],
        head: hash,
        reference: "refs/heads/linked".into(),
        destination: String::new(),
        name: "created-revision".into(),
        mode: String::new(),
        message: String::new(),
    };
    for marker in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
    ] {
        let path = run(cwd, &["rev-parse", "--git-path", marker], &stopped).unwrap();
        let path = nested.join(path.trim_end());
        let directory = marker.starts_with("rebase-") || marker == "sequencer";
        if directory {
            fs::create_dir(&path).unwrap();
        } else {
            fs::write(&path, "").unwrap();
        }
        assert!(
            apply(cwd, &request, &stopped)
                .unwrap_err()
                .contains("Finish or abort"),
            "branch: {marker}"
        );
        let text = commit_actions::local(cwd, &revision.payload().unwrap(), "", &stopped).unwrap();
        assert!(
            commit_actions::result(text, "branch")
                .unwrap_err()
                .contains("Finish or abort"),
            "revision: {marker}"
        );
        if directory {
            fs::remove_dir(&path).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
    }
    assert!(
        run(
            cwd,
            &["rev-parse", "--verify", "refs/heads/created"],
            &stopped
        )
        .is_err()
    );
    assert!(
        run(
            cwd,
            &["rev-parse", "--verify", "refs/heads/created-revision"],
            &stopped
        )
        .is_err()
    );
}
