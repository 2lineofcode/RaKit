use super::{RemoteTarget, files::parse_directory, valid_absolute_path};
use crate::{explorer, remote_history};
use std::sync::atomic::AtomicBool;

impl RemoteTarget {
    /// Names in any absolute folder of the server, following links.
    pub fn completion_files(
        &self,
        path: &str,
        stop: &AtomicBool,
    ) -> Result<explorer::Directory, String> {
        if !valid_absolute_path(path) {
            return Err("Invalid SSH completion path.".into());
        }
        parse_directory(path, &self.read("names", &[path], stop)?)
    }

    /// The first of `paths` that is a Makefile under the current folder.
    pub(crate) fn completion_makefile(
        &self,
        paths: &[String],
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, String> {
        let paths: Vec<_> = paths.iter().map(String::as_str).collect();
        self.read("makefile", &paths, stop)
    }

    /// The server user's `~/.ssh/config`, empty when there is none.
    pub(crate) fn completion_ssh_config(&self, stop: &AtomicBool) -> Result<String, String> {
        self.text("ssh-config", &[], stop)
    }

    /// Git's `alias.*` settings as NUL-separated records.
    pub(crate) fn completion_aliases(&self, stop: &AtomicBool) -> Result<String, String> {
        self.text("aliases", &[], stop)
    }

    pub(crate) fn completion_refs(
        &self,
        revisions: bool,
        stop: &AtomicBool,
    ) -> Result<String, String> {
        self.text("refs", &[if revisions { "all" } else { "branches" }], stop)
    }

    /// Commands from the server's history file, oldest first. Nothing is written.
    pub fn history(&self, stop: &AtomicBool) -> Result<Vec<String>, String> {
        let Some((zsh, file)) = self.terminal.shell_context().remote_history else {
            return Ok(Vec::new());
        };
        let bytes = self.read("history", &[&file], stop)?;
        let trimmed = bytes.len() >= remote_history::TAIL_BYTES;
        let format = if zsh {
            remote_history::Format::Zsh
        } else {
            remote_history::Format::Bash
        };
        Ok(remote_history::parse_tail(bytes, format, trimmed))
    }
}
