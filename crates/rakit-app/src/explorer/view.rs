//! Rendering of the Explorer.

mod keyboard;
mod menu;
mod results;
mod tree;

use super::{DraggedPath, Event, Explorer, Mark, Naming};
use crate::motion::{Motion, timing};
use crate::prefs::ui_text;
use crate::ui;
use crate::ui::{HandleLine, resize_handle};
use crate::{
    icons::{icon, icon_button},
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

fn row(id: impl Into<ElementId>, selected: bool, theme: Theme) -> Stateful<Div> {
    ui::list_row(id, selected, theme)
        .h(px(ROW))
        .mx(px(ui::GAP))
        .my(px(1.))
        .gap(px(5.))
        .pr(px(8.))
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
    fn header(&self, theme: Theme, cx: &mut Context<Self>) -> Div {
        let segment = |id: &'static str, glyph: &'static str, label: &'static str, on: bool| {
            ui::icon_segment(id, glyph, label, label, on, theme).w(px(ui::CONTROL_HEIGHT))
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
                segment(
                    "files-tab",
                    "folder",
                    t("Explorer"),
                    !self.timeline && !self.searching,
                )
                .on_click(cx.listener(|this, _, window, cx| this.show_search(false, window, cx))),
            )
            .when(self.root.is_some(), |bar| {
                bar.child(
                    segment(
                        "search-tab",
                        "search",
                        t("Global Search"),
                        !self.timeline && self.searching,
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| this.show_search(true, window, cx)),
                    ),
                )
            })
            .child(
                segment(
                    "timeline-tab",
                    "rotate-ccw-clock",
                    t("Command Timeline"),
                    self.timeline,
                )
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

        let toggle =
            |id: &'static str, label: &'static str, on: bool| ui::chip(id, label, on, true, theme);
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
                    .aria_label(t("Match case"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.case_sensitive = !this.case_sensitive;
                        this.search(window, cx);
                        cx.notify();
                    }))
                    .into_any_element();
                let regex = toggle("search-regex", ".*", self.regex)
                    .aria_label(t("Use regular expression"))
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
