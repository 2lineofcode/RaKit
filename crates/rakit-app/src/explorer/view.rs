//! Rendering of the Explorer.

use super::{DraggedPath, Event, Explorer, Mark, Naming};
use crate::motion::{Motion, timing};
use crate::prefs::ui_text;
use crate::ui;
use crate::ui::{HandleLine, resize_handle};
use crate::{
    icons::{icon, icon_button, icon_button_base},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::Escape;
use rakit_core::i18n::{t, tf};
use rakit_core::theme::Theme;
use rakit_terminal::explorer::Entry;
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

const ROW: f32 = 26.;
const WIDTH: (f32, f32) = (170., 560.);

/// Dragged from the sidebar edge.
struct Resize;

impl Render for Resize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

fn link(id: impl Into<ElementId>, label: impl Into<SharedString>, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .cursor_pointer()
        .px(px(5.))
        .rounded(px(4.))
        .text_color(rgb(theme.muted))
        .hover(move |item| item.bg(rgb(theme.raised)).text_color(rgb(theme.text)))
        .child(label.into())
}

/// What follows the pointer while a row is dragged.
pub(super) fn drag_chip(glyph: &'static str, name: String, cx: &App) -> Div {
    let theme = Prefs::get(cx).theme;
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(8.))
        .py(px(3.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(theme.control_border))
        .bg(rgb(theme.panel))
        .text_size(ui_text(12.))
        .text_color(rgb(theme.text))
        .child(icon(glyph, 14., theme.muted))
        .child(name)
}

/// "1.2 MB", in RaKit's binary steps.
fn file_size(bytes: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024. && unit < units.len() - 1 {
        value /= 1024.;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", units[unit])
    }
}

/// The 14 px status column at the end of a row.
fn status_mark(text: &'static str, size: f32) -> Div {
    div()
        .w(px(14.))
        .flex_none()
        .flex()
        .justify_center()
        .text_size(ui_text(size))
        .line_height(ui_text(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

fn row(id: impl Into<ElementId>, selected: bool, theme: Theme) -> Stateful<Div> {
    ui::list_row(id, selected, theme)
        .h(px(ROW))
        .mx(px(ui::GAP))
        .my(px(1.))
        .gap(px(5.))
        .pr(px(8.))
}

/// The rows of one folder, growing from or shrinking into its own row and
/// pushing the rows below along.
fn sliding(rows: Vec<AnyElement>, open: bool, turn: usize) -> AnyElement {
    // Every row is as tall as the next, with a pixel of margin above and below.
    let height = px((ROW + 2.) * rows.len() as f32);
    div()
        .flex()
        .flex_col()
        .flex_none()
        .overflow_hidden()
        .children(rows)
        .with_animation(("fold", turn), timing(150), move |folder, delta| {
            folder.h(height * if open { delta } else { 1. - delta })
        })
        .into_any_element()
}

/// The icon and the fixed tint the original RaKit gives each kind of file.
pub(crate) fn file_icon(name: &str, theme: Theme) -> (&'static str, u32) {
    let name = name.to_ascii_lowercase();
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    let kind = match extension {
        "js" | "mjs" | "cjs" => "lang-javascript",
        "ts" | "mts" | "cts" => "lang-typescript",
        "jsx" | "tsx" => "lang-react",
        "py" => "lang-python",
        "rs" => "lang-rust",
        "go" => "lang-go",
        "swift" => "lang-swift",
        "dart" => "lang-dart",
        "json" | "jsonc" | "jsonl" => "lang-json",
        "yaml" | "yml" => "lang-yaml",
        "toml" => "lang-toml",
        "md" | "markdown" => "lang-markdown",
        "sh" | "bash" | "zsh" | "fish" => "lang-shell",
        "html" | "htm" => "lang-html",
        "css" | "scss" | "less" => "lang-css",
        "c" | "h" => "lang-c",
        "cpp" | "cc" | "hpp" => "lang-cpp",
        "java" => "lang-java",
        "php" => "lang-php",
        "rb" => "lang-ruby",
        "xml" => "file-code",
        "ini" | "conf" | "cfg" | "env" => "file-config",
        "txt" | "log" | "csv" => "file-text",
        "sql" | "sqlite" | "db" => "database",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "mp4" | "mov" | "mp3" => {
            "file-image"
        }
        "pdf" => "file-pdf",
        "zip" | "gz" | "tar" | "xz" | "zst" | "7z" => "file-zip",
        "wasm" | "bin" | "exe" | "dylib" | "so" => "file-binary",
        _ => "file",
    };
    let kind = match name.as_str() {
        "dockerfile" => "lang-docker",
        ".gitignore" | ".gitattributes" | ".gitmodules" => "lang-git",
        "makefile" => "file-config",
        _ => kind,
    };
    let color = match kind {
        "lang-javascript" | "lang-json" | "lang-yaml" => 0xcba324,
        "lang-typescript" | "lang-python" | "lang-c" | "lang-cpp" | "lang-css" => 0x438dcc,
        "lang-react" | "lang-go" | "lang-dart" | "lang-docker" => 0x22a0b8,
        "lang-rust" | "lang-swift" | "lang-html" | "lang-git" | "lang-java" => 0xd47548,
        "lang-toml" | "lang-ruby" | "file-pdf" => 0xd05c6a,
        "lang-shell" | "database" => theme.success,
        "lang-php" => 0x9c85c8,
        _ => theme.muted,
    };
    (kind, color)
}

/// Indent guides, one hairline per parent folder.
pub(crate) fn guides(depth: usize, theme: Theme) -> impl Iterator<Item = Div> {
    (0..depth).map(move |level| {
        div()
            .absolute()
            // Reaches across the space between rows.
            .top(px(-1.))
            .bottom(px(-1.))
            .left(px(13. + level as f32 * 14.))
            .w(px(1.))
            .bg(rgba((theme.muted << 8) | 0x55))
    })
}

impl Explorer {
    fn entry_row(
        &self,
        entry: Entry,
        depth: usize,
        index: usize,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.selected.as_ref().is_some_and(|s| s.path == entry.path);
        let open = self.expanded.contains(&entry.path);
        let mark = self.marks.get(&entry.path).copied();
        let color = match mark {
            Some(Mark::Modified) => theme.warning,
            Some(Mark::Added) => theme.success,
            Some(Mark::Deleted) => theme.error,
            Some(Mark::Ignored) => theme.muted,
            None => theme.secondary,
        };
        let (glyph, tint) = if entry.is_dir {
            (if open { "folder-open" } else { "folder" }, theme.muted)
        } else {
            file_icon(&entry.name, theme)
        };
        let hidden_file = entry.name.starts_with('.');
        let letter = match mark {
            Some(Mark::Modified) => "M",
            Some(Mark::Added) => "A",
            Some(Mark::Deleted) => "D",
            Some(Mark::Ignored) | None => "",
        };
        let chevron = if open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        let (click, menu) = (entry.clone(), entry.clone());
        let click_scope = self.scope.clone();
        let drop_scope = self.scope.clone();
        let menu_scope = self.scope.clone();
        row(("entry", index), selected, theme)
            .relative()
            .children(guides(depth, theme))
            .pl(px(4. + depth as f32 * 14.))
            .when(hidden_file, |row| row.italic())
            .when(
                hidden_file || entry.symlink || mark == Some(Mark::Ignored),
                |row| row.opacity(0.7),
            )
            .text_color(rgb(color))
            .child(
                div()
                    .w(px(10.))
                    .flex_none()
                    .children(entry.is_dir.then(|| icon(chevron, 10., theme.muted))),
            )
            .child(icon(glyph, 14., tint))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(!letter.is_empty(), |name| {
                                name.font_weight(FontWeight::MEDIUM)
                            })
                            .child(entry.name.clone()),
                    )
                    .children(entry.symlink.then(|| div().flex_none().child("↗"))),
            )
            // A letter or dot keeps the status readable without color.
            .children(mark.filter(|mark| *mark != Mark::Ignored).map(|_| {
                if entry.is_dir {
                    status_mark("•", 16.)
                } else {
                    status_mark(letter, 10.)
                }
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if click_scope.load(Ordering::Acquire) {
                    return;
                }
                this.focus.focus(window, cx);
                this.select(click.clone(), cx);
                if click.symlink {
                } else if click.is_dir {
                    this.folder = Some(click.path.clone());
                    this.toggle_folder(click.path.clone(), window, cx);
                } else {
                    this.folder = Path::new(&click.path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().into_owned());
                    // One click selects, two open, as in RaKit.
                    if event.click_count() > 1 {
                        this.open_file(click.path.clone(), window, cx);
                    }
                }
            }))
            .when(
                !entry.symlink && (!self.ssh_context || self.remote.is_some()),
                |row| {
                    row.on_drag(
                        DraggedPath {
                            path: entry.path.clone(),
                            remote: self.remote.clone(),
                            scope: self.scope.clone(),
                            name: entry.name.clone(),
                            glyph,
                        },
                        |value, _, _, cx| cx.new(|_| value.clone()),
                    )
                },
            )
            .when(
                self.accepts_drops() && entry.is_dir && !entry.symlink,
                |row| {
                    let folder = entry.path.clone();
                    row.drag_over::<ExternalPaths>(move |row, _, _, _| {
                        row.bg(rgb(theme.accent_soft))
                    })
                    .on_drop(cx.listener(
                        move |this, paths: &ExternalPaths, window, cx| {
                            cx.stop_propagation();
                            if !drop_scope.load(Ordering::Acquire) {
                                this.import(folder.clone(), paths.paths().to_vec(), window, cx);
                            }
                        },
                    ))
                },
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if menu_scope.load(Ordering::Acquire) {
                        return;
                    }
                    this.focus.focus(window, cx);
                    this.select(menu.clone(), cx);
                    this.menu = Some(event.position);
                }),
            )
            .into_any_element()
    }

    /// The expanded tree under `folder`, depth first.
    fn tree(
        &self,
        folder: &str,
        depth: usize,
        rows: &mut Vec<AnyElement>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) {
        let Some(directory) = self.listings.get(folder) else {
            return;
        };
        let mut entries: Vec<&Entry> = directory
            .entries
            .iter()
            .filter(|entry| self.hidden || !entry.name.starts_with('.'))
            .collect();
        entries.sort_by_key(|entry| !entry.is_dir);
        for entry in entries {
            let index = rows.len();
            rows.push(self.entry_row(entry.clone(), depth, index, theme, cx));
            if !entry.is_dir {
                continue;
            }
            match self.fold.as_ref().filter(|fold| fold.path == entry.path) {
                // A folder sliding shut keeps its rows until it is gone.
                Some(fold) => {
                    let mut inside = Vec::new();
                    self.tree(&entry.path, depth + 1, &mut inside, theme, cx);
                    rows.push(sliding(inside, fold.open, fold.turn));
                }
                None if self.expanded.contains(&entry.path) => {
                    self.tree(&entry.path, depth + 1, rows, theme, cx);
                }
                None => {}
            }
        }
    }

    fn files(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let Some(root) = self.root.clone() else {
            return rows;
        };
        let name = Path::new(&root)
            .file_name()
            .map_or_else(|| root.clone(), |name| name.to_string_lossy().into_owned());
        let mark = self.marks.get(&root).copied();
        let color = match mark {
            Some(Mark::Modified) => theme.warning,
            Some(Mark::Added) => theme.success,
            Some(Mark::Deleted) => theme.error,
            _ => theme.secondary,
        };
        let changed = mark.is_some_and(|mark| mark != Mark::Ignored);
        let click_scope = self.scope.clone();
        let menu_scope = self.scope.clone();
        rows.push(
            row(
                "tree-root",
                self.selected.as_ref().is_some_and(|e| e.path == root),
                theme,
            )
            .pl(px(8.))
            .text_color(rgb(color))
            .child(
                div()
                    .w(px(10.))
                    .child(icon("chevron-down", 10., theme.muted)),
            )
            .child(icon("folder", 14., theme.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(changed, |name| name.font_weight(FontWeight::MEDIUM))
                    .child(name),
            )
            .children(changed.then(|| status_mark("•", 16.)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if click_scope.load(Ordering::Acquire) {
                    return;
                }
                this.focus.focus(window, cx);
                this.folder = this.root.clone();
                if let Some(entry) = this.root_entry() {
                    this.select(entry, cx);
                }
                this.reload_keeping(window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if menu_scope.load(Ordering::Acquire) {
                        return;
                    }
                    this.focus.focus(window, cx);
                    if let Some(entry) = this.root_entry() {
                        this.select(entry, cx);
                        this.menu = Some(event.position);
                    }
                }),
            )
            .into_any_element(),
        );
        self.tree(&root, 1, &mut rows, theme, cx);
        rows
    }

    fn results(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let root = self.root.clone().unwrap_or_default();
        let mut previous = "";
        let mut rows = Vec::new();
        for (index, hit) in self.matches.iter().flat_map(|m| &m.matches).enumerate() {
            if hit.path != previous {
                previous = &hit.path;
                let name = Path::new(&hit.path)
                    .strip_prefix(&root)
                    .map_or(hit.path.as_str(), |path| path.to_str().unwrap_or_default());
                rows.push(
                    div()
                        .px(px(7.))
                        .pt(px(4.))
                        .truncate()
                        .font_weight(FontWeight::BOLD)
                        .child(name.to_owned())
                        .into_any_element(),
                );
            }
            let path = hit.path.clone();
            let scope = self.scope.clone();
            rows.push(
                row(("match", index), false, theme)
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme.muted))
                            .child(hit.line.to_string()),
                    )
                    .child(div().min_w_0().truncate().child(hit.text.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !scope.load(Ordering::Acquire) {
                            this.open_file(path.clone(), window, cx);
                        }
                    }))
                    .into_any_element(),
            );
        }
        rows
    }

    fn header(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let segment = |id: &'static str, glyph: &'static str, on: bool| {
            icon_button_base(id, glyph, theme).when(on, |item| item.bg(rgb(theme.raised)))
        };
        let eye = if self.hidden { "eye" } else { "eye-off" };
        div()
            .h(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(ui::GAP))
            .child(
                segment("files-tab", "folder", !self.timeline && !self.searching).on_click(
                    cx.listener(|this, _, window, cx| this.show_search(false, window, cx)),
                ),
            )
            .when(self.root.is_some(), |bar| {
                bar.child(
                    segment("search-tab", "search", !self.timeline && self.searching).on_click(
                        cx.listener(|this, _, window, cx| this.show_search(true, window, cx)),
                    ),
                )
            })
            .child(
                segment("timeline-tab", "rotate-ccw-clock", self.timeline)
                    .tooltip(move |window, cx| {
                        crate::ui::tooltip(t("Command Timeline")).build(window, cx)
                    })
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Timeline))),
            )
            .child(div().flex_1())
            .child(
                icon_button("hidden", eye, t("Toggle hidden files"), theme)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_hidden(cx))),
            )
            .child(
                icon_button("close-explorer", "x", t("Close Explorer"), theme)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))),
            )
    }

    fn root_entry(&self) -> Option<Entry> {
        let path = self.root.clone()?;
        Some(Entry {
            name: Path::new(&path)
                .file_name()
                .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned()),
            path,
            is_dir: true,
            symlink: false,
        })
    }

    /// The rows on screen, top to bottom.
    fn shown(&self) -> Vec<Entry> {
        fn walk(explorer: &Explorer, folder: &str, rows: &mut Vec<Entry>) {
            let Some(directory) = explorer.listings.get(folder) else {
                return;
            };
            let mut entries: Vec<_> = directory.entries.iter().collect();
            entries.sort_by_key(|entry| !entry.is_dir);
            for entry in entries {
                if !explorer.hidden && entry.name.starts_with('.') {
                    continue;
                }
                rows.push(entry.clone());
                if entry.is_dir && explorer.expanded.contains(&entry.path) {
                    walk(explorer, &entry.path, rows);
                }
            }
        }
        let mut rows: Vec<Entry> = self.root_entry().into_iter().collect();
        if let Some(root) = &self.root {
            walk(self, root, &mut rows);
        }
        rows
    }

    /// Arrows, Enter and Escape on the focused tree, as in RaKit.
    fn tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        if keys.modifiers.platform {
            match keys.key.as_str() {
                "f" => {
                    cx.stop_propagation();
                    self.set_finding(true, window, cx);
                }
                "." => {
                    cx.stop_propagation();
                    if self.selected.is_some() {
                        self.menu = Some(point(px(40.), px(120.)));
                        cx.notify();
                    }
                }
                _ => {}
            }
            return;
        }
        if keys.modifiers.control || keys.modifiers.alt {
            return;
        }
        let rows = if self.finding && !self.find.read(cx).value().trim().is_empty() {
            self.found
                .as_ref()
                .map(|found| found.entries.clone())
                .unwrap_or_default()
        } else {
            self.shown()
        };
        let at = self
            .selected
            .as_ref()
            .and_then(|chosen| rows.iter().position(|row| row.path == chosen.path));
        let chosen = at.and_then(|at| rows.get(at)).cloned();
        let last = rows.len().saturating_sub(1);
        let to = match keys.key.as_str() {
            "down" => Some(at.map_or(0, |at| (at + 1).min(last))),
            "up" => Some(at.map_or(0, |at| at.saturating_sub(1))),
            "home" => Some(0),
            "end" => Some(last),
            "escape" => {
                cx.stop_propagation();
                if self.finding {
                    self.set_finding(false, window, cx);
                } else {
                    cx.emit(Event::Close);
                }
                return;
            }
            "enter" | "space" | "left" | "right" => None,
            _ => return,
        };
        cx.stop_propagation();
        if let Some(to) = to {
            if let Some(entry) = rows.get(to).cloned() {
                self.scroll.scroll_to_item(to);
                self.select(entry, cx);
            }
            return;
        }
        let Some(entry) = chosen else {
            return;
        };
        let root = self.root.as_deref() == Some(entry.path.as_str());
        let open = root || self.expanded.contains(&entry.path);
        match keys.key.as_str() {
            "right" if entry.is_dir && !entry.symlink && !open => {
                self.toggle_folder(entry.path, window, cx);
            }
            "right" if entry.is_dir => {
                let child = rows.get(at.unwrap_or_default() + 1).cloned();
                if let Some(child) =
                    child.filter(|child| Path::new(&child.path).starts_with(&entry.path))
                {
                    self.scroll.scroll_to_item(at.unwrap_or_default() + 1);
                    self.select(child, cx);
                }
            }
            "left" if entry.is_dir && open && !root => {
                self.toggle_folder(entry.path, window, cx);
            }
            "left" => {
                let parent = Path::new(&entry.path)
                    .parent()
                    .and_then(|parent| rows.iter().position(|row| Path::new(&row.path) == parent));
                if let Some(at) = parent {
                    self.scroll.scroll_to_item(at);
                    self.select(rows[at].clone(), cx);
                }
            }
            "enter" | "space" if entry.is_dir && !entry.symlink && !root => {
                self.toggle_folder(entry.path, window, cx);
            }
            "enter" | "space" if !entry.is_dir && !entry.symlink => {
                self.open_file(entry.path, window, cx)
            }
            _ => {}
        }
    }

    fn context_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let position = self.menu?;
        let entry = self.selected.clone()?;
        let root = self.root.clone()?;
        let is_root = entry.path == root;
        let usable = !entry.symlink && self.remote.as_ref().is_none_or(|remote| remote.idle());
        let relative = entry
            .path
            .strip_prefix(&root)
            .map(|path| path.trim_start_matches('/'))
            .filter(|path| !path.is_empty())
            .unwrap_or(".")
            .to_owned();
        type Run = Box<dyn Fn(&mut Explorer, &mut Window, &mut Context<Explorer>)>;
        let mut items: Vec<(&'static str, bool, bool, Run)> = Vec::new();
        let mut item = |label, enabled, separated, run: Run| {
            items.push((label, enabled, separated, run));
        };
        item(
            t("New file"),
            usable,
            false,
            Box::new(|this, window, cx| this.start_naming(Naming::New, window, cx)),
        );
        if entry.is_dir {
            let path = entry.path.clone();
            item(
                t("cd to directory"),
                usable,
                true,
                Box::new(move |_, _, cx| cx.emit(Event::Cd(path.clone()))),
            );
            let path = entry.path.clone();
            item(
                t("Open in new tab"),
                usable && (!self.ssh_context || self.ssh_saved),
                false,
                Box::new(move |_, _, cx| cx.emit(Event::NewTab(path.clone()))),
            );
        }
        let path = PathBuf::from(&entry.path);
        item(
            t(if cfg!(target_os = "linux") {
                "Show in file manager"
            } else {
                "Reveal in Finder"
            }),
            usable && !self.ssh_context,
            false,
            Box::new(move |_, _, cx| cx.reveal_path(&path)),
        );
        item(
            t("Rename"),
            usable && !is_root,
            false,
            Box::new(|this, window, cx| this.start_naming(Naming::Rename, window, cx)),
        );
        item(
            "Delete",
            usable && !is_root,
            false,
            Box::new(|this, window, cx| this.delete(window, cx)),
        );
        item(
            t("Insert path"),
            usable,
            true,
            Box::new(|this, _, cx| this.insert_path(cx)),
        );
        let copy = |text: String| -> Run {
            Box::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())))
        };
        item(t("Copy path"), true, true, copy(entry.path.clone()));
        item(t("Copy relative path"), true, false, copy(relative));
        let rows = items
            .into_iter()
            .enumerate()
            .map(|(index, (label, enabled, separated, run))| {
                let scope = self.scope.clone();
                div()
                    .flex()
                    .flex_col()
                    .when(separated, |group| {
                        group.child(div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line)))
                    })
                    .child(
                        div()
                            .id(("explorer-menu", index))
                            .px(px(8.))
                            .py(px(5.))
                            .rounded(px(4.))
                            .when(!enabled, |row| row.opacity(0.4))
                            .when(enabled, |row| {
                                row.cursor_pointer()
                                    .hover(move |row| row.bg(rgb(theme.accent_soft)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if scope.load(Ordering::Acquire) {
                                            return;
                                        }
                                        this.menu = None;
                                        run(this, window, cx);
                                        cx.notify();
                                    }))
                            })
                            .child(label),
                    )
            })
            .collect::<Vec<_>>();
        let menu = div()
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(170.))
            .p(px(5.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .shadow_lg()
            .text_size(ui_text(12.))
            .line_height(ui_text(17.))
            .text_color(rgb(theme.text))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(4.))
                    .child(menu.menu_in("explorer-menu")),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// Files whose name matched ⌘F.
    fn find_results(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let note = |text: &str| {
            div()
                .px(px(8.))
                .py(px(4.))
                .text_color(rgb(theme.muted))
                .child(text.to_owned())
                .into_any_element()
        };
        let Some(found) = &self.found else {
            return vec![note(t("Searching…"))];
        };
        let root = self.root.clone().unwrap_or_default();
        let mut rows: Vec<AnyElement> = found
            .entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let (glyph, color) = file_icon(&entry.name, theme);
                let relative = entry
                    .path
                    .strip_prefix(&root)
                    .unwrap_or(&entry.path)
                    .trim_start_matches('/')
                    .to_owned();
                let (click, path) = (entry.clone(), entry.path.clone());
                let scope = self.scope.clone();
                let chosen = self.selected.as_ref().is_some_and(|s| s.path == entry.path);
                row(("found", index), chosen, theme)
                    .h(px(36.))
                    .px(px(8.))
                    .child(icon(glyph, 14., color))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().child(entry.name.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(ui_text(10.))
                                    .text_color(rgb(theme.muted))
                                    .child(relative),
                            ),
                    )
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        if scope.load(Ordering::Acquire) {
                            return;
                        }
                        this.focus.focus(window, cx);
                        this.select(click.clone(), cx);
                        if event.click_count() > 1 {
                            this.open_file(path.clone(), window, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        if rows.is_empty() {
            rows.push(note(t("No matching files.")));
        } else if found.limited {
            rows.push(note(t("Search results are limited.")));
        }
        rows
    }
}

impl Explorer {
    fn file_panel(&self, theme: Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let filtering = self.finding && !self.find.read(cx).value().trim().is_empty();
        let rows = if self.searching {
            self.results(theme, cx)
        } else if filtering {
            self.find_results(theme, cx)
        } else {
            self.files(theme, cx)
        };
        let limited = if self.searching {
            self.matches.as_ref().is_some_and(|m| m.limited)
        } else if filtering {
            self.found.as_ref().is_some_and(|found| found.limited)
        } else {
            self.listings.values().any(|listing| listing.limited)
        };
        let status = self.error.clone().or_else(|| {
            if self.uploading.is_some() {
                Some("Uploading…".into())
            } else if self.loading {
                Some(t("Loading…").into())
            } else if self.ssh_context && self.root.is_none() {
                Some("Waiting for the SSH directory.".into())
            } else if self.root.is_none() {
                Some("Waiting for the shell directory.".into())
            } else if limited {
                Some("Showing partial results.".into())
            } else if self.searching && self.matches.is_some() && rows.is_empty() {
                Some(t("No matches.").into())
            } else {
                None
            }
        });
        let toggle = |id: &'static str, label: &'static str, on: bool| {
            link(id, label, theme)
                .h(px(20.))
                .flex()
                .items_center()
                .when(on, |item| item.bg(rgb(theme.accent_soft)))
        };
        // The chosen entry and what it weighs.
        let footer = self.selected.as_ref().map(|entry| {
            let size = match self.size {
                None if entry.symlink => String::new(),
                None => t("Calculating size…").to_owned(),
                Some((bytes, false)) => file_size(bytes),
                Some((bytes, true)) => tf("Partial · {0}", &[&file_size(bytes)]),
            };
            (entry.name.clone(), size)
        });
        let root = self.root.clone().filter(|_| self.accepts_drops());
        let drop_scope = self.scope.clone();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(self.naming.is_some(), |panel| {
                panel.child(div().p(px(6.)).child(crate::ui::text_field(
                    &self.name,
                    t("File name"),
                    None,
                    Vec::new(),
                    window,
                    cx,
                    theme,
                )))
            })
            .when(self.searching, |panel| {
                let case = toggle("search-case", "Aa", self.case_sensitive)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.case_sensitive = !this.case_sensitive;
                        this.search(window, cx);
                        cx.notify();
                    }))
                    .into_any_element();
                let regex = toggle("search-regex", ".*", self.regex)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.regex = !this.regex;
                        this.search(window, cx);
                        cx.notify();
                    }))
                    .into_any_element();
                panel.child(div().px(px(ui::GAP)).pb(px(4.)).child(ui::text_field(
                    &self.query,
                    t("Global Search"),
                    Some("search"),
                    vec![case, regex],
                    window,
                    cx,
                    theme,
                )))
            })
            .when(self.finding && !self.searching, |panel| {
                let close = icon_button("close-find", "x", t("Close search"), theme)
                    .size(px(20.))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.set_finding(false, window, cx)),
                    )
                    .into_any_element();
                panel.child(
                    div()
                        .px(px(ui::GAP))
                        .pb(px(4.))
                        .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                            cx.stop_propagation();
                            this.set_finding(false, window, cx);
                        }))
                        .child(ui::text_field(
                            &self.find,
                            t("Find in Explorer"),
                            Some("search"),
                            vec![close],
                            window,
                            cx,
                            theme,
                        )),
                )
            })
            .child(
                div()
                    .id("explorer-rows")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .py(px(3.))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::tree_key))
                    .when_some(root, |tree, root| {
                        // Dropped on the empty part of the tree: into the root.
                        tree.on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
                            if !drop_scope.load(Ordering::Acquire) {
                                this.import(root.clone(), paths.paths().to_vec(), window, cx);
                            }
                        }))
                    })
                    .children(rows),
            )
            .children(status.map(|status| {
                div()
                    .px(px(8.))
                    .py(px(3.))
                    .text_color(rgb(theme.muted))
                    .child(status)
            }))
            .child(
                div()
                    .h(px(24.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .px(px(8.))
                    .text_size(ui_text(11.))
                    .text_color(rgb(theme.muted))
                    .when(self.ssh_context, |footer| footer.child("SSH"))
                    .children(footer.map(|(name, size)| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .justify_between()
                            .gap(px(8.))
                            .child(div().min_w_0().truncate().child(name))
                            .child(div().flex_none().child(size))
                    })),
            )
            .into_any_element()
    }
}

impl Explorer {
    pub(crate) fn restore_width(&mut self, width: f32) {
        self.width = width.clamp(160., 420.);
    }

    pub(crate) fn width(&self) -> Pixels {
        px(self.width)
    }

    /// The handle in the gap after the sidebar card; the workspace places it.
    pub(crate) fn handle(&self, theme: Theme) -> Stateful<Div> {
        ui::between_cards(resize_handle(
            "explorer-resize",
            Axis::Horizontal,
            HandleLine::Gap,
            false,
            theme,
        ))
        .on_drag(Resize, |_, _, _, cx| cx.new(|_| Resize))
    }
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let sidebar = div()
            .relative()
            .w(px(self.width))
            .flex_none()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(Prefs::get(cx).surface_fill(theme.terminal.background))
            .child(self.header(theme, cx))
            .child(if self.timeline {
                self.timeline_pane.clone().map_or_else(
                    || {
                        div()
                            .p(px(8.))
                            .child(t("No commands to show."))
                            .into_any_element()
                    },
                    |pane| pane.update(cx, |pane, cx| pane.render_timeline(window, cx)),
                )
            } else {
                self.file_panel(theme, window, cx)
            });
        div()
            .flex()
            .flex_none()
            .min_h_0()
            .text_size(ui_text(12.))
            .text_color(rgb(theme.text))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Resize>, _, cx| {
                let width = f32::from(event.event.position.x - event.bounds.left());
                this.width = width.clamp(WIDTH.0, WIDTH.1);
                cx.notify();
            }))
            .child(sidebar)
            .children(self.context_menu(theme, cx))
    }
}
