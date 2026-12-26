//! Paths dragged from the Explorer or Finder onto a terminal.

use super::Pane;
use crate::explorer::DraggedPath;
use gpui::{Context, ExternalPaths, Window};
use std::{path::PathBuf, sync::atomic::Ordering};

/// A path as one shell word, left bare when nothing in it is special.
fn word(path: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_./~@%+=:,-".contains(c);
    if !path.is_empty() && path.chars().all(safe) {
        path.to_owned()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

/// The quote still open at the end of `prefix`.
fn open_quote(prefix: &str) -> Option<char> {
    let mut quote = None;
    let mut letters = prefix.chars();
    while let Some(c) = letters.next() {
        match quote {
            Some(open) if c == open => quote = None,
            _ if c == '\\' && quote != Some('\'') => {
                letters.next();
            }
            None if c == '"' || c == '\'' => quote = Some(c),
            _ => {}
        }
    }
    quote
}

/// Keep dropped names literal, also when the caret is inside a quoted argument.
fn dropped_text(paths: &[PathBuf], prefix: &str) -> Option<String> {
    let words: Option<Vec<String>> = paths
        .iter()
        .map(|path| {
            path.to_str()
                .filter(|text| !text.chars().any(char::is_control))
                .map(word)
        })
        .collect();
    let words = words.filter(|words| !words.is_empty() && words.len() <= 256)?;
    let quote = open_quote(prefix).map(String::from).unwrap_or_default();
    Some(format!("{quote}{}{quote}", words.join(" ")))
}

impl Pane {
    pub(super) fn drop_paths(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let composer = self.composer_ready();
        let draft = self.composer.read(cx).value().to_string();
        let cursor = self.composer.read(cx).cursor();
        let prefix = if composer {
            draft.get(..cursor).unwrap_or_default()
        } else {
            ""
        };
        let Some(text) = dropped_text(paths, prefix) else {
            return;
        };
        if composer {
            self.compose(&text, window, cx);
        } else {
            // A running program or the shell's own prompt gets it as a paste.
            self.typed(cx);
            self.input_busy = !self.terminal.paste(&text);
        }
    }

    /// Finder drops attach to an agent; otherwise their paths are inserted.
    pub(super) fn drop_external(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.attach_paths(paths.paths(), cx) {
            if self.in_ssh() {
                // The server cannot read this Mac's paths.
                self.upload_files(paths.paths(), window.window_handle(), cx);
            } else {
                self.drop_paths(paths.paths(), window, cx);
            }
        }
    }

    pub(super) fn drop_explorer(
        &mut self,
        dragged: &DraggedPath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if dragged.scope.load(Ordering::Acquire) {
            return;
        }
        match &dragged.remote {
            // A running program on the same connection and folder takes it too.
            Some(source)
                if self
                    .remote_tools()
                    .is_some_and(|now| now.same_directory(source)) => {}
            None if !self.in_ssh() => {}
            _ => return,
        }
        self.drop_paths(&[PathBuf::from(&dragged.path)], window, cx);
    }
}

#[cfg(test)]
mod tests {
    // Not `*`: GPUI's prelude has its own `test`.
    use super::dropped_text;
    use std::path::PathBuf;

    #[test]
    fn quotes_only_what_needs_it() {
        let paths = [PathBuf::from("/a/b.txt"), PathBuf::from("/a/it's here")];
        assert_eq!(
            dropped_text(&paths, "cat ").unwrap(),
            "/a/b.txt '/a/it'\\''s here'"
        );
        assert_eq!(dropped_text(&paths[..1], "cat \"").unwrap(), "\"/a/b.txt\"");
    }
}
