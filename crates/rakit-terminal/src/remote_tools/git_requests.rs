use super::{RemoteTarget, valid_absolute_path};
use crate::git::{self, Change};
use std::sync::atomic::AtomicBool;

impl RemoteTarget {
    pub(crate) fn git_read(
        &self,
        cwd: Option<&str>,
        args: &[&str],
        stop: &AtomicBool,
    ) -> Result<String, String> {
        let cwd = cwd.unwrap_or(&self.cwd);
        if !valid_absolute_path(cwd) {
            return Err("Invalid remote Git working directory.".into());
        }
        let mut params = vec![cwd];
        params.extend_from_slice(args);
        String::from_utf8(self.invoke(
            "sh",
            r#"cd -- "$1" || exit 1
shift
LC_ALL=C git --no-pager --no-optional-locks --literal-pathspecs -c core.fsmonitor=false "$@""#,
            &params,
            &[],
            false,
            stop,
        )?)
        .map_err(|_| "The SSH Git response is not UTF-8.".into())
    }

    fn git_write(
        &self,
        script: &str,
        args: &[&str],
        input: &[u8],
        stop: &AtomicBool,
    ) -> Result<String, String> {
        let mut params = vec![&*self.cwd];
        params.extend_from_slice(args);
        String::from_utf8(self.invoke("bash", script, &params, input, true, stop)?)
            .map_err(|_| "The SSH Git response is not UTF-8.".into())
    }

    pub fn change_index(
        &self,
        action: &str,
        files: &[git::DiscardFile],
        message: &str,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        let request = git::changes::payload(action, files, message)?;
        let _write = self
            .terminal
            .shared
            .remote_git_write
            .try_lock()
            .map_err(|_| "Another SSH Git action is running.")?;
        let text = self.git_write(
            concat!(
                include_str!("../git/changes.sh"),
                "
",
                r#"
cd -- "$1" || exit 1
export LC_ALL=C
umask 077
work=$(mktemp -d "${TMPDIR:-/tmp}/rakit-git.XXXXXXXX") || exit 1
trap 'rm -rf -- "$work"' EXIT
git_path=$(type -P git) || exit 1
_rakit_git_changes "$git_path" "$work"
"#
            ),
            &[],
            &request,
            stop,
        )?;
        git::changes::result(&text, action)
    }

    pub fn branch_action(
        &self,
        request: serde_json::Value,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        let request: git::branch_actions::Request =
            serde_json::from_value(request).map_err(|_| "Invalid Git branch action.")?;
        let action = request.fragment()?;
        let _write = self
            .terminal
            .shared
            .remote_git_write
            .try_lock()
            .map_err(|_| "Another SSH Git action is running.")?;
        let result = self.git_write(
            concat!(
                include_str!("../git/branch_actions.sh"),
                "
",
                r#"
cd -- "$1" || exit 1
export LC_ALL=C
git_path=$(type -P git) || exit 1
_rakit_git_branch_action "$2"
"#
            ),
            &[&action],
            &[],
            stop,
        );
        if result.is_err()
            && request.action == "merge"
            && self
                .git_changes(stop)
                .is_ok_and(|changes| changes.iter().any(|file| file.group == "conflicts"))
        {
            return Err(git::branch_actions::MERGE_CONFLICT.into());
        }
        git::branch_actions::remote_result(&result?)
    }

    pub fn commit_action(
        &self,
        action: &str,
        hash: &str,
        name: &str,
        mode: &str,
        message: &str,
        stop: &AtomicBool,
    ) -> Result<String, String> {
        let _write = self
            .terminal
            .shared
            .remote_git_write
            .try_lock()
            .map_err(|_| "Another SSH Git action is running.")?;
        git::commit_action_with(action, hash, name, mode, message, |payload, message| {
            self.git_write(
                concat!(
                    include_str!("../git/commit_actions.sh"),
                    "
",
                    r#"
cd -- "$1" || exit 1
export LC_ALL=C GIT_TERMINAL_PROMPT=0 RAKIT_COMMIT_MESSAGE_HEX="$3"
umask 077
work=$(mktemp -d "${TMPDIR:-/tmp}/rakit-git.XXXXXXXX") || exit 1
trap 'rm -rf -- "$work"' EXIT
git_path=$(type -P git) || exit 1
_rakit_commit_action "$2" "$git_path" "$work"
"#
                ),
                &[payload, &git::commit_actions::hex_message(message)],
                &[],
                stop,
            )
        })
    }

    pub fn git_changes(&self, stop: &AtomicBool) -> Result<Vec<Change>, String> {
        let text = self.text("changes", &[], stop)?;
        Ok(git::status::parse(&text)?.changes)
    }

    pub fn git_summary(&self, stop: &AtomicBool) -> Result<git::Summary, String> {
        let mut summary = git::summary::remote(&self.text("summary", &[], stop)?)?;
        summary.lines = self
            .git_read(
                None,
                &[
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-relative",
                    "--no-renames",
                    "--ignore-submodules=all",
                    "--numstat",
                    "-z",
                    "HEAD",
                    "--",
                ],
                stop,
            )
            .and_then(|text| git::summary::line_counts(&text))
            .ok();
        if !self.is_current() {
            return Err("The SSH session or prompt changed.".into());
        }
        Ok(summary)
    }

    pub fn git_branch(&self, stop: &AtomicBool) -> Result<String, String> {
        let text = self.text("branch", &[], stop)?;
        let branch = text.trim_end_matches('\n');
        if branch.is_empty() || branch.len() > 256 || branch.chars().any(char::is_control) {
            return Err("Unsupported Git reference.".into());
        }
        Ok(branch.to_owned())
    }

    pub fn git_diff(&self, path: &str, group: &str, stop: &AtomicBool) -> Result<String, String> {
        if !git::valid_path(path) || !matches!(group, "staged" | "modified") {
            return Err("Diff preview is unavailable for this file.".into());
        }
        let changes = self.git_changes(stop)?;
        let change = changes
            .iter()
            .find(|change| change.path == path && change.group == group)
            .ok_or("Git changes have changed. Refresh the list.")?;
        self.text(
            "diff",
            &[group, path, change.original.as_deref().unwrap_or("")],
            stop,
        )
    }

    /// [`git::file::contents`] on the server.
    pub fn git_contents(
        &self,
        path: &str,
        group: &str,
        stop: &AtomicBool,
    ) -> Result<String, String> {
        if !git::valid_path(path) || !matches!(group, "staged" | "modified") {
            return Err("File preview is unavailable for this file.".into());
        }
        // The script reads the working file under the name it uses for new files.
        let source = if group == "staged" {
            "staged"
        } else {
            "untracked"
        };
        let text = self.text("git-file", &[source, path], stop)?;
        if text.len() > 256 * 1024 {
            return Err("File preview is limited to 256 KiB.".into());
        }
        Ok(text)
    }

    /// [`git::staging::hunk`] on the server.
    pub fn stage_hunk(
        &self,
        path: &str,
        group: &str,
        hunk: &str,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        let patch = git::staging::hunk_patch(&self.git_diff(path, group, stop)?, hunk)?;
        let _write = self
            .terminal
            .shared
            .remote_git_write
            .try_lock()
            .map_err(|_| "Another SSH Git action is running.")?;
        self.git_write(
            r#"cd -- "$1" || exit 1
export LC_ALL=C
root=$(git rev-parse --show-toplevel) && cd -- "$root" || exit 1
if [ "$2" = staged ]; then set -- --reverse; else set --; fi
git --no-pager -c core.fsmonitor=false apply --cached --whitespace=nowarn "$@" -"#,
            &[group],
            patch.as_bytes(),
            stop,
        )?;
        Ok(())
    }

    pub fn git_file(&self, path: &str, group: &str, stop: &AtomicBool) -> Result<String, String> {
        if !git::valid_path(path) || !matches!(group, "untracked" | "staged") {
            return Err("File preview is unavailable for this file.".into());
        }
        if !self.git_changes(stop)?.iter().any(|change| {
            change.path == path
                && change.group == group
                && (group == "untracked" || change.status == "Added")
        }) {
            return Err("Git changes have changed. Refresh the list.".into());
        }
        git::file::validate_preview(self.text("git-file", &[group, path], stop)?)
    }
}
