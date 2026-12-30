use super::{
    tokens::{path_of, path_word, word},
    *,
};
use crate::pane::blocks::HoveredPath;

/// The absolute server path a word names, with `.` and `..` resolved by name.
pub(super) fn remote_path(token: &str, cwd: Option<&str>, home: &str) -> Option<PathBuf> {
    let joined = if token == "~" || token.starts_with("~/") {
        if home.is_empty() {
            return None;
        }
        PathBuf::from(home).join(token[1..].trim_start_matches('/'))
    } else {
        PathBuf::from(cwd?).join(token)
    };
    let mut path = PathBuf::new();
    for part in joined.components() {
        match part {
            std::path::Component::ParentDir => {
                path.pop();
            }
            std::path::Component::CurDir => {}
            part => path.push(part),
        }
    }
    let text = path.to_str()?;
    (path.is_absolute() && text.len() <= 8192 && !text.chars().any(char::is_control))
        .then_some(path)
}

impl Pane {
    /// The word a path could be at `at`; none between words or on a web link.
    pub(in crate::pane) fn path_word(&self, at: Pos) -> Option<Range<usize>> {
        let block = self.history.blocks.iter().find(|b| b.id == at.block)?;
        path_word(line_text(block, at.part, at.line), at.byte)
    }

    /// Track the pointer so a file or folder name under it looks clickable.
    pub(in crate::pane) fn hover_path(&mut self, at: Option<Pos>, cx: &mut Context<Self>) {
        let next = at.and_then(|at| {
            Some(HoveredPath {
                block: at.block,
                line: at.line,
                word: self.path_word(at)?,
                exists: false,
            })
        });
        let same = match (&self.history.hovered_path, &next) {
            (Some(old), Some(new)) => {
                (old.block, old.line, &old.word) == (new.block, new.line, &new.word)
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.history.hovered_path = next;
        self.history.hover_probe = None;
        self.history
            .hover_stop
            .store(true, std::sync::atomic::Ordering::Release);
        self.history.hover_stop = Default::default();
        cx.notify();
        let Some(at) = at else {
            return;
        };
        let remote = self
            .history
            .blocks
            .iter()
            .any(|block| block.id == at.block && block.remote_session != 0);
        if !remote {
            return self.probe_hover(at, cx);
        }
        // Asking the server waits until the pointer rests; a new word drops the wait.
        self.history.hover_probe = Some(cx.spawn(async move |pane, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(150))
                .await;
            let _ = pane.update(cx, |pane, cx| pane.probe_hover(at, cx));
        }));
    }

    fn probe_hover(&mut self, at: Pos, cx: &mut Context<Self>) {
        let stop = self.history.hover_stop.clone();
        self.with_path(at, stop, cx, move |pane, _, cx| {
            if let Some(path) = &mut pane.history.hovered_path
                && (path.block, path.line) == (at.block, at.line)
                && path.word.contains(&at.byte)
            {
                path.exists = true;
                cx.notify();
            }
        });
    }

    /// Run `then` with the file or folder named under `at`, if there is one.
    pub(in crate::pane) fn with_path(
        &mut self,
        at: Pos,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Found, &mut Context<Self>) + 'static,
    ) {
        let Some(block) = self.history.blocks.iter().find(|b| b.id == at.block) else {
            return;
        };
        let session = block.remote_session;
        let text = line_text(block, at.part, at.line);
        let token = path_of(&text[word(text, at.byte)]).to_owned();
        if token.is_empty() {
            return;
        }
        let cwd = block.cwd.clone();
        // The check reads the disk or asks the server, so it stays off the main thread.
        let found = if session == 0 {
            let Some(cwd) = cwd else {
                return;
            };
            cx.background_spawn(async move {
                let path = match token.strip_prefix("~/") {
                    Some(rest) => PathBuf::from(std::env::var_os("HOME")?).join(rest),
                    None => PathBuf::from(cwd).join(token),
                };
                path.exists().then(|| Found {
                    folder: path.is_dir(),
                    path,
                    session,
                })
            })
        } else {
            let shell = self.terminal.shell_context();
            // Another connection's paths cannot be asked about.
            let Some(target) = self
                .remote_tools()
                .filter(|_| shell.remote_session == session)
            else {
                return;
            };
            let home = self
                .history
                .home(at.block)
                .unwrap_or(&shell.remote_catalog.home);
            let Some(path) = remote_path(&token, cwd.as_deref(), home) else {
                return;
            };
            cx.background_spawn(async move {
                let folder = match (path.parent(), path.file_name()) {
                    (Some(parent), Some(name)) => {
                        let listing = target.completion_files(parent.to_str()?, &stop).ok()?;
                        let name = name.to_str()?;
                        listing.entries.iter().find(|e| e.name == name)?.is_dir
                    }
                    // Only the root has no name.
                    _ => true,
                };
                Some(Found {
                    path,
                    folder,
                    session,
                })
            })
        };
        cx.spawn(async move |pane, cx| {
            if let Some(found) = found.await {
                let _ = pane.update(cx, |pane, cx| then(pane, found, cx));
            }
        })
        .detach();
    }
}
