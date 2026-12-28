use super::history::valid_hash;
use serde::{Deserialize, Serialize};
use std::{process::Command, sync::atomic::AtomicBool, time::Duration};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub action: String,
    pub hashes: Vec<String>,
    #[serde(default)]
    pub head: String,
    #[serde(default)]
    pub reference: String,
    #[serde(default)]
    pub destination: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub stash: String,
    #[serde(default)]
    pub stash_message: String,
}
impl Request {
    pub fn mutation(&self) -> bool {
        !matches!(
            self.action.as_str(),
            "context" | "message" | "info" | "compare" | "patch"
        )
    }
    pub fn payload(&self) -> Result<String, String> {
        if !matches!(
            self.action.as_str(),
            "context"
                | "message"
                | "info"
                | "compare"
                | "patch"
                | "checkout"
                | "reword"
                | "stash-apply"
                | "stash-delete"
                | "reset"
                | "revert"
                | "rebase"
                | "delete"
                | "squash"
                | "fixup"
                | "branch"
                | "tag"
        ) || !self.head.is_empty() && !valid_hash(&self.head)
            || matches!(
                self.action.as_str(),
                "reword" | "stash-apply" | "stash-delete"
            ) && self.hashes.len() != 1
            || self.hashes.len() > 10
            || (self.action != "context" && self.hashes.is_empty())
            || self.hashes.iter().any(|hash| !valid_hash(hash))
            || self
                .hashes
                .iter()
                .enumerate()
                .any(|(i, hash)| self.hashes[..i].contains(hash))
            || [&self.reference, &self.destination, &self.name, &self.mode]
                .iter()
                .any(|value| {
                    value.len() > 128 || value.contains(':') || value.chars().any(char::is_control)
                })
            || self.mutation()
                && (!valid_hash(&self.head)
                    || !(self.reference == "-" || self.reference.starts_with("refs/heads/")))
        {
            return Err("Select at most 10 commits and use valid revision names.".into());
        }
        if matches!(self.action.as_str(), "squash" | "reword")
            && (self.message.trim().is_empty()
                || self.message.len() > 8192
                || self
                    .message
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t'))
            || !matches!(self.action.as_str(), "squash" | "reword") && !self.message.is_empty()
        {
            return Err(if self.action == "reword" {
                "Enter a commit message up to 8 KiB without control characters."
            } else {
                "Enter a squash commit message up to 8 KiB without control characters."
            }
            .into());
        }
        if !matches!(self.stash.as_str(), "" | "keep" | "apply")
            || (!self.stash.is_empty() && (!self.mutation() || self.action.starts_with("stash-")))
            || (self.stash.is_empty() && !self.stash_message.is_empty())
            || self.stash_message.len() > 128
            || self.stash_message.chars().any(char::is_control)
        {
            return Err(
                "Enter an optional stash message up to 128 UTF-8 bytes without control characters."
                    .into(),
            );
        }
        let mut payload = format!(
            "{}:{}:{}:{}:{}:{}:{}",
            self.action,
            self.head,
            self.reference,
            self.hashes.join(","),
            self.destination,
            self.name,
            self.mode
        );
        if !self.stash.is_empty() {
            payload.push_str(&format!(
                ":stash-v1:{}:{}",
                self.stash,
                hex_message(&self.stash_message)
            ));
        }
        // shortcut: mutations use at most 10 explicitly selected hashes; add private chunking for larger selections.
        if payload.len() > 768 {
            return Err("Selected commits exceed the SSH action input limit.".into());
        }
        Ok(payload)
    }
}
#[derive(Serialize)]
pub struct Context {
    pub head: String,
    pub reference: String,
}
pub fn context(text: &str) -> Result<Context, String> {
    let lines: Vec<_> = text.lines().collect();
    if lines.len() != 3
        || lines[0] != "commit-context-v1"
        || !valid_hash(lines[1])
        || !(lines[2] == "-" || lines[2].starts_with("refs/heads/"))
    {
        return Err("Unable to read current Git revision. Reconnect older SSH sessions.".into());
    }
    Ok(Context {
        head: lines[1].into(),
        reference: lines[2].into(),
    })
}
pub fn result(text: String, action: &str) -> Result<String, String> {
    if action == "message"
        && let Some(message) = text.strip_prefix("commit-message-v1\n")
    {
        return Ok(message.to_owned());
    }
    if !text.starts_with("commit-action-v1\n") && matches!(action, "info" | "compare" | "patch") {
        return Ok(text);
    }
    match text.trim_end().strip_prefix("commit-action-v1\n") {
        Some("ok") => Ok(String::new()),
        Some("unsafe-tree") if action == "stash-apply" => Err("Stash conflicts with ignored files or exceeds the safety limit. Use the Terminal.".into()),
        Some("unsafe-tree") => Err("Rewrite refused: affected paths exceed the safety limit or conflict with ignored local files. Preserve them and use the Terminal if needed.".into()),
        Some("message") => Err(if action == "reword" {"Enter a commit message up to 8 KiB without control characters."} else {"Enter a squash commit message up to 8 KiB without control characters."}.into()),
        Some("edit-range") => Err("Choose a commit on a linear history of the current branch, without merge commits and with at most 1,000 commits to rewrite.".into()),
        Some("ok-stashed") => Ok("Operation completed. Your changes remain saved in Stashes.".into()),
        Some("ok-restored") => Ok("Operation completed and your changes were reapplied. A backup remains in Stashes.".into()),
        Some("stash-failed") => Err("Unable to stash all changes. The operation was not run. Inspect Changes and Stashes before trying again.".into()),
        Some("stash-saved") => Err("The operation did not complete. Your changes are saved in Stashes. Resolve any pending Git operation in the Terminal before applying them.".into()),
        Some("stash-restore-failed") => Err("The operation completed, but your changes could not be fully reapplied. Inspect Changes for conflicts. The backup remains in Stashes; do not apply it again over unresolved changes.".into()),
        Some("stash-stale") => Err("Stashes changed. Refresh the stash list.".into()),
        Some("stash-locked") => Err("Stashes are busy in another Git operation. Try again after it finishes.".into()),
        Some("stash-storage") => Err("Stash deletion is unavailable for this Git storage format. Use the Terminal.".into()),
        Some("stash-ambiguous") => Err("Duplicate stash entries. Choose the entry in the Terminal.".into()),
        Some("stash-limit") => Err("Too many stashes. Manage them in the Terminal.".into()),
        Some("stash-dirty") => Err("Commit or stash current changes before applying this stash.".into()),
        Some("stash-apply-failed") => Err("Stash apply failed. Check Changes for conflicts; the stash is kept.".into()),
        Some("stash-delete-failed") => Err("Unable to delete stash. Refresh before trying again.".into()),
        Some("dirty") => Err("Commit or stash changes before changing revisions.".into()),
        Some("stale") => Err("HEAD changed. Reopen the commit action and confirm again.".into()),
        Some("ongoing") => Err("Finish or abort the existing Git operation in the Terminal first.".into()),
        Some("linear") => Err("Select a contiguous linear commit range without merge commits.".into()),
        Some("suffix") => Err("This rewrite requires a contiguous range ending at the current branch HEAD.".into()),
        Some("root") => Err("Deleting every commit including the root is not supported.".into()),
        Some("name") => Err("Enter a valid unused branch or tag name.".into()),
        Some("destination") => Err("Choose an existing destination revision outside the selected range.".into()),
        _ => Err("Git action did not complete. Inspect Changes and the Terminal; resolve or abort any pending operation before trying again.".into()),
    }
}
pub fn local(
    cwd: &str,
    payload: &str,
    message: &str,
    stopped: &AtomicBool,
) -> Result<String, String> {
    if cfg!(debug_assertions)
        && (payload.contains(":stash-v1:") || payload.starts_with("stash-apply:"))
    {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        protect_development_checkout(cwd, &source, stopped)?;
    }
    let work = std::env::temp_dir().join(format!("rakit-commit-{}", uuid::Uuid::new_v4()));
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&work)
        .map_err(|_| "Unable to prepare Git action.")?;
    let mut command = Command::new("/bin/bash");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    command
        .current_dir(cwd)
        .args([
            "-c",
            concat!(
                include_str!("commit_actions.sh"),
                "\n_rakit_commit_action \"$1\" \"$2\" \"$3\"\n"
            ),
            if cfg!(target_os = "linux") {
                "rakit-commit-linux"
            } else {
                "rakit-commit"
            },
            payload,
            "/usr/bin/git",
        ])
        .arg(&work)
        .env("RAKIT_COMMIT_MESSAGE_HEX", hex_message(message));
    let output =
        crate::process_wait::run_prepared_grouped(command, stopped, Duration::from_secs(60));
    for name in [
        "commit-message",
        "commit-result",
        "commit-paths",
        "commit-edited-message",
        "commit-action-output",
    ] {
        let _ = std::fs::remove_file(work.join(name));
    }
    let _ = std::fs::remove_dir(work);
    let output = output.map_err(
        |_| "Git action timed out or was interrupted. Inspect the repository before trying again.",
    )?;
    if !output.success || !output.stdout_valid_utf8 {
        return Err("Git action failed or exceeded its output limit. Inspect the repository before trying again.".into());
    }
    Ok(output.stdout)
}
// Stashing watched source can restart Tauri Dev before this request reapplies it.
fn protect_development_checkout(
    cwd: &str,
    source: &std::path::Path,
    stopped: &AtomicBool,
) -> Result<(), String> {
    let root = super::run(cwd, &["rev-parse", "--show-toplevel"], stopped)?;
    let root = std::fs::canonicalize(root.trim_end())
        .map_err(|_| "Unable to verify the Git working directory.")?;
    let source = std::fs::canonicalize(source)
        .map_err(|_| "Unable to verify the RaKit development source directory.")?;
    if source.starts_with(&root) || root.starts_with(&source) {
        return Err("RaKit Dev cannot change its own source with stash actions. Use a release build or the Terminal.".into());
    }
    Ok(())
}

pub fn hex_message(message: &str) -> String {
    use std::fmt::Write;
    message
        .as_bytes()
        .iter()
        .fold(String::new(), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Repository;
    use std::path::PathBuf;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("rakit-git-fixture-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            fixture.git(&["init", "-b", "main"]);
            fixture.git(&["config", "user.name", "RaKit Fixture"]);
            fixture.git(&["config", "user.email", "fixture@example.invalid"]);
            fixture.git(&["config", "commit.gpgSign", "false"]);
            fixture
        }

        fn git(&self, args: &[&str]) -> String {
            let output = Command::new("/usr/bin/git")
                .current_dir(&self.0)
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout)
                .unwrap()
                .trim_end()
                .to_owned()
        }

        fn file(&self, path: &str, contents: &str) {
            std::fs::write(self.0.join(path), contents).unwrap();
        }

        fn commit(&self, path: &str, message: &str) -> String {
            self.file(path, message);
            self.git(&["add", "--", path]);
            self.git(&["commit", "-m", message, "-m", "message body"]);
            self.git(&["rev-parse", "HEAD"])
        }

        fn action(
            &self,
            action: &str,
            selection: &str,
            destination: &str,
            message: &str,
        ) -> Result<String, String> {
            Repository::Local(self.0.to_str().unwrap()).commit_action(
                action,
                selection,
                destination,
                "",
                message,
                &AtomicBool::new(false),
            )
        }

        fn capture(&self, hashes: &str) -> String {
            let context = context(&self.action("context", "", "", "").unwrap()).unwrap();
            format!("{}:{}:{hashes}", context.head, context.reference)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn compare_and_rebase_use_the_selected_revisions_and_captured_head() {
        let fixture = Fixture::new();
        let root = fixture.commit("root", "base");
        fixture.git(&["switch", "-c", "destination"]);
        let destination = fixture.commit("destination", "onto");
        fixture.git(&["switch", "main"]);
        let old = fixture.commit("older", "older");
        let new = fixture.commit("newer", "newer");
        let range = format!("{new},{old}");
        let patch = fixture.action("compare", &range, "", "").unwrap();
        assert!(patch.contains("+++ b/newer"));
        assert!(!patch.contains("+++ b/older"));
        let captured = fixture.capture(&range);
        assert!(
            fixture
                .action("rebase", &captured, &new, "")
                .unwrap_err()
                .contains("outside")
        );
        fixture.file("untracked", "dirty");
        assert!(
            fixture
                .action("rebase", &captured, &destination, "")
                .unwrap_err()
                .contains("stash")
        );
        std::fs::remove_file(fixture.0.join("untracked")).unwrap();
        fixture.file(".git/info/exclude", "/destination\n");
        fixture.file("destination", "ignored");
        assert!(
            fixture
                .action("rebase", &captured, &destination, "")
                .unwrap_err()
                .contains("ignored")
        );
        assert_eq!(
            std::fs::read_to_string(fixture.0.join("destination")).unwrap(),
            "ignored"
        );
        std::fs::remove_file(fixture.0.join("destination")).unwrap();
        let wrong_range = fixture.capture(&format!("{new},{root}"));
        assert!(
            fixture
                .action("rebase", &wrong_range, &destination, "")
                .unwrap_err()
                .contains("linear")
        );
        fixture.git(&["branch", "other"]);
        fixture.git(&["switch", "other"]);
        assert!(
            fixture
                .action("rebase", &captured, &destination, "")
                .unwrap_err()
                .contains("HEAD changed")
        );
        fixture.git(&["switch", "main"]);
        fixture.git(&["config", "rebase.updateRefs", "true"]);
        fixture
            .action("rebase", &captured, "refs/heads/destination", "")
            .unwrap();
        assert_eq!(fixture.git(&["rev-parse", "HEAD~2"]), destination);
        assert_eq!(fixture.git(&["rev-parse", "other"]), new);
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn range_patch_revert_and_delete_use_the_same_ordered_selection() {
        let fixture = Fixture::new();
        let base = fixture.commit("root", "base");
        let old = fixture.commit("older", "older");
        let new = fixture.commit("newer", "newer");
        let range = format!("{new},{old}");
        let patch = fixture.action("patch", &range, "", "").unwrap();
        assert!(patch.contains("Subject: [PATCH 1/2] older"));
        assert!(patch.contains("Subject: [PATCH 2/2] newer"));
        assert!(
            fixture
                .action("patch", &format!("{old},{new}"), "", "")
                .is_err()
        );
        let captured = fixture.capture(&range);
        fixture.action("revert", &captured, "", "").unwrap();
        assert_eq!(fixture.git(&["diff", &base, "HEAD"]), "");
        fixture.git(&["reset", "--hard", &new]);
        fixture.action("delete", &captured, "", "").unwrap();
        assert_eq!(fixture.git(&["rev-parse", "HEAD"]), base);
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    }

    #[test]
    fn squash_and_fixup_preserve_descendant_tree_and_block_pending_operations() {
        let fixture = Fixture::new();
        fixture.commit("root", "base");
        let old = fixture.commit("older", "older");
        let new = fixture.commit("newer", "newer");
        let descendant = fixture.commit("descendant", "descendant");
        let tree = fixture.git(&["rev-parse", "HEAD^{tree}"]);
        let range = format!("{new},{old}");
        let captured = fixture.capture(&range);
        let draft = fixture.action("message", &range, "", "").unwrap();
        assert!(draft.find("older").unwrap() < draft.find("newer").unwrap());
        assert_eq!(draft.matches("message body").count(), 2);
        fixture.file(".git/MERGE_HEAD", &new);
        assert!(
            fixture
                .action("squash", &captured, "", &draft)
                .unwrap_err()
                .contains("existing Git operation")
        );
        std::fs::remove_file(fixture.0.join(".git/MERGE_HEAD")).unwrap();
        assert!(
            fixture
                .action("squash", &captured, "", &"a".repeat(8193))
                .is_err()
        );
        fixture
            .action("squash", &captured, "", "Combined\n\nFull message")
            .unwrap();
        assert_eq!(
            fixture.git(&["log", "-1", "--format=%B", "HEAD^"]),
            "Combined\n\nFull message"
        );
        assert_eq!(
            fixture.git(&["log", "-1", "--format=%B"]),
            "descendant\n\nmessage body"
        );
        assert_eq!(fixture.git(&["rev-parse", "HEAD^{tree}"]), tree);
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");
        fixture.git(&["reset", "--hard", &descendant]);
        fixture.action("fixup", &captured, "", "").unwrap();
        assert_eq!(
            fixture.git(&["log", "-1", "--format=%B", "HEAD^"]),
            "older\n\nmessage body"
        );
        assert_eq!(fixture.git(&["rev-parse", "HEAD^{tree}"]), tree);
        assert_eq!(fixture.git(&["status", "--porcelain"]), "");
    }
}

#[cfg(test)]
#[path = "tests/commit_actions.rs"]
mod ported_tests;
