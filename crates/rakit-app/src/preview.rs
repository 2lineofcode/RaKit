//! The file preview docked right of the terminals, as in RaKit: rendered Markdown
//! or an editor with line numbers, and images.

use crate::{
    explorer::view::file_icon,
    icons::{icon, icon_button},
    prefs::Prefs,
    workspace::{ClosePane, FocusComposer, SaveCommand},
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    input::{Editor, EditorState},
    text::TextView,
};
use rakit_core::theme::Theme;
use rakit_terminal::explorer;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::Duration,
};

/// Width of the dock as a share of the row, and its limits.
const SHARE: f32 = 0.45;
const SHARES: (f32, f32) = (0.25, 0.75);
const IMAGES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "svg"];
const CHANGED: &str = "File changed on disk. Reopen the preview before saving.";

pub enum Event {
    Saved,
}

/// The handle on the left edge, while it is dragged.
struct Divider;

impl Render for Divider {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

struct Open {
    root: String,
    path: String,
    /// The text on disk when it was read, used to detect outside changes.
    original: String,
    editable: bool,
    image: bool,
    markdown: bool,
    /// Polls the file for changes made elsewhere.
    _watch: Task<()>,
}

pub struct FilePreview {
    open: Option<Open>,
    editor: Option<Entity<EditorState>>,
    /// Unsaved edits of files that were left: path to the text they were made on, and theirs.
    drafts: HashMap<String, (String, String)>,
    rendered: bool,
    actual_size: bool,
    pub expanded: bool,
    share: f32,
    saving: bool,
    error: Option<String>,
    focus: FocusHandle,
    /// Counts opens, so a slow read cannot replace a newer one.
    request: u64,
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
        "cpp" | "cc" | "hpp" => "cpp",
        "css" => "css",
        "html" | "htm" => "html",
        "java" => "java",
        "rb" => "ruby",
        "sql" => "sql",
        "swift" => "swift",
        "diff" | "patch" => "diff",
        _ => "text",
    }
}

impl FilePreview {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            open: None,
            editor: None,
            drafts: HashMap::new(),
            rendered: true,
            actual_size: false,
            expanded: false,
            share: SHARE,
            saving: false,
            error: None,
            focus: cx.focus_handle(),
            request: 0,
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
        self.open.as_ref().is_some_and(|open| {
            open.editable && self.text(cx).is_some_and(|text| text != open.original)
        })
    }

    /// Keep unsaved edits before another file takes the dock.
    fn stash(&mut self, cx: &App) {
        if self.dirty(cx)
            && let Some(open) = &self.open
            && let Some(text) = self.text(cx)
        {
            self.drafts
                .insert(open.path.clone(), (open.original.clone(), text));
        }
    }

    pub fn open(
        &mut self,
        root: String,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open.as_ref().is_some_and(|open| open.path == path) {
            return self.focus_body(window, cx);
        }
        self.stash(cx);
        self.request += 1;
        let request = self.request;
        let name = file_name(&path);
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        if IMAGES.contains(&extension.to_ascii_lowercase().as_str()) {
            self.editor = None;
            self.error = None;
            self.actual_size = false;
            self.open = Some(Open {
                root,
                path,
                original: String::new(),
                editable: false,
                image: true,
                markdown: false,
                _watch: Task::ready(()),
            });
            self.focus.focus(window, cx);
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
                    Ok(read) => this.show(root, path, read, window, cx),
                    Err(error) => {
                        // An unreadable file still says why, under its own name.
                        this.editor = None;
                        this.error = Some(error);
                        this.open = Some(Open {
                            root,
                            path,
                            original: String::new(),
                            editable: false,
                            image: false,
                            markdown: false,
                            _watch: Task::ready(()),
                        });
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn show(
        &mut self,
        root: String,
        path: String,
        read: explorer::Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = file_name(&path);
        let language = language(&name);
        let draft = self.drafts.remove(&path);
        self.error = draft
            .as_ref()
            .filter(|(base, _)| *base != read.text)
            .map(|_| CHANGED.to_owned());
        let (original, text) = draft.unwrap_or_else(|| (read.text.clone(), read.text));
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .searchable(true)
                .soft_wrap(false)
        });
        editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        self.editor = Some(editor);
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
            root,
            path,
            original,
            editable: !read.truncated,
            image: false,
            markdown: language == "markdown",
            _watch: watch,
        });
        self.rendered = true;
        self.saving = false;
        self.focus_body(window, cx);
        cx.notify();
    }

    fn focus_body(&self, window: &mut Window, cx: &mut Context<Self>) {
        match (&self.editor, &self.open) {
            (Some(editor), Some(open)) if !(open.markdown && self.rendered) => {
                editor.focus_handle(cx).focus(window, cx)
            }
            _ => self.focus.focus(window, cx),
        }
    }

    /// Take in changes made to the file elsewhere, unless there are edits to keep.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        if self.saving || open.image {
            return;
        }
        let (root, path) = (open.root.clone(), open.path.clone());
        let request = self.request;
        let target = path.clone();
        let job = cx.background_spawn(async move { explorer::preview(&root, &target) });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(read) = job.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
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
        let (root, path, expected) = (open.root.clone(), open.path.clone(), open.original.clone());
        self.saving = true;
        self.error = None;
        let saved = text.clone();
        let target = path.clone();
        let job =
            cx.background_spawn(async move { explorer::save(&root, &target, &expected, &text) });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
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
            &["Cancel", "Discard"],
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
    pub fn forget(&mut self, under: &str, cx: &mut Context<Self>) {
        let inside = |open: &Open| Path::new(&open.path).starts_with(under);
        if self.open.as_ref().is_some_and(inside) && !self.dirty(cx) {
            self.discard(cx);
        }
    }

    fn discard(&mut self, cx: &mut Context<Self>) {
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
                .text_size(px(11.))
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
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child("Read-only"),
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
                        .child(mode("preview-mode", "Preview", self.rendered).on_click(
                            cx.listener(|this, _, window, cx| this.set_rendered(true, window, cx)),
                        ))
                        .child(mode("raw-mode", "Raw", !self.rendered).on_click(
                            cx.listener(|this, _, window, cx| this.set_rendered(false, window, cx)),
                        )),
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
                        "Restore preview"
                    } else {
                        "Expand preview"
                    },
                    theme,
                )
                .size(px(26.))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_expanded(cx))),
            )
            .child(
                icon_button("close-preview", "x", "Close preview", theme)
                    .size(px(26.))
                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            )
    }

    fn image(&self, open: &Open, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let view = |id: &'static str, label: &'static str, actual: bool| {
            let on = self.actual_size == actual;
            div()
                .id(id)
                .px(px(9.))
                .py(px(3.))
                .text_size(px(11.))
                .cursor_pointer()
                .text_color(rgb(if on { theme.text } else { theme.muted }))
                .when(on, |button| button.bg(rgb(theme.control)))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.actual_size = actual;
                    cx.notify();
                }))
        };
        let picture = img(PathBuf::from(&open.path));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div().flex_none().flex().justify_end().p(px(6.)).child(
                    div()
                        .flex()
                        .border_1()
                        .border_color(rgb(theme.control_border))
                        .rounded(px(4.))
                        .overflow_hidden()
                        .child(view("fit-image", "Fit", false))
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
                            body.overflow_scroll().child(picture)
                        } else {
                            body.child(picture.size_full().object_fit(ObjectFit::ScaleDown))
                        }
                    }),
            )
            .into_any_element()
    }

    fn body(&self, open: &Open, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        if open.image {
            return self.image(open, theme, cx);
        }
        let Some(editor) = &self.editor else {
            return div().flex_1().into_any_element();
        };
        if open.markdown && self.rendered {
            let text = self.text(cx).unwrap_or_default();
            return div()
                .flex_1()
                .min_h_0()
                .px(px(24.))
                .py(px(18.))
                .text_size(px(13.))
                .line_height(relative(1.6))
                .child(
                    TextView::markdown(("markdown-preview", self.request), text)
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
                    .aria_label("File preview"),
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

impl Render for FilePreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let Some(open) = &self.open else {
            return div().into_any_element();
        };
        let header = self.header(open, theme, cx);
        let body = self.body(open, theme, cx);
        div()
            .id("file-preview")
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .map(|dock| {
                if self.expanded {
                    dock.flex_1()
                } else {
                    dock.w(relative(self.share)).flex_none()
                }
            })
            .bg(rgb(theme.terminal.background))
            .border_l_1()
            .border_color(rgb(theme.line))
            .text_color(rgb(theme.text))
            .text_size(px(12.))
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
                    .text_size(px(11.))
                    .text_color(rgb(theme.warning))
                    .child(error)
            }))
            .child(body)
            .when(!self.expanded, |dock| {
                dock.child(
                    div()
                        .id("preview-resize")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(-3.))
                        .w(px(6.))
                        .cursor_col_resize()
                        .hover(move |handle| handle.bg(rgba((theme.accent << 8) | 0x60)))
                        .on_drag(Divider, |_, _, _, cx| cx.new(|_| Divider))
                        .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                            if event.click_count() == 2 {
                                this.share = SHARE;
                                cx.notify();
                            }
                        })),
                )
            })
            .into_any_element()
    }
}
