//! Rendering of the Explorer.

use super::{Event, Explorer, Mark, Naming};
use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Input, Textarea};
use rakit_core::theme::Theme;
use rakit_terminal::explorer::Entry;
use std::path::{Path, PathBuf};

const ROW: f32 = 25.;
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

fn row(id: impl Into<ElementId>, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(ROW))
        .flex()
        .items_center()
        .gap(px(5.))
        .pr(px(8.))
        .cursor_pointer()
        .hover(move |row| row.bg(rgb(theme.raised)))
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
fn guides(depth: usize, theme: Theme) -> impl Iterator<Item = Div> {
    (0..depth).map(move |level| {
        div()
            .absolute()
            .top_0()
            .bottom_0()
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
        row(("entry", index), theme)
            .relative()
            .children(guides(depth, theme))
            .pl(px(8. + depth as f32 * 14.))
            .when(hidden_file, |row| row.italic())
            .when(
                hidden_file || entry.symlink || mark == Some(Mark::Ignored),
                |row| row.opacity(0.7),
            )
            .when(selected, |row| row.bg(rgb(theme.accent_soft)))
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
                    .child(div().min_w_0().truncate().child(entry.name.clone()))
                    .children(entry.symlink.then(|| div().flex_none().child("↗"))),
            )
            // A letter or dot keeps the status readable without color.
            .children(mark.filter(|mark| *mark != Mark::Ignored).map(|_| {
                div().flex_none().text_size(px(11.)).child(if entry.is_dir {
                    "•"
                } else {
                    letter
                })
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.selected = Some(click.clone());
                if click.symlink {
                } else if click.is_dir {
                    this.folder = Some(click.path.clone());
                    this.toggle_folder(click.path.clone(), window, cx);
                } else {
                    this.folder = Path::new(&click.path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().into_owned());
                    this.open_file(click.path.clone(), window, cx);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.selected = Some(menu.clone());
                    this.menu = Some(event.position);
                    cx.notify();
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
            if entry.is_dir && self.expanded.contains(&entry.path) {
                self.tree(&entry.path, depth + 1, rows, theme, cx);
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
        rows.push(
            row("tree-root", theme)
                .pl(px(8.))
                .child(
                    div()
                        .w(px(10.))
                        .child(icon("chevron-down", 10., theme.muted)),
                )
                .child(icon("folder", 14., theme.muted))
                .child(div().min_w_0().truncate().child(name))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.folder = this.root.clone();
                    this.selected = None;
                    this.reload(window, cx);
                }))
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
            rows.push(
                row(("match", index), theme)
                    .child(
                        div()
                            .flex_none()
                            .text_color(rgb(theme.muted))
                            .child(hit.line.to_string()),
                    )
                    .child(div().min_w_0().truncate().child(hit.text.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_file(path.clone(), window, cx)
                    }))
                    .into_any_element(),
            );
        }
        rows
    }

    fn preview_column(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.open.as_ref()?;
        let name = Path::new(&open.path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let changed = open.editable && *self.preview.read(cx).value() != open.original;
        let body = if open.image {
            div()
                .flex_1()
                .min_h_0()
                .p(px(8.))
                .child(
                    img(PathBuf::from(&open.path))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_h_0()
                .font_family(Prefs::get(cx).settings.font_family.clone())
                .child(
                    Textarea::new(&self.preview)
                        .appearance(false)
                        .readonly(!open.editable)
                        .h_full()
                        .aria_label("File preview"),
                )
                .into_any_element()
        };
        Some(
            div()
                .w(px(420.))
                .flex_none()
                .min_h_0()
                .flex()
                .flex_col()
                .bg(rgb(theme.terminal.background))
                .border_r_1()
                .border_color(rgb(theme.line))
                .child(
                    div()
                        .h(px(38.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(10.))
                        .border_b_1()
                        .border_color(rgb(theme.line))
                        .child(icon(
                            file_icon(&name, theme).0,
                            14.,
                            file_icon(&name, theme).1,
                        ))
                        .child(div().flex_1().min_w_0().truncate().child(name))
                        .when(changed, |bar| {
                            bar.child(
                                link("save-file", "Save", theme).on_click(
                                    cx.listener(|this, _, window, cx| this.save(window, cx)),
                                ),
                            )
                        })
                        .child(
                            icon_button("close-preview", "x", "Close preview", theme)
                                .on_click(cx.listener(|this, _, _, cx| this.close_preview(cx))),
                        ),
                )
                .child(body)
                .when(!open.editable && !open.image, |area| {
                    area.child(
                        div()
                            .px(px(10.))
                            .py(px(4.))
                            .text_color(rgb(theme.muted))
                            .child("Preview truncated; editing is off."),
                    )
                })
                .into_any_element(),
        )
    }

    fn header(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        // The selected segment joins the tree below it, like a tab.
        let segment = |id: &'static str, glyph: &'static str, searching: bool| {
            let on = self.searching == searching;
            div()
                .id(id)
                .w(px(28.))
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .rounded_t(px(6.))
                .when(on, |item| {
                    item.bg(rgb(theme.panel))
                        .border_1()
                        .border_b_0()
                        .border_color(rgb(theme.line))
                })
                .child(icon(
                    glyph,
                    16.,
                    if on { theme.accent } else { theme.secondary },
                ))
        };
        let eye = if self.hidden { "eye" } else { "eye-off" };
        div()
            .relative()
            .h(px(38.))
            .flex_none()
            .flex()
            .items_end()
            .gap(px(3.))
            .pl(px(10.))
            .pr(px(6.))
            .bg(rgb(theme.frame))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.))
                    .bg(rgb(theme.line)),
            )
            .child(
                segment("files-tab", "folder", false).on_click(
                    cx.listener(|this, _, window, cx| this.show_search(false, window, cx)),
                ),
            )
            .child(
                segment("search-tab", "search", true).on_click(
                    cx.listener(|this, _, window, cx| this.show_search(true, window, cx)),
                ),
            )
            .child(
                div()
                    .id("timeline-tab")
                    .w(px(28.))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon("rotate-ccw-clock", 16., theme.secondary))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Timeline))),
            )
            .child(div().flex_1())
            .child(
                icon_button("hidden", eye, "Toggle hidden files", theme)
                    .mb(px(5.))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_hidden(cx))),
            )
            .child(
                icon_button("close-explorer", "x", "Close Explorer", theme)
                    .mb(px(5.))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Close))),
            )
    }

    fn context_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let position = self.menu?;
        let item = |id: &'static str, label: &'static str| {
            link(id, label, theme)
                .px(px(8.))
                .py(px(4.))
                .text_color(rgb(theme.text))
        };
        let new_entry =
            item("new-entry", "New file or folder").on_click(cx.listener(|this, _, window, cx| {
                this.menu = None;
                this.start_naming(Naming::New, window, cx);
            }));
        let menu = div()
            .occlude()
            .flex()
            .flex_col()
            .p_1()
            .min_w(px(150.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.panel))
            .shadow_md()
            .text_size(px(12.))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .child(new_entry)
            .child(
                item("insert-path", "Insert path").on_click(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    this.insert_path(cx);
                })),
            )
            .child(
                item("rename-entry", "Rename").on_click(cx.listener(|this, _, window, cx| {
                    this.menu = None;
                    this.start_naming(Naming::Rename, window, cx);
                })),
            )
            .child(item("delete-entry", "Move to Trash").on_click(cx.listener(
                |this, _, window, cx| {
                    this.menu = None;
                    this.delete(window, cx);
                },
            )));
        Some(
            deferred(anchored().position(position).child(menu))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

impl Render for Explorer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Prefs::get(cx).theme;
        let rows = if self.searching {
            self.results(theme, cx)
        } else {
            self.files(theme, cx)
        };
        let limited = if self.searching {
            self.matches.as_ref().is_some_and(|m| m.limited)
        } else {
            self.listings.values().any(|listing| listing.limited)
        };
        let status = self.error.clone().or_else(|| {
            if self.loading {
                Some("Loading…".into())
            } else if self.root.is_none() {
                Some("Waiting for the shell directory.".into())
            } else if limited {
                Some("Showing partial results.".into())
            } else if self.searching && self.matches.is_some() && rows.is_empty() {
                Some("No matches.".into())
            } else {
                None
            }
        });
        let toggle = |id: &'static str, label: &'static str, on: bool| {
            link(id, label, theme).when(on, |item| item.bg(rgb(theme.accent_soft)))
        };
        let footer = self
            .selected
            .as_ref()
            .map(|entry| crate::icons::short_path(&entry.path))
            .unwrap_or_default();
        let sidebar = div()
            .relative()
            .w(px(self.width))
            .flex_none()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(rgb(theme.panel))
            .border_r_1()
            .border_color(rgb(theme.line))
            .child(self.header(theme, cx))
            .when(self.naming.is_some(), |panel| {
                panel.child(
                    div()
                        .p(px(6.))
                        .child(Input::new(&self.name).aria_label("File name")),
                )
            })
            .when(self.searching, |panel| {
                panel.child(
                    div()
                        .p(px(6.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(Input::new(&self.query).aria_label("Global Search"))
                        .child(
                            div()
                                .flex()
                                .gap(px(4.))
                                .child(toggle("search-case", "Aa", self.case_sensitive).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.case_sensitive = !this.case_sensitive;
                                        this.search(window, cx);
                                        cx.notify();
                                    }),
                                ))
                                .child(toggle("search-regex", ".*", self.regex).on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.regex = !this.regex;
                                        this.search(window, cx);
                                        cx.notify();
                                    }),
                                )),
                        ),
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
                    .px(px(8.))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .text_size(px(11.))
                    .text_color(rgb(theme.muted))
                    .child(div().truncate().child(footer)),
            )
            .child(
                div()
                    .id("explorer-resize")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-1.))
                    .w(px(6.))
                    .cursor_col_resize()
                    .hover(move |handle| handle.bg(rgba((theme.accent << 8) | 0x60)))
                    .on_drag(Resize, |_, _, _, cx| cx.new(|_| Resize)),
            );
        div()
            .flex()
            .flex_none()
            .min_h_0()
            .text_size(px(12.))
            .text_color(rgb(theme.text))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Resize>, _, cx| {
                let width = f32::from(event.event.position.x - event.bounds.left());
                this.width = width.clamp(WIDTH.0, WIDTH.1);
                cx.notify();
            }))
            // Keys typed in the Explorer must not reach the shell.
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.platform && event.keystroke.key == "s" {
                    this.save(window, cx);
                }
                cx.stop_propagation();
            }))
            .child(sidebar)
            .children(self.preview_column(theme, cx))
            .children(self.context_menu(theme, cx))
    }
}
