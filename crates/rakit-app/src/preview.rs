//! The file preview docked right of the terminals, as in RaKit: rendered Markdown
//! or an editor with line numbers, and images.

mod images;
pub(crate) use images::extensions as markdown_extensions;

use crate::agent_send::{self, Host};
use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::ui::{HandleLine, resize_handle};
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
    TabSelected(String),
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

#[derive(Clone)]
struct DraggedFileTab {
    owner: EntityId,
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
            tabs: Vec::new(),
            tab_scroll: ScrollHandle::new(),
            tab_menu: None,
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
            saving: HashSet::new(),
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
            root: root.clone(),
            path: open.path.clone(),
            hidden: self.hidden,
            expanded: self.expanded,
            rendered: self.rendered,
            actual_size: self.actual_size,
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
        if self.open.as_ref().is_some_and(|open| open.image) {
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
        self.open
            .as_ref()
            .is_some_and(|open| self.text(cx).is_some_and(|text| text != open.original))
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
        !self.saving.is_empty() || !self.drafts.is_empty() || self.dirty(cx)
    }

    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    fn stash(&mut self, cx: &App) {
        if let Some(open) = &self.open
            && let Some(text) = self.text(cx)
        {
            let key = open.source.key(&open.path);
            // Undo during a write can leave the editor equal to the old disk version.
            if text != open.original || self.saving.contains(&key) {
                self.drafts.insert(key, (open.original.clone(), text));
            }
        }
    }

    fn begin_tab(&mut self, source: Source, path: String, cx: &mut Context<Self>) {
        self.stash(cx);
        if let Some(open) = &self.open
            && let Some(editor) = self.editor.take()
        {
            let previous = open.source.key(&open.path);
            if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.key == previous) {
                tab.editor = Some(editor);
                tab.rendered = self.rendered;
            }
        }
        self.release_picture(cx);
        self.cancel_remote_read();
        self.request += 1;
        let key = source.key(&path);
        let index = self
            .tabs
            .iter()
            .position(|tab| tab.key == key)
            .unwrap_or(self.tabs.len());
        if index == self.tabs.len() {
            self.tabs.push(FileTab {
                source: source.clone(),
                path: path.clone(),
                key,
                editor: None,
                save_error: None,
                rendered: true,
            });
        } else {
            self.tabs[index].source = source.clone();
        }
        self.tab_scroll.scroll_to_item(index);
        self.editor = None;
        self.error = None;
        self.actual_size = false;
        self.open = Some(Open {
            source,
            path,
            original: String::new(),
            editable: false,
            image: false,
            picture: None,
            markdown: false,
            _watch: Task::ready(()),
        });
    }

    // A read racing our own write could return the old contents after the save completes.
    fn resume_saving_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = &self.open else { return false };
        let key = open.source.key(&open.path);
        if !self.saving.contains(&key) {
            return false;
        }
        let Some((base, _)) = self.drafts.get(&key) else {
            return false;
        };
        self.show(
            open.source.clone(),
            open.path.clone(),
            explorer::Preview {
                text: base.clone(),
                truncated: false,
            },
            window,
            cx,
        );
        true
    }

    fn move_tab(&mut self, from: &str, to: &str, cx: &mut Context<Self>) {
        let position = |key: &str| self.tabs.iter().position(|tab| tab.key == key);
        if let (Some(from), Some(to)) = (position(from), position(to))
            && from != to
        {
            let tab = self.tabs.remove(from);
            self.tabs.insert(to, tab);
            self.tab_scroll.scroll_to_item(to);
            cx.notify();
        }
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let (source, path) = (tab.source.clone(), tab.path.clone());
        cx.emit(Event::TabSelected(path.clone()));
        match source {
            Source::Local(root) => self.open(root, path, window, cx),
            Source::Remote(remote) => self.open_remote(remote, path, window, cx),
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
            matches!(&open.source, Source::Local(current) if current == &root)
                && open.path == path
                && (self.editor.is_some() || self.error.is_none())
        }) {
            return self.focus_body(window, cx);
        }
        self.begin_tab(Source::Local(root.clone()), path.clone(), cx);
        if self.resume_saving_tab(window, cx) {
            return;
        }
        let request = self.request;
        let name = file_name(&path);
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        if image_format(extension).is_some() {
            self.open.as_mut().unwrap().image = true;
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
                match read {
                    Ok(read) => this.show(Source::Local(root), path, read, window, cx),
                    Err(error) => {
                        this.error = Some(error);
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
        self.tabs.clear();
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
        for tab in &mut self.tabs {
            if let Source::Remote(previous) = &mut tab.source
                && previous.same_connection(&target)
            {
                *previous = target.clone().rooted_at(previous);
            }
        }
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
        self.begin_tab(Source::Remote(remote.clone()), path.clone(), cx);
        if self.resume_saving_tab(window, cx) {
            return;
        }
        let request = self.request;
        let stop = Arc::new(AtomicBool::new(false));
        self.remote_read = Some(stop.clone());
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
                    this.clear_scope(cx);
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
                    this.clear_scope(cx);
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
        let key = source.key(&path);
        let mut tab = self.tabs.iter_mut().find(|tab| tab.key == key);
        let save_error = tab.as_mut().and_then(|tab| tab.save_error.take());
        self.error = self.error.take().or(save_error);
        self.rendered = tab.as_ref().is_none_or(|tab| tab.rendered);
        self.editor = tab
            .and_then(|tab| tab.editor.take())
            .filter(|editor| editor.read(cx).value().to_string() == text);
        if self.editor.is_none() {
            self.show_editor(&path, text, window, cx);
        }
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
            || self.saving.contains(&open.source.key(&open.path))
            || self.refresh_pending
            || open.image
            || matches!(&open.source, Source::Remote(target) if !target.idle())
        {
            return;
        }
        let source = open.source.clone();
        let original = open.original.clone();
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
                if this.request != request {
                    return;
                }
                let Some(open) = this.open.as_mut().filter(|open| open.path == path) else {
                    return;
                };
                if open.original != original || this.saving.contains(&open.source.key(&path)) {
                    return;
                }
                if read.text == open.original && open.editable != read.truncated {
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
        let (Some(open), Some(text)) = (&self.open, self.text(cx)) else {
            return;
        };
        let source = open.source.clone();
        let key = source.key(&open.path);
        if !open.editable || text == open.original || !self.saving.insert(key.clone()) {
            return;
        }
        let (path, expected) = (open.path.clone(), open.original.clone());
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
                this.saving.remove(&key);
                let reopened = this.open.as_ref().is_some_and(|open| {
                    open.editable && open.source.key(&open.path) == key && open.original == expected
                });
                if this.request != request && !reopened {
                    if result.is_ok() {
                        Self::acknowledge_draft_save(&mut this.drafts, &key, &expected, saved);
                        cx.emit(Event::Saved);
                    } else if let Err(error) = result {
                        if let Some(tab) = this.tabs.iter_mut().find(|tab| tab.key == key) {
                            tab.save_error = Some(error);
                        }
                    }
                    cx.notify();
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
        let Some(open) = &self.open else {
            return;
        };
        self.request_close(open.source.key(&open.path), open.path.clone(), window, cx);
    }

    fn request_close(
        &mut self,
        key: String,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving.contains(&key) {
            return;
        }
        let active = self
            .open
            .as_ref()
            .is_some_and(|open| open.source.key(&open.path) == key);
        if !(active && self.dirty(cx)) && !self.drafts.contains_key(&key) {
            return self.close_tab(&key, window, cx);
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            t("Discard changes?"),
            Some(&path),
            &[t("Cancel"), t("Discard changes")],
            cx,
        );
        let request = self.request;
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(1) {
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.request == request {
                        this.drafts.remove(&key);
                        this.close_tab(&key, window, cx);
                    }
                });
            }
        })
        .detach();
    }

    fn close_tab(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.tabs.iter().position(|tab| tab.key == key).unwrap_or(0);
        self.tabs.retain(|tab| tab.key != key);
        if self
            .open
            .as_ref()
            .is_none_or(|open| open.source.key(&open.path) != key)
        {
            cx.notify();
            return;
        }
        let expanded = self.expanded;
        self.discard(cx);
        if !self.tabs.is_empty() {
            self.expanded = expanded;
            self.select_tab(index.min(self.tabs.len() - 1), window, cx);
        }
    }

    /// Forget a file that was renamed or moved to the Trash, unless it has edits.
    pub fn has_edits_under(&self, remote: Option<&RemoteTarget>, under: &str, cx: &App) -> bool {
        let key = remote.map_or_else(|| under.into(), |remote| remote.draft_key(under));
        let matches = |path: &str| Path::new(path).starts_with(&key);
        self.open
            .as_ref()
            .is_some_and(|open| matches(&open.source.key(&open.path)) && self.dirty(cx))
            || self
                .drafts
                .keys()
                .chain(self.saving.iter())
                .any(|path| matches(path))
    }

    pub fn forget(
        &mut self,
        remote: Option<&RemoteTarget>,
        under: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = remote.map_or_else(|| under.into(), |remote| remote.draft_key(under));
        self.tabs
            .retain(|tab| !Path::new(&tab.key).starts_with(&key));
        cx.notify();
        if let Some(open) = &self.open {
            let active = open.source.key(&open.path);
            if Path::new(&active).starts_with(&key) {
                self.close_tab(&active, window, cx);
            }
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
        let active = open.source.key(&open.path);
        let dirty = self.dirty(cx);
        let saving = self.saving.contains(&active);
        let mut names = HashMap::new();
        for tab in &self.tabs {
            *names.entry(file_name(&tab.path)).or_insert(0usize) += 1;
        }
        let mut items = Vec::new();
        let mut strip = div()
            .id("preview-tabs")
            .role(Role::TabList)
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(3.))
            .overflow_x_scroll()
            .track_scroll(&self.tab_scroll)
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedFileTab>, _, cx| {
                    let mouse = event.event.position;
                    let bounds = event.bounds;
                    if !bounds.contains(&mouse) {
                        return;
                    }
                    let edge = px(24.);
                    let delta = (edge - (mouse.x - bounds.left())).max(px(0.))
                        - (edge - (bounds.right() - mouse.x)).max(px(0.));
                    let offset = this.tab_scroll.offset();
                    let x =
                        (offset.x + delta * 0.45).clamp(-this.tab_scroll.max_offset().x, px(0.));
                    if x != offset.x {
                        this.tab_scroll.set_offset(point(x, offset.y));
                        cx.notify();
                    }
                }),
            );
        let owner = cx.entity_id();
        for (index, tab) in self.tabs.iter().enumerate() {
            let path = &tab.path;
            let key = tab.key.clone();
            let selected = key == active;
            let changed = (selected && dirty) || self.drafts.contains_key(&key);
            let name = file_name(path);
            let icon = file_icon(&name, theme);
            let label = if names[&name] > 1 {
                let folder =
                    distinguishing_folder(path, self.tabs.iter().map(|tab| tab.path.as_str()));
                format!("{name} · {folder}")
            } else {
                name
            };
            let hint = if changed {
                format!("{} · {}", path, t("Unsaved changes"))
            } else {
                path.clone()
            };
            items.push(SharedString::from(if changed {
                format!("• {label}")
            } else {
                label.clone()
            }));
            let path = path.clone();
            let close = icon_button(
                ("preview-close", index),
                "x",
                if self.saving.contains(&key) {
                    t("Saving…").into()
                } else {
                    tf("Close tab {0}", &[&label])
                },
                theme,
            )
            .when(self.saving.contains(&key), |button| {
                button.opacity(0.4).cursor_default()
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.request_close(key.clone(), path.clone(), window, cx);
            }));
            let target = tab.key.clone();
            let drag = DraggedFileTab {
                owner,
                key: target.clone(),
                label: label.clone(),
                icon,
                dirty: changed,
            };
            strip = strip.child(
                ui::document_tab(index, label, icon, selected, changed, close, theme)
                    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                    .drag_over::<DraggedFileTab>(move |tab, drag, _, _| {
                        if drag.owner == owner {
                            tab.border_color(rgb(theme.accent))
                        } else {
                            tab
                        }
                    })
                    .on_drop(cx.listener(move |this, drag: &DraggedFileTab, _, cx| {
                        if drag.owner == owner {
                            this.move_tab(&drag.key, &target, cx);
                        }
                    }))
                    .aria_label(hint.clone())
                    .tooltip(move |window, cx| ui::tooltip(hint.clone()).build(window, cx))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.select_tab(index, window, cx)),
                    ),
            );
        }
        if let Some(menu) = &self.tab_menu {
            menu.update(cx, |menu, _| {
                menu.items = items;
                menu.selected = self
                    .tabs
                    .iter()
                    .position(|tab| tab.key == active)
                    .unwrap_or(0);
            });
        }
        div()
            .flex_none()
            .h(px(40.))
            .flex()
            .items_center()
            .gap(px(4.))
            .px(px(6.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .child(strip)
            .children(self.tab_menu.clone())
            .when(!open.editable && self.editor.is_some(), |bar| {
                bar.child(
                    div()
                        .flex_none()
                        .text_size(ui_text(10.))
                        .text_color(rgb(theme.muted))
                        .child(t("Read-only")),
                )
            })
            .when(open.markdown, |bar| {
                bar.child(
                    ui::segmented(theme).flex_none().flex_nowrap().children(
                        [
                            ("preview-mode", "eye", "Preview", true),
                            ("raw-mode", "code", "Raw", false),
                        ]
                        .map(|(id, glyph, label, rendered)| {
                            ui::icon_segment(
                                id,
                                glyph,
                                t(label),
                                t(label),
                                self.rendered == rendered,
                                theme,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| this.set_rendered(rendered, window, cx),
                            ))
                        }),
                    ),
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
                    icon_button(
                        "save-preview",
                        "save",
                        if saving { t("Saving…") } else { t("Save") },
                        theme,
                    )
                    .size(px(26.))
                    .when(dirty && !saving, |button| button.bg(rgb(theme.accent_soft)))
                    .when(!dirty || saving, |button| {
                        button.opacity(0.4).cursor_default()
                    })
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
                .when(self.error.is_none(), |body| {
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

impl Render for FilePreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.hidden {
            return div().into_any_element();
        }
        let theme = Prefs::get(cx).theme;
        let Some(open) = &self.open else {
            return div().into_any_element();
        };
        if self.tabs.len() > 1 {
            self.tab_menu.get_or_insert_with(|| {
                let menu =
                    cx.new(|cx| Dropdown::new(vec![], "Open files", 22., cx).icon("chevron-down"));
                cx.subscribe_in(&menu, window, |this, _, picked: &Picked, window, cx| {
                    this.select_tab(picked.0, window, cx);
                })
                .detach();
                menu
            });
        } else {
            self.tab_menu = None;
        }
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
    fn matching_file_names_show_only_the_needed_folders() {
        let paths = [
            "/repo/api/src/main.rs",
            "/repo/web/src/main.rs",
            "/tests/main.rs",
            "/main.rs",
        ];
        for (path, label) in paths.into_iter().zip(["api/src", "web/src", "tests", "/"]) {
            assert_eq!(super::distinguishing_folder(path, paths.into_iter()), label);
        }
    }

    #[test]
    fn preview_tabs_reuse_paths_and_close_individually() {
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(gpui_platform_apple::AppleTextSystem::new()),
            Arc::new(crate::icons::Assets),
            gpui_platform::current_headless_renderer,
        );
        cx.update(gpui_kit::init);
        cx.update(|cx| cx.set_global(super::Prefs::new(Default::default())));
        let handle = cx
            .open_window(size(px(360.), px(180.)), |window, cx| {
                let view = cx.new(FilePreview::new);
                view.update(cx, |view, cx| {
                    for path in ["/a.png", "/b.png", "/a.png"] {
                        view.open("/".into(), path.into(), window, cx);
                    }
                    assert_eq!(view.tabs.len(), 2);
                    view.close(window, cx);
                    assert_eq!(view.path().as_deref(), Some("/b.png"));
                    view.close(window, cx);
                    assert!(view.path().is_none());

                    let source = super::Source::Local("/".into());
                    let read = || rakit_terminal::explorer::Preview {
                        text: "original".into(),
                        truncated: false,
                    };
                    view.begin_tab(source.clone(), "/a.txt".into(), cx);
                    view.show(source.clone(), "/a.txt".into(), read(), window, cx);
                    view.show_editor("/a.txt", "edited".into(), window, cx);
                    let editor = view.editor.clone();
                    view.open("/".into(), "/b.png".into(), window, cx);
                    assert!(view.has_drafts(cx));
                    view.select_tab(0, window, cx);
                    assert_eq!(view.path().as_deref(), Some("/a.txt"));
                    view.select_tab(1, window, cx);
                    assert_eq!(view.path().as_deref(), Some("/b.png"));
                    view.begin_tab(source.clone(), "/a.txt".into(), cx);
                    view.show(
                        source.clone(),
                        "/a.txt".into(),
                        rakit_terminal::explorer::Preview {
                            text: "external".into(),
                            truncated: true,
                        },
                        window,
                        cx,
                    );
                    assert!(view.dirty(cx));
                    view.select_tab(1, window, cx);
                    assert!(view.has_drafts(cx));
                    view.begin_tab(source.clone(), "/a.txt".into(), cx);
                    view.show(source, "/a.txt".into(), read(), window, cx);
                    assert_eq!(view.text(cx).as_deref(), Some("edited"));
                    assert!(view.dirty(cx));
                    assert_eq!(view.editor, editor);
                    view.move_tab("/a.txt", "/b.png", cx);
                    assert_eq!(view.tabs[1].key, "/a.txt");
                    assert_eq!(view.path().as_deref(), Some("/a.txt"));
                    assert_eq!(view.editor, editor);
                    assert!(view.dirty(cx));
                    view.move_tab("/a.txt", "/b.png", cx);
                    assert_eq!(view.tabs[0].key, "/a.txt");
                    view.request_close("/b.png".into(), "/b.png".into(), window, cx);
                    assert_eq!(view.tabs.len(), 1);
                    assert_eq!(view.path().as_deref(), Some("/a.txt"));
                    view.begin_tab(super::Source::Local("/".into()), "/other/a.txt".into(), cx);
                    view.show(
                        super::Source::Local("/".into()),
                        "/other/a.txt".into(),
                        read(),
                        window,
                        cx,
                    );
                });
                view
            })
            .unwrap();
        cx.capture_screenshot(handle.into()).unwrap();
    }

    #[test]
    fn saving_one_tab_does_not_block_the_next() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let files = [root.join("a.txt"), root.join("b.txt")];
        for file in &files {
            std::fs::write(file, "original").unwrap();
        }
        let mut cx = HeadlessAppContext::with_platform(
            Arc::new(gpui_platform_apple::AppleTextSystem::new()),
            Arc::new(crate::icons::Assets),
            gpui_platform::current_headless_renderer,
        );
        cx.update(gpui_kit::init);
        cx.update(|cx| cx.set_global(super::Prefs::new(Default::default())));
        let source = super::Source::Local(root.to_str().unwrap().into());
        let preview = cx.update(|cx| cx.new(FilePreview::new));
        cx.open_window(size(px(420.), px(180.)), |window, cx| {
            let view = preview.clone();
            view.update(cx, |view, cx| {
                for file in &files {
                    let path = file.to_str().unwrap();
                    view.begin_tab(source.clone(), path.into(), cx);
                    view.show(
                        source.clone(),
                        path.into(),
                        rakit_terminal::explorer::Preview {
                            text: "original".into(),
                            truncated: false,
                        },
                        window,
                        cx,
                    );
                    view.show_editor(path, "edited".into(), window, cx);
                    view.save(window, cx);
                    view.close(window, cx);
                    assert_eq!(view.path().as_deref(), Some(path));
                }
                assert_eq!(view.saving.len(), 2);
                view.select_tab(0, window, cx);
                assert_eq!(view.text(cx).as_deref(), Some("edited"));
                view.show_editor(files[0].to_str().unwrap(), "newer".into(), window, cx);
                view.select_tab(1, window, cx);
                assert_eq!(view.text(cx).as_deref(), Some("edited"));
            });
            view
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let view = preview.read(cx);
            assert!(view.saving.is_empty());
            assert!(!view.dirty(cx));
            assert_eq!(
                view.drafts[files[0].to_str().unwrap()],
                ("edited".into(), "newer".into())
            );
        });
        for file in files {
            assert_eq!(std::fs::read_to_string(file).unwrap(), "edited");
        }
    }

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
