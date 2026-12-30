//! Movable file panes with tabbed editors, rendered Markdown and images.

mod group;
mod header;
mod images;
mod loading;
mod render;
mod saving;
mod tabs;
#[cfg(test)]
mod tests;
pub(crate) use group::PreviewGroup;
pub(crate) use images::extensions as markdown_extensions;

use crate::agent_send::{self, Host};
use crate::prefs::ui_text;

use crate::{
    dropdown::{Dropdown, Picked},
    explorer::view::file_icon,
    prefs::Prefs,
    ui::{self, icon_button},
    workspace::{ClosePane, FocusComposer, SaveCommand},
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    input::{Editor, EditorState, FoldRange},
    text::TextView,
};
use rakit_core::i18n::{t, tf};
use rakit_core::theme::Theme;
use rakit_terminal::{RemoteTarget, explorer};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Fraction of the parent split occupied by the file pane.
pub(crate) const SHARE: f32 = 0.45;
const SHARES: (f32, f32) = (0.2, 0.8);
fn image_format(extension: &str) -> Option<ImageFormat> {
    Some(match extension.to_ascii_lowercase().as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "gif" => ImageFormat::Gif,
        "webp" => ImageFormat::Webp,
        "bmp" => ImageFormat::Bmp,
        "ico" => ImageFormat::Ico,
        "svg" => ImageFormat::Svg,
        _ => return None,
    })
}
const CHANGED: &str = "File changed on disk. Reopen the preview before saving.";

#[derive(Clone)]
pub enum Event {
    TabSelected(String),
    Saved,
    /// A selection for the CLI agent's input.
    SendToAgent(Host, String),
}

#[derive(Clone)]
enum Source {
    Local(String),
    Remote(RemoteTarget),
}

impl Source {
    fn key(&self, path: &str) -> String {
        match self {
            Self::Local(_) => path.into(),
            Self::Remote(target) => target.draft_key(path),
        }
    }

    fn preview(&self, path: &str, stop: &AtomicBool) -> Result<explorer::Preview, String> {
        match self {
            Self::Local(root) => explorer::preview(root, path),
            Self::Remote(target) if target.idle() => target.preview(path, stop),
            Self::Remote(_) => Err("Wait for the SSH shell to return to its prompt.".into()),
        }
    }
}

struct Open {
    source: Source,
    path: String,
    /// The text on disk when it was read, used to detect outside changes.
    original: String,
    editable: bool,
    image: bool,
    /// A picture's bytes, when it is not a file on this Mac.
    picture: Option<Arc<Image>>,
    markdown: bool,
    /// Polls the file for changes made elsewhere.
    _watch: Task<()>,
}

#[derive(Clone)]
pub(crate) struct DraggedFileTab {
    pub owner: EntityId,
    pub whole: bool,
    key: String,
    label: String,
    icon: (&'static str, u32),
    dirty: bool,
}

impl Render for DraggedFileTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        ui::document_tab(
            0,
            self.label.clone(),
            self.icon,
            true,
            self.dirty,
            div().id("drag-placeholder"),
            theme,
        )
        .bg(rgb(theme.surface))
        .text_size(ui_text(12.))
    }
}

struct FileTab {
    source: Source,
    path: String,
    key: String,
    editor: Option<Entity<EditorState>>,
    save_error: Option<String>,
    rendered: bool,
}

pub struct FilePreview {
    tabs: Vec<FileTab>,
    tab_scroll: ScrollHandle,
    tab_menu: Option<Entity<Dropdown>>,
    open: Option<Open>,
    restoring: bool,
    editor_watch: Option<Subscription>,
    editor: Option<Entity<EditorState>>,
    active: bool,
    primary: bool,
    /// Unsaved edits of files that were left: path to the text they were made on, and theirs.
    drafts: HashMap<String, (String, String)>,
    rendered: bool,
    actual_size: bool,
    pub(crate) expanded: bool,
    pub(crate) share: f32,
    saving: HashSet<String>,
    error: Option<String>,
    focus: FocusHandle,
    /// Counts opens, so a slow read cannot replace a newer one.
    request: u64,
    remote_read: Option<Arc<AtomicBool>>,
    refresh_pending: bool,
    /// Where the CLI agent that would take a selection runs, when there is one.
    pub agent: Option<Host>,
}

impl Drop for FilePreview {
    fn drop(&mut self) {
        self.cancel_remote_read();
    }
}

impl EventEmitter<Event> for FilePreview {}

pub(crate) fn language(name: &str) -> &'static str {
    let name = name.to_ascii_lowercase();
    if name == "makefile" || name.ends_with(".mk") {
        return "make";
    }
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    match extension {
        "rs" => "rust",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "json" | "jsonc" | "jsonl" => "json",
        "toml" => "toml",
        "yml" | "yaml" => "yaml",
        "md" | "markdown" | "mdx" => "markdown",
        "sh" | "bash" | "zsh" | "zshrc" | "zshenv" | "zprofile" | "bashrc" | "profile" => "bash",
        "py" => "python",
        "go" => "go",
        "c" | "h" => "c",
        "css" => "css",
        "html" | "htm" => "html",
        "java" => "java",
        "sql" => "sql",
        "diff" | "patch" => "diff",
        _ => "text",
    }
}

impl FilePreview {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            tabs: Vec::new(),
            tab_scroll: ScrollHandle::new(),
            tab_menu: None,
            open: None,
            restoring: false,
            editor_watch: None,
            editor: None,
            active: false,
            primary: true,
            drafts: HashMap::new(),
            rendered: true,
            actual_size: false,
            expanded: false,
            share: SHARE,
            saving: HashSet::new(),
            error: None,
            focus: cx.focus_handle(),
            request: 0,
            remote_read: None,
            refresh_pending: false,
            agent: None,
        }
    }

    /// The file on show.
    pub fn path(&self) -> Option<String> {
        self.open.as_ref().map(|open| open.path.clone())
    }

    fn text(&self, cx: &App) -> Option<String> {
        self.editor
            .as_ref()
            .map(|editor| editor.read(cx).value().to_string())
    }

    fn dirty(&self, cx: &App) -> bool {
        self.open
            .as_ref()
            .is_some_and(|open| self.text(cx).is_some_and(|text| text != open.original))
    }

    pub fn has_drafts(&self, cx: &App) -> bool {
        !self.saving.is_empty() || !self.drafts.is_empty() || self.dirty(cx)
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    pub fn input_focus(&self, cx: &App) -> Option<FocusHandle> {
        (self.active && self.primary).then(|| match (&self.editor, &self.open) {
            (Some(editor), Some(open)) if !(open.markdown && self.rendered) => {
                editor.focus_handle(cx)
            }
            _ => self.focus.clone(),
        })
    }

    fn focus_body(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self.input_focus(cx) {
            focus.focus(window, cx);
        }
    }

    fn set_rendered(&mut self, rendered: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.rendered = rendered;
        self.focus_body(window, cx);
        cx.notify();
    }

    /// Show the terminals again.
    pub fn restore(&mut self, cx: &mut Context<Self>) {
        self.expanded = false;
        cx.notify();
    }

    pub fn send_failed(&mut self, error: &str, cx: &mut Context<Self>) {
        self.error = Some(error.into());
        cx.notify();
    }
}

/// Show just enough of the parent path to distinguish matching file names.
fn distinguishing_folder<'a>(path: &'a str, paths: impl Iterator<Item = &'a str>) -> &'a str {
    let mut depth = 1;
    for other in paths.filter(|other| *other != path) {
        let shared = path
            .rsplit('/')
            .zip(other.rsplit('/'))
            .take_while(|(a, b)| a == b)
            .count();
        depth = depth.max(shared);
    }
    let parent = path.rsplit_once('/').map_or("", |(dir, _)| dir);
    if parent.is_empty() {
        return "/";
    }
    parent
        .rmatch_indices('/')
        .nth(depth - 1)
        .map_or(parent, |(i, _)| &parent[i + 1..])
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The 1-indexed first and last lines of a byte range, both inclusive.
fn selected_lines(text: &str, range: std::ops::Range<usize>) -> Option<(usize, usize)> {
    let selected = text.get(range.clone())?;
    let line = |to: &str| to.matches('\n').count();
    let start = line(text.get(..range.start)?) + 1;
    // A final newline ends the last line rather than selecting the next one.
    let end = start + line(selected.strip_suffix('\n').unwrap_or(selected));
    Some((start, end))
}

fn enclosing_fold(folds: &[FoldRange], line: usize) -> Option<usize> {
    folds
        .iter()
        .filter(|range| range.start_line <= line && line < range.end_line)
        .map(|range| range.start_line)
        .max()
}
