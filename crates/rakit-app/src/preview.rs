//! The file preview docked right of the terminals, as in RaKit: rendered Markdown
//! or an editor with line numbers, and images.

mod images;
pub(crate) use images::extensions as markdown_extensions;

use crate::agent_send::{self, Host};
use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::ui::{HandleLine, resize_handle};
use crate::{
    explorer::view::file_icon,
    icons::{icon, icon_button},
    prefs::Prefs,
    workspace::{ClosePane, FocusComposer, SaveCommand},
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    input::{Editor, EditorState, FoldRange},
    text::TextView,
};
use rakit_core::i18n::t;
use rakit_core::theme::Theme;
use rakit_terminal::{RemoteTarget, explorer};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Width of the dock as a share of the row, and its limits.
const SHARE: f32 = 0.45;
const SHARES: (f32, f32) = (0.25, 0.75);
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

pub enum Event {
    Saved,
    /// A selection for the CLI agent's input.
    SendToAgent(Host, String),
}

/// The handle on the left edge, while it is dragged.
struct Divider;

impl Render for Divider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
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

pub struct FilePreview {
    open: Option<Open>,
    restored: Option<crate::workspace::state::Preview>,
    editor: Option<Entity<EditorState>>,
    active: bool,
    hidden: bool,
    /// Unsaved edits of files that were left: path to the text they were made on, and theirs.
    drafts: HashMap<String, (String, String)>,
    rendered: bool,
    actual_size: bool,
    expanded: bool,
    share: f32,
    saving: bool,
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

fn language(name: &str) -> &'static str {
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
            open: None,
            restored: None,
            editor: None,
            active: false,
            hidden: false,
            drafts: HashMap::new(),
            rendered: true,
            actual_size: false,
            expanded: false,
            share: SHARE,
            saving: false,
            error: None,
            focus: cx.focus_handle(),
            request: 0,
            remote_read: None,
            refresh_pending: false,
            agent: None,
        }
    }

    pub(crate) fn saved_view(&self) -> Option<crate::workspace::state::Preview> {
        if let Some(saved) = &self.restored {
            return Some(saved.clone());
        }
        let open = self.open.as_ref()?;
        let Source::Local(root) = &open.source else {
            return None;
        };
        Some(crate::workspace::state::Preview {
            root: root.clone(), path: open.path.clone(), hidden: self.hidden,
            expanded: self.expanded, rendered: self.rendered, actual_size: self.actual_size,
            share: self.share,
        })
    }

    pub(crate) fn restore_view(
        &mut self,
        saved: crate::workspace::state::Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !std::path::Path::new(&saved.root).is_absolute() {
            return;
        }
        let focus = window.focused(cx);
        self.open(saved.root.clone(), saved.path.clone(), window, cx);
        self.restored = Some(saved);
        if self.open.is_some() {
            self.apply_restored();
        }
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
    }

    fn apply_restored(&mut self) -> bool {
        let Some(saved) = self.restored.take() else {
            return false;
        };
        self.hidden = saved.hidden;
        self.expanded = saved.expanded;
        self.rendered = saved.rendered;
        self.actual_size = saved.actual_size;
        self.share = saved.share.clamp(SHARES.0, SHARES.1);
        true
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
        self.open.as_ref().is_some_and(|open| {
            open.editable && self.text(cx).is_some_and(|text| text != open.original)
        })
    }

    /// The handle in the gap before the docked card; the workspace places it.
    pub(crate) fn handle(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        (self.docked() && !self.expanded).then(|| {
            let theme = Prefs::get(cx).theme;
            crate::ui::between_cards(resize_handle(
                "preview-resize",
                Axis::Horizontal,
                HandleLine::Gap,
                false,
                theme,
            ))
            .on_drag(Divider, |_, _, _, cx| cx.new(|_| Divider))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.share = SHARE;
                    cx.notify();
                }
            }))
        })
    }

    /// Width of the docked preview as a share of the row.
    pub fn share(&self) -> f32 {
        self.share
    }

    /// Keep unsaved edits before another file takes the dock.
    /// Whether the dock takes a place in the window.
    pub fn docked(&self) -> bool {
        !self.hidden && self.open.is_some()
    }

    pub fn covers_terminal(&self) -> bool {
        self.expanded && !self.hidden && self.open.is_some()
    }

    pub fn toggle_visible(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.open.is_none() {
            return false;
        }
        self.hidden = !self.hidden;
        self.focus_body(window, cx);
        cx.notify();
        !self.hidden
    }

    pub fn has_drafts(&self, cx: &App) -> bool {
        !self.drafts.is_empty() || self.dirty(cx)
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    fn stash(&mut self, cx: &App) {
        if self.dirty(cx)
            && let Some(open) = &self.open
            && let Some(text) = self.text(cx)
        {
            self.drafts
                .insert(open.source.key(&open.path), (open.original.clone(), text));
        }
    }

    pub fn open(
        &mut self,
        root: String,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restored = None;
        self.hidden = false;
        cx.notify();
        if self.open.as_ref().is_some_and(|open| {
            matches!(&open.source, Source::Local(current) if current == &root) && open.path == path
        }) {
            return self.focus_body(window, cx);
        }
        self.cancel_remote_read();
        self.stash(cx);
        self.release_picture(cx);
        self.request += 1;
        let request = self.request;
        let name = file_name(&path);
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        if image_format(extension).is_some() {
            self.editor = None;
            self.error = None;
            self.actual_size = false;
            self.open = Some(Open {
                source: Source::Local(root),
                path,
                original: String::new(),
                editable: false,
                image: true,
                picture: None,
                markdown: false,
                _watch: Task::ready(()),
            });
            self.focus_body(window, cx);
            cx.notify();
            return;
        }
        let (base, target) = (root.clone(), path.clone());
        let job = cx.background_spawn(async move { explorer::preview(&base, &target) });
        cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.request != request {
                    return;
                }
                this.stash(cx);
                match read {
                    Ok(read) => this.show(Source::Local(root), path, read, window, cx),
                    Err(error) => {
                        // An unreadable file still says why, under its own name.
                        this.editor = None;
                        this.error = Some(error);
                        this.open = Some(Open {
                            source: Source::Local(root),
                            path,
                            original: String::new(),
                            editable: false,
                            image: false,
                            picture: None,
                            markdown: false,
                            _watch: Task::ready(()),
                        });
                        this.apply_restored();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn clear_scope(&mut self, cx: &mut Context<Self>) {
        self.stash(cx);
        self.discard(cx);
    }

    pub fn set_local_context(&mut self, cx: &mut Context<Self>) {
        if self
            .open
            .as_ref()
            .is_some_and(|open| matches!(open.source, Source::Remote(_)))
        {
            self.clear_scope(cx);
        }
    }

    pub fn matches_remote(&self, target: &RemoteTarget) -> bool {
        // A `cd` keeps the file open: it is still read from its own folder.
        self.open.as_ref().is_some_and(|open| {
            matches!(&open.source, Source::Remote(previous) if previous.same_connection(target))
        })
    }

    pub fn update_remote(
        &mut self,
        target: RemoteTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &mut self.open else { return };
        let target = match &open.source {
            Source::Remote(previous) if previous.same_connection(&target) => {
                target.rooted_at(previous)
            }
            _ => return,
        };
        if self.remote_read.is_some()
            && matches!(&open.source, Source::Remote(previous) if previous != &target)
        {
            let path = open.path.clone();
            self.cancel_remote_read();
            self.open = None;
            let hidden = self.hidden;
            self.open_remote(target, path, window, cx);
            self.hidden = hidden;
        } else {
            open.source = Source::Remote(target);
        }
    }

    pub fn open_remote(
        &mut self,
        remote: RemoteTarget,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restored = None;
        self.hidden = false;
        cx.notify();
        if self.open.as_ref().is_some_and(|open| {
            open.path == path
                && matches!(&open.source, Source::Remote(target) if target == &remote)
                && (self.editor.is_some() || self.remote_read.is_some() || open.picture.is_some())
        }) {
            return self.focus_body(window, cx);
        }
        self.stash(cx);
        self.release_picture(cx);
        self.cancel_remote_read();
        self.request += 1;
        let request = self.request;
        let stop = Arc::new(AtomicBool::new(false));
        self.remote_read = Some(stop.clone());
        self.editor = None;
        self.error = None;
        self.open = Some(Open {
            source: Source::Remote(remote.clone()),
            path: path.clone(),
            original: String::new(),
            editable: false,
            image: false,
            picture: None,
            markdown: false,
            _watch: Task::ready(()),
        });
        let name = file_name(&path);
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        if let Some(format) = image_format(extension) {
            self.read_picture(remote, path, format, request, stop, window, cx);
            return;
        }
        let source = Source::Remote(remote.clone());
        let target = path.clone();
        let read_source = source.clone();
        let job = cx.background_spawn(async move { read_source.preview(&target, &stop) });
        cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.request != request {
                    return;
                }
                this.remote_read = None;
                if !remote.is_current() {
                    this.discard(cx);
                    return;
                }
                match read {
                    Ok(read) => this.show(source, path, read, window, cx),
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        self.focus_body(window, cx);
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn read_picture(
        &mut self,
        remote: RemoteTarget,
        path: String,
        format: ImageFormat,
        request: u64,
        stop: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &mut self.open {
            open.image = true;
        }
        self.actual_size = false;
        let target = remote.clone();
        let job = cx.background_spawn(async move { target.image(&path, &stop) });
        cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            let _ = this.update(cx, |this, cx| {
                if this.request != request {
                    return;
                }
                this.remote_read = None;
                if !remote.is_current() {
                    this.discard(cx);
                    return;
                }
                match (read, &mut this.open) {
                    (Ok(bytes), Some(open)) => {
                        open.picture = Some(Arc::new(Image::from_bytes(format, bytes)));
                    }
                    (Err(error), Some(open)) => {
                        open.image = false;
                        this.error = Some(error);
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        self.focus_body(window, cx);
        cx.notify();
    }

    /// Let GPUI forget a picture that is no longer shown.
    fn release_picture(&mut self, cx: &mut App) {
        if let Some(picture) = self.open.as_mut().and_then(|open| open.picture.take()) {
            picture.remove_asset(cx);
        }
    }

    fn cancel_remote_read(&mut self) {
        if let Some(stop) = self.remote_read.take() {
            stop.store(true, Ordering::Release);
        }
    }

    fn show(
        &mut self,
        source: Source,
        path: String,
        read: explorer::Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = file_name(&path);
        let language = language(&name);
        let draft = self.drafts.remove(&source.key(&path));
        self.error = draft
            .as_ref()
            .filter(|(base, _)| *base != read.text)
            .map(|_| CHANGED.to_owned())
            .or_else(|| {
                read.truncated
                    .then(|| "Showing partial file contents.".into())
            });
        let (original, text) = draft.unwrap_or_else(|| (read.text.clone(), read.text));
        self.show_editor(&path, text, window, cx);
        let watch = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update_in(cx, |this, window, cx| this.refresh(window, cx))
                    .is_err()
                {
                    return;
                }
            }
        });
        self.open = Some(Open {
            source,
            path,
            original,
            editable: !read.truncated,
            image: false,
            picture: None,
            markdown: language == "markdown",
            _watch: watch,
        });
        self.rendered = true;
        if !self.apply_restored() {
            self.focus_body(window, cx);
        }
        cx.notify();
    }

    fn show_editor(
        &mut self,
        path: &str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language(&file_name(path)))
                .line_number(true)
                .folding(true)
                .searchable(true)
                .soft_wrap(false)
        });
        editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        self.editor = Some(editor);
    }

    pub fn input_focus(&self, cx: &App) -> Option<FocusHandle> {
        (self.active && !self.hidden).then(|| match (&self.editor, &self.open) {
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

    /// Take in changes made to the file elsewhere, unless there are edits to keep.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        if !self.active
            || self.hidden
            || self.saving
            || self.refresh_pending
            || open.image
            || matches!(&open.source, Source::Remote(target) if !target.idle())
        {
            return;
        }
        let source = open.source.clone();
        self.refresh_pending = true;
        let path = open.path.clone();
        let request = self.request;
        let target = path.clone();
        let job =
            cx.background_spawn(async move { source.preview(&target, &AtomicBool::new(false)) });
        cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.refresh_pending = false;
                let Ok(read) = read else { return };
                let dirty = this.dirty(cx);
                if this.request != request || this.saving {
                    return;
                }
                let Some(open) = this.open.as_mut().filter(|open| open.path == path) else {
                    return;
                };
                if read.text == open.original {
                    return;
                }
                if dirty {
                    this.error = Some(CHANGED.to_owned());
                } else {
                    open.original = read.text.clone();
                    open.editable = !read.truncated;
                    if let Some(editor) = &this.editor {
                        editor.update(cx, |editor, cx| editor.set_value(read.text, window, cx));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || !self.dirty(cx) {
            return;
        }
        let (Some(open), Some(text)) = (&self.open, self.text(cx)) else {
            return;
        };
        let source = open.source.clone();
        let key = source.key(&open.path);
        let (path, expected) = (open.path.clone(), open.original.clone());
        self.saving = true;
        self.error = None;
        let saved = text.clone();
        let target = path.clone();
        let request = self.request;
        let base = expected.clone();
        let job = cx.background_spawn(async move {
            match source {
                Source::Local(root) => explorer::save(&root, &target, &base, &text),
                Source::Remote(remote) => {
                    remote.save_file(&target, &base, &text, &AtomicBool::new(false))
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                if this.request != request {
                    if result.is_ok() {
                        Self::acknowledge_draft_save(&mut this.drafts, &key, &expected, saved);
                    }
                    return;
                }
                match result {
                    Ok(()) => {
                        if let Some(open) = this.open.as_mut().filter(|open| open.path == path) {
                            open.original = saved;
                        }
                        cx.emit(Event::Saved);
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn acknowledge_draft_save(
        drafts: &mut HashMap<String, (String, String)>,
        path: &str,
        expected: &str,
        saved: String,
    ) {
        if let Some((base, text)) = drafts.get_mut(path)
            && *base == expected
        {
            if *text == saved {
                drafts.remove(path);
            } else {
                *base = saved;
            }
        }
    }

    /// Close, asking first when edits would be lost.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty(cx) {
            return self.discard(cx);
        }
        let Some(open) = &self.open else {
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            "Discard unsaved changes?",
            Some(&file_name(&open.path)),
            &[t("Cancel"), "Discard"],
            cx,
        );
        let request = self.request;
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = this.update(cx, |this, cx| {
                    if this.request == request {
                        this.discard(cx);
                    }
                });
            }
        })
        .detach();
    }

    /// Forget a file that was renamed or moved to the Trash, unless it has edits.
    pub fn has_edits_under(&self, remote: Option<&RemoteTarget>, under: &str, cx: &App) -> bool {
        let key = remote.map_or_else(|| under.into(), |remote| remote.draft_key(under));
        let matches = |path: &str| Path::new(path).starts_with(&key);
        self.open.as_ref().is_some_and(|open| {
            matches(&open.source.key(&open.path)) && (self.saving || self.dirty(cx))
        }) || self.drafts.keys().any(|path| matches(path))
    }

    pub fn forget(&mut self, remote: Option<&RemoteTarget>, under: &str, cx: &mut Context<Self>) {
        let key = remote.map_or_else(|| under.into(), |remote| remote.draft_key(under));
        if self
            .open
            .as_ref()
            .is_some_and(|open| Path::new(&open.source.key(&open.path)).starts_with(&key))
        {
            self.discard(cx);
        }
        self.drafts
            .retain(|path, _| !Path::new(path).starts_with(&key));
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
        self.restored = None;
        self.release_picture(cx);
        self.cancel_remote_read();
        self.request += 1;
        self.open = None;
        self.editor = None;
        self.expanded = false;
        self.error = None;
        cx.notify();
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

    /// The selected source lines, when an agent can read this file.
    fn selected(&self, open: &Open, cx: &App) -> Option<(Host, String)> {
        if open.image || open.markdown && self.rendered {
            return None;
        }
        let (host, path) = match &open.source {
            Source::Local(root) => (
                None,
                Path::new(root)
                    .join(&open.path)
                    .into_os_string()
                    .into_string()
                    .ok()?,
            ),
            Source::Remote(target) => (Some(target.clone()), open.path.clone()),
        };
        if !agent_send::reaches(&host, self.agent.as_ref()?) || !agent_send::plain_path(&path) {
            return None;
        }
        let editor = self.editor.as_ref()?.read(cx);
        let range = editor.selected_range();
        if range.is_empty() {
            return None;
        }
        let text = editor.value();
        let (start, end) = selected_lines(&text, range.clone())?;
        let selected = text.get(range)?.trim_end_matches(['\r', '\n']);
        Some((host, agent_send::selection(&path, start, end, selected)))
    }

    fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        cx.notify();
    }

    fn header(&self, open: &Open, theme: Theme, cx: &mut Context<Self>) -> Div {
        let name = file_name(&open.path);
        let (glyph, tint) = file_icon(&name, theme);
        let dirty = self.dirty(cx);
        let mode = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .px(px(9.))
                .py(px(3.))
                .text_size(ui_text(11.))
                .cursor_pointer()
                .text_color(rgb(if on {
                    theme.accent_contrast
                } else {
                    theme.muted
                }))
                .when(on, |button| {
                    button
                        .bg(rgb(theme.accent))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .child(label)
        };
        let title = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon(glyph, 16., tint))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(name),
            )
            .when(!open.editable, |title| {
                title.child(
                    div()
                        .flex_none()
                        .text_size(ui_text(10.))
                        .text_color(rgb(theme.muted))
                        .child(if matches!(open.source, Source::Remote(_)) {
                            "SSH · Read-only"
                        } else {
                            t("Read-only")
                        }),
                )
            })
            .when(dirty, |title| title.child("•"));
        div()
            .flex_none()
            .h(px(39.))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(title)
            .when(open.markdown, |bar| {
                bar.child(
                    div()
                        .flex_none()
                        .flex()
                        .border_1()
                        .border_color(rgb(theme.control_border))
                        .rounded(px(4.))
                        .overflow_hidden()
                        .child(mode("preview-mode", t("Preview"), self.rendered).on_click(
                            cx.listener(|this, _, window, cx| this.set_rendered(true, window, cx)),
                        ))
                        .child(mode("raw-mode", t("Raw"), !self.rendered).on_click(
                            cx.listener(|this, _, window, cx| this.set_rendered(false, window, cx)),
                        )),
                )
            })
            .when_some(self.selected(open, cx), |bar, (host, text)| {
                bar.child(
                    icon_button("send-selection", "arrow-up", t("Send to agent"), theme)
                        .size(px(26.))
                        .bg(rgb(theme.accent_soft))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(Event::SendToAgent(host.clone(), text.clone()))
                        })),
                )
            })
            .when(open.editable, |bar| {
                bar.child(
                    div()
                        .id("save-preview")
                        .size(px(26.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .when(dirty, |button| {
                            button.bg(rgb(theme.accent_soft)).cursor_pointer()
                        })
                        .when(!dirty, |button| button.opacity(0.4))
                        .child(icon(
                            "save",
                            16.,
                            if dirty { theme.accent } else { theme.secondary },
                        ))
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                )
            })
            .child(
                icon_button(
                    "expand-preview",
                    if self.expanded {
                        "screen-normal"
                    } else {
                        "screen-full"
                    },
                    if self.expanded {
                        t("Restore preview")
                    } else {
                        t("Expand preview")
                    },
                    theme,
                )
                .size(px(26.))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_expanded(cx))),
            )
            .child(
                icon_button("close-preview", "x", t("Close preview"), theme)
                    .size(px(26.))
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
    }

    fn image(
        &self,
        open: &Open,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (picture, decoded) = match (&open.picture, &open.source) {
            (Some(picture), _) => (
                img(picture.clone()),
                picture.clone().use_render_image(window, cx),
            ),
            (None, Source::Local(_)) => {
                let path = PathBuf::from(&open.path);
                let decoded = window.use_asset::<ImgResourceLoader>(&path.clone().into(), cx);
                if let Some(Err(_)) = decoded {
                    return div()
                        .p(px(12.))
                        .child(t("Unsupported or invalid image."))
                        .into_any_element();
                }
                (img(path), decoded.and_then(Result::ok))
            }
            (None, Source::Remote(_)) => {
                return div()
                    .flex_1()
                    .p(px(12.))
                    .text_color(rgb(theme.muted))
                    .child(t("Loading…"))
                    .into_any_element();
            }
        };
        let view = |id: &'static str, label: &'static str, actual: bool| {
            let on = self.actual_size == actual;
            div()
                .id(id)
                .px(px(9.))
                .py(px(3.))
                .text_size(ui_text(11.))
                .cursor_pointer()
                .text_color(rgb(if on { theme.text } else { theme.muted }))
                .when(on, |button| button.bg(rgb(theme.control)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.actual_size = actual;
                    cx.notify();
                }))
        };
        let dimensions = decoded.map(|image| image.size(0));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.))
                    .p(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(ui_text(11.))
                            .text_color(rgb(theme.muted))
                            .children(
                                dimensions
                                    .map(|size| format!("{} × {} px", size.width.0, size.height.0)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .border_1()
                            .border_color(rgb(theme.control_border))
                            .rounded(px(4.))
                            .overflow_hidden()
                            .child(view("fit-image", t("Fit"), false))
                            .child(view("actual-image", "100%", true)),
                    ),
            )
            .child(
                div()
                    .id("image-body")
                    .flex_1()
                    .min_h_0()
                    .p(px(8.))
                    .map(|body| {
                        if self.actual_size {
                            body.overflow_scroll().child(picture.when_some(
                                dimensions,
                                |image, size| {
                                    image.w(px(size.width.0 as f32)).h(px(size.height.0 as f32))
                                },
                            ))
                        } else {
                            body.child(picture.size_full().object_fit(ObjectFit::ScaleDown))
                        }
                    }),
            )
            .into_any_element()
    }

    fn body(
        &self,
        open: &Open,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if open.image {
            return self.image(open, theme, window, cx);
        }
        let Some(editor) = &self.editor else {
            return div()
                .flex_1()
                .when(self.remote_read.is_some(), |body| {
                    body.p(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(t("Loading…"))
                })
                .into_any_element();
        };
        if open.markdown && self.rendered {
            let text = self.text(cx).unwrap_or_default();
            return div()
                .flex_1()
                .min_h_0()
                .px(px(24.))
                .py(px(18.))
                .text_size(ui_text(13.))
                .line_height(relative(1.6))
                .child(
                    TextView::markdown(("markdown-preview", self.request), text)
                        .markdown_extensions(images::extensions())
                        .selectable(true)
                        .scrollable(true)
                        // As RaKit: only web and mail addresses leave the app.
                        .on_link_click(|url, _, _, cx| {
                            let lower = url.to_ascii_lowercase();
                            if ["https://", "http://", "mailto:"]
                                .iter()
                                .any(|scheme| lower.starts_with(scheme))
                            {
                                cx.open_url(url);
                            }
                        }),
                )
                .into_any_element();
        }
        div()
            .flex_1()
            .min_h_0()
            .font_family(Prefs::get(cx).settings.font_family.clone())
            .text_size(Prefs::get(cx).font_size())
            .child(
                Editor::new(editor)
                    .appearance(false)
                    .bordered(false)
                    .readonly(!open.editable)
                    .h(relative(1.))
                    .aria_label(t("File preview")),
            )
            .into_any_element()
    }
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

impl Render for FilePreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.hidden {
            return div().into_any_element();
        }
        let theme = Prefs::get(cx).theme;
        let Some(open) = &self.open else {
            return div().into_any_element();
        };
        let header = self.header(open, theme, cx);
        let body = self.body(open, theme, window, cx);
        div()
            .id("file-preview")
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            // The workspace's card sets the docked width.
            .flex_1()
            .bg(Prefs::get(cx).surface_fill(theme.terminal.background))
            .border_color(rgb(theme.line))
            .text_color(rgb(theme.text))
            .text_size(ui_text(12.))
            .track_focus(&self.focus)
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Divider>, _, cx| {
                let width = event.bounds.size.width;
                let row = width / this.share;
                let wanted = event.bounds.right() - event.event.position.x;
                this.share = (wanted / row).clamp(SHARES.0, SHARES.1);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SaveCommand, window, cx| this.save(window, cx)))
            .on_action(cx.listener(|this, _: &FocusComposer, _, cx| this.toggle_expanded(cx)))
            .on_action(cx.listener(|this, _: &ClosePane, window, cx| this.close(window, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.modifiers.platform
                    && key.modifiers.alt
                    && !key.modifiers.shift
                    && !key.modifiers.control
                    && matches!(key.key.as_str(), "[" | "]")
                    && let Some(editor) = &this.editor
                    && editor.focus_handle(cx).is_focused(window)
                    && !editor.read(cx).is_composing()
                {
                    editor.update(cx, |editor, cx| {
                        let line = editor.cursor_position().line as usize;
                        let folded = key.key == "[";
                        if let Some(start) = enclosing_fold(editor.fold_candidates(), line) {
                            editor.set_folded(start, folded, cx);
                        }
                    });
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key != "escape" {
                    return;
                }
                cx.stop_propagation();
                if this.expanded {
                    this.toggle_expanded(cx);
                } else {
                    this.close(window, cx);
                }
            }))
            .child(header)
            .children(self.error.clone().map(|error| {
                div()
                    .flex_none()
                    .px(px(12.))
                    .py(px(8.))
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.warning))
                    .child(error)
            }))
            .child(body)
            .slide_from_right("preview-dock")
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Editor, EditorState, FilePreview, FoldRange, enclosing_fold, language, selected_lines,
    };
    use gpui::{
        AppContext, Context, Entity, HeadlessAppContext, IntoElement, Render, Window, px, size,
    };
    use std::collections::HashMap;
    use std::sync::Arc;

    #[test]
    fn editor_paints_syntax_colors() {
        struct Code(Entity<EditorState>);

        impl Render for Code {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                Editor::new(&self.0)
            }
        }

        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(gpui_platform_apple::AppleTextSystem::new()),
            Arc::new(crate::icons::Assets),
            gpui_platform::current_headless_renderer,
        );
        cx.update(gpui_kit::init);
        for (language, code) in [
            (
                "sql",
                "SELECT 'café', 42, 3.5 FROM items WHERE id = ?; -- note",
            ),
            (language("query.sql"), "SELECT $$café$$::text, $1; -- note"),
            (
                language("file.tsx"),
                "const node = <div>{42}</div>; // note",
            ),
            (language("file.sh"), "if true; then\n  echo 'hello'\nfi"),
            (language("file.rs"), "fn main() {\n    let x = 42;\n}"),
        ] {
            let mut capture = |syntax| {
                let handle = cx
                    .open_window(size(px(440.0), px(96.0)), |window, cx| {
                        let editor = cx.new(|cx| {
                            EditorState::new(window, cx)
                                .language(syntax)
                                .default_value(code)
                        });
                        cx.new(|_| Code(editor))
                    })
                    .unwrap();
                cx.run_until_parked();
                cx.capture_screenshot(handle.into()).unwrap()
            };
            assert_ne!(
                capture(language),
                capture("text"),
                "missing highlighting for {language}"
            );
        }
    }

    #[test]
    fn folds_the_inner_block_and_keeps_the_next_visible_row_outside_it() {
        let folds = [FoldRange::new(1, 9), FoldRange::new(3, 6)];
        assert_eq!(enclosing_fold(&folds, 4), Some(3));
        assert_eq!(enclosing_fold(&folds, 6), Some(1));
        assert_eq!(enclosing_fold(&folds, 9), None);
    }

    #[test]
    fn counts_selected_lines() {
        let text = "one\ntwo\nthree\n";
        assert_eq!(selected_lines(text, 4..7), Some((2, 2)));
        assert_eq!(selected_lines(text, 4..8), Some((2, 2)));
        assert_eq!(selected_lines(text, 0..9), Some((1, 3)));
    }

    #[test]
    fn late_save_keeps_newer_local_edits() {
        let path = "/project/file.txt";
        let mut drafts = HashMap::from([(path.into(), ("original".into(), "newer edit".into()))]);

        FilePreview::acknowledge_draft_save(&mut drafts, path, "original", "saved".into());
        assert_eq!(drafts[path], ("saved".into(), "newer edit".into()));

        FilePreview::acknowledge_draft_save(&mut drafts, path, "saved", "newer edit".into());
        assert!(drafts.is_empty());
    }
}
