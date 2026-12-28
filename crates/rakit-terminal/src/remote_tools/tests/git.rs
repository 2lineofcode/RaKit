// Cases from RaKit `src-tauri/src/terminal/tests/{remote_git_preview,remote_explorer}.rs`,
// run against the native SSH helpers with a local shell standing in for the server.
use super::*;
use crate::git::{DiscardFile, Repository, branches, history, stashes};
use std::{os::unix::net::UnixListener, path::PathBuf, process::Command};

struct Server {
    home: tempfile::TempDir,
    _sockets: tempfile::TempDir,
    _socket: UnixListener,
    remote: RemoteTarget,
    stop: AtomicBool,
}

impl Drop for Server {
    fn drop(&mut self) {
        SERVER_HOME.set(None);
    }
}

impl Server {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().canonicalize().unwrap().join("repo");
        fs::create_dir(&root).unwrap();
        let (mut terminal, _, _worker) =
            Terminal::disconnected_ssh(crate::Size { cols: 80, rows: 24 }).unwrap();
        let (input, _commands) = async_channel::bounded(1);
        terminal.input = input;
        std::mem::forget(_commands);
        let sockets = tempfile::tempdir_in("/tmp").unwrap();
        *terminal.shared.remote_sockets.lock().unwrap() = Some(sockets.path().to_owned());
        {
            let mut shell = terminal.shared.shell_context.lock().unwrap();
            shell.remote_cwd = Some(root.to_str().unwrap().into());
            shell.remote_session = 1;
        }
        let remote = terminal.remote_target().unwrap();
        let socket = UnixListener::bind(&remote.socket).unwrap();
        SERVER_HOME.set(Some(home.path().to_owned()));
        let server = Self {
            home,
            _sockets: sockets,
            _socket: socket,
            remote,
            stop: AtomicBool::new(false),
        };
        server.git(&["init", "--quiet", "-b", "main"]);
        for [key, value] in [
            ["user.name", "Fixture"],
            ["user.email", "fixture@example.invalid"],
            ["commit.gpgsign", "false"],
            ["core.hooksPath", "/dev/null"],
        ] {
            server.git(&["config", key, value]);
        }
        server
    }

    fn root(&self) -> PathBuf {
        PathBuf::from(self.remote.cwd())
    }

    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.remote.cwd())
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("/usr/bin/git")
            .args(args)
            .current_dir(self.root())
            .env_clear()
            .env("HOME", self.home.path())
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim_end().into()
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.root().join(name), text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.root().join(name)).unwrap()
    }

    fn commit(&self, name: &str, text: &str, message: &str) -> String {
        self.write(name, text);
        self.git(&["add", "--", name]);
        self.git(&["commit", "--quiet", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn repo(&self) -> Repository<'_> {
        Repository::Remote(&self.remote)
    }
}

fn file(path: &str, group: &str) -> DiscardFile {
    DiscardFile {
        path: path.into(),
        group: group.into(),
    }
}

const LITERAL: &str = "日本 $(touch MARKER)[x].txt";

#[test]
fn remote_status_preview_stage_discard_and_commit_match_git() {
    let server = Server::new();
    let (remote, stop) = (&server.remote, &server.stop);
    server.commit(LITERAL, "old\n", "root");
    server.write(LITERAL, "new <b>%\n");
    server.write("fresh.txt", "fresh\n");

    let changes = remote.git_changes(stop).unwrap();
    assert_eq!(changes.len(), 2);
    assert!(
        remote
            .git_diff(LITERAL, "modified", stop)
            .unwrap()
            .contains("+new <b>%")
    );
    assert_eq!(
        remote.git_file("fresh.txt", "untracked", stop).unwrap(),
        "fresh\n"
    );
    assert!(remote.git_file("../outside", "untracked", stop).is_err());
    assert_eq!(remote.git_branch(stop).unwrap(), "main");
    remote.git_summary(stop).unwrap();

    remote
        .change_index("stage", &[file(LITERAL, "modified")], "", stop)
        .unwrap();
    assert!(
        remote
            .git_diff(LITERAL, "staged", stop)
            .unwrap()
            .contains("-old")
    );
    remote
        .change_index("discard", &[file("fresh.txt", "untracked")], "", stop)
        .unwrap();
    assert!(!server.root().join("fresh.txt").exists());
    remote
        .change_index("commit", &[], "multi\n\n$(touch MARKER)", stop)
        .unwrap();
    assert_eq!(
        server.git(&["log", "-1", "--format=%B"]),
        "multi\n\n$(touch MARKER)"
    );
    assert!(remote.git_changes(stop).unwrap().is_empty());
    assert!(!server.root().join("MARKER").exists());
}

#[test]
fn remote_hunk_staging_changes_only_the_index() {
    let server = Server::new();
    let (remote, stop) = (&server.remote, &server.stop);
    server.commit(LITERAL, "old\n", "root");
    server.write(LITERAL, "new\n");
    assert_eq!(
        remote.git_contents(LITERAL, "modified", stop).unwrap(),
        "new\n"
    );
    let hunk = |group: &str| {
        let diff = remote.git_diff(LITERAL, group, stop).unwrap();
        diff[diff.find("\n@@ ").unwrap() + 1..].to_owned()
    };
    let first = hunk("modified");
    remote
        .stage_hunk(LITERAL, "modified", &first, stop)
        .unwrap();
    assert_eq!(
        remote.git_contents(LITERAL, "staged", stop).unwrap(),
        "new\n"
    );
    assert!(
        remote
            .stage_hunk(LITERAL, "modified", &first, stop)
            .is_err()
    );
    remote
        .stage_hunk(LITERAL, "staged", &hunk("staged"), stop)
        .unwrap();
    assert_eq!(hunk("modified"), first);
    assert_eq!(server.read(LITERAL), "new\n");
    assert!(!server.root().join("MARKER").exists());
}

#[test]
fn remote_history_and_empty_references_match_local_data() {
    let server = Server::new();
    let stop = &server.stop;
    let request = history::Request::default();
    assert!(
        history::list(server.repo(), &request, stop)
            .unwrap()
            .commits
            .is_empty()
    );
    assert!(branches::list(server.repo(), stop).unwrap().is_empty());
    server.commit(LITERAL, "one\n", "first $(touch MARKER)");
    let head = server.commit(LITERAL, "two\n", "second");
    let local = history::list(Repository::Local(server.remote.cwd()), &request, stop).unwrap();
    let remote = history::list(server.repo(), &request, stop).unwrap();
    assert_eq!(
        serde_json::to_value(&remote).unwrap(),
        serde_json::to_value(&local).unwrap()
    );
    let detail = history::inspect(server.repo(), &head, stop).unwrap();
    assert_eq!(detail.files.len(), 1);
    assert!(
        history::diff(server.repo(), &head, LITERAL, stop)
            .unwrap()
            .contains("+two")
    );
    assert!(!server.root().join("MARKER").exists());
}

#[test]
fn remote_stashes_include_untracked_files_and_apply_or_delete_the_selection() {
    let server = Server::new();
    let (remote, stop) = (&server.remote, &server.stop);
    server.commit("file", "base\n", "root");
    server.write("file", "changed\n");
    server.write("untracked", "extra\n");
    server.git(&["stash", "push", "--quiet", "--include-untracked"]);
    let hash = server.git(&["rev-parse", "refs/stash"]);
    let page = stashes::list(server.repo(), &history::Request::default(), stop).unwrap();
    assert_eq!(page.commits.len(), 1);
    assert!(
        stashes::diff(server.repo(), &hash, "untracked", stop)
            .unwrap()
            .contains("+extra")
    );
    assert_eq!(server.read("file"), "base\n");

    remote
        .commit_action("stash-apply", &hash, "", "", "", stop)
        .unwrap();
    assert_eq!(server.read("file"), "changed\n");
    assert_eq!(server.read("untracked"), "extra\n");
    remote
        .commit_action("stash-delete", &hash, "", "", "", stop)
        .unwrap();
    assert_eq!(server.git(&["stash", "list"]), "");
}

#[test]
fn remote_branch_actions_validate_and_mutate() {
    let server = Server::new();
    let (remote, stop) = (&server.remote, &server.stop);
    let head = server.commit("file", "base\n", "root");
    let act = |action: &str, branch: &str, name: &str| {
        remote.branch_action(
            serde_json::json!({
                "action": action,
                "reference": format!("refs/heads/{branch}"),
                "hash": head,
                "name": name,
            }),
            stop,
        )
    };
    act("create", "main", "topic").unwrap();
    act("rename", "topic", "renamed").unwrap();
    assert!(act("delete", "main", "").is_err(), "current branch");
    assert!(act("create", "main", "bad name").is_err());
    act("checkout", "renamed", "").unwrap();
    assert_eq!(server.git(&["branch", "--show-current"]), "renamed");
    act("delete", "main", "").unwrap();
    let names: Vec<_> = branches::list(server.repo(), stop)
        .unwrap()
        .into_iter()
        .map(|branch| branch.name)
        .collect();
    assert_eq!(names, ["renamed"]);
}

#[test]
fn remote_push_never_sends_a_tip_that_moved_after_it_was_shown() {
    let server = Server::new();
    let shown = server.commit("file", "base\n", "root");
    let origin = server.home.path().join("origin.git");
    server.git(&["init", "--quiet", "--bare", origin.to_str().unwrap()]);
    server.git(&["remote", "add", "origin", origin.to_str().unwrap()]);
    server.git(&["push", "--quiet", "-u", "origin", "main"]);
    let moved = server.commit("file", "next\n", "moved");
    let push = |hash: &str| {
        server.remote.branch_action(
            serde_json::json!({
                "action": "push",
                "reference": "refs/heads/main",
                "hash": hash,
                "name": "",
            }),
            &server.stop,
        )
    };
    assert!(push(&shown).is_err());
    assert_eq!(server.git(&["rev-parse", "origin/main"]), shown);
    push(&moved).unwrap();
    assert_eq!(server.git(&["rev-parse", "origin/main"]), moved);
}

#[test]
fn remote_rewrite_actions_and_confirmed_stash_keep_the_local_change() {
    let server = Server::new();
    let (remote, stop) = (&server.remote, &server.stop);
    let root = server.commit("base", "base\n", "root");
    let one = server.commit("one", "1\n", "first message");
    let two = server.commit("two", "2\n", "second message");
    remote
        .commit_action(
            "squash",
            &format!("{two},{one}"),
            "",
            "",
            "joined\n\n日本",
            stop,
        )
        .unwrap();
    assert_eq!(server.git(&["log", "-1", "--format=%B"]), "joined\n\n日本");
    assert_eq!(server.git(&["rev-list", "--count", "HEAD"]), "2");

    server.write("base", "local\n");
    let refused = remote.commit_action("reset", &root, "", "hard", "", stop);
    assert!(refused.unwrap_err().contains("Commit or stash"));
    assert_eq!(server.read("base"), "local\n");
    remote
        .commit_action("reset", &root, "", "hard\u{1f}keep", "", stop)
        .unwrap();
    assert_eq!(server.git(&["rev-parse", "HEAD"]), root);
    assert!(server.git(&["stash", "show", "-p"]).contains("+local"));
}

#[test]
fn remote_palette_search_leaves_out_ignored_files() {
    let server = Server::new();
    fs::create_dir(server.root().join("build")).unwrap();
    server.write(".gitignore", "build/\nsecret-note\n");
    server.write("build/note", "");
    server.write("secret-note", "");
    server.write("kept-note", "");
    let found =
        crate::explorer::palette_search_remote(&server.remote, "note", &server.stop).unwrap();
    let names: Vec<_> = found
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, ["kept-note"]);
}

#[test]
fn remote_rename_and_delete_refuse_an_entry_that_changed_since_it_was_selected() {
    let server = Server::new();
    let (remote, stop) = (&server.remote, &server.stop);
    server.write("kept", "selected");
    let path = server.path("kept");
    let (stamp, is_dir) = remote.prepare_file_action(&path, stop).unwrap();
    assert!(!is_dir);
    server.write("next", "replacement");
    fs::rename(server.root().join("next"), &path).unwrap();
    for (action, name) in [("rename", "moved"), ("delete", "")] {
        let error = remote.mutate_file(action, &path, &stamp, name, stop);
        assert!(error.unwrap_err().contains("changed"), "{action}");
    }
    assert_eq!(server.read("kept"), "replacement");
    assert!(!server.root().join("moved").exists());
}
