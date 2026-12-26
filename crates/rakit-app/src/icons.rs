//! The icons the original RaKit draws (see `assets/icons/LICENSE-CODICONS`).

use gpui::{prelude::*, *};
use gpui_kit::component::tooltip::Tooltip;
use rakit_core::theme::Theme;
use std::borrow::Cow;

macro_rules! assets {
    ($($name:literal,)*) => {
        fn bundled(path: &str) -> Option<&'static [u8]> {
            match path {
                $($name => Some(include_bytes!(concat!("../assets/icons/", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}

assets![
    "agent-antigravity",
    "agent-claude",
    "agent-codex",
    "agent-copilot",
    "agent-cursor",
    "agent-gemini",
    "agent-opencode",
    "attach",
    "book",
    "bookmark",
    "sparkles",
    "chevron-left",
    "cloud-download",
    "cloud-upload",
    "disconnect",
    "new-folder",
    "vm",
    "arrow-right",
    "arrow-up",
    "bell",
    "case-sensitive",
    "check",
    "chevron-down",
    "chevron-right",
    "code",
    "chevron-up",
    "color-mode",
    "copy",
    "corner-up-left",
    "cursor",
    "database",
    "driver-sqlite",
    "key",
    "list-flat",
    "references",
    "symbol-event",
    "symbol-field",
    "table",
    "discard",
    "dock",
    "ellipsis",
    "eye",
    "exclude",
    "eye-off",
    "file",
    "file-binary",
    "file-code",
    "file-config",
    "file-diff",
    "file-image",
    "file-pdf",
    "file-text",
    "file-zip",
    "files",
    "filter",
    "flame",
    "filter-filled",
    "filter-outline",
    "flag",
    "folder",
    "folder-open",
    "git-branch",
    "git-pull-request",
    "gripper",
    "hierarchy",
    "loader",
    "lang-c",
    "lang-cpp",
    "lang-css",
    "lang-dart",
    "lang-docker",
    "lang-git",
    "lang-go",
    "lang-html",
    "lang-java",
    "lang-javascript",
    "lang-json",
    "lang-markdown",
    "lang-php",
    "lang-python",
    "lang-react",
    "lang-ruby",
    "lang-rust",
    "lang-shell",
    "lang-swift",
    "lang-toml",
    "lang-typescript",
    "lang-yaml",
    "list",
    "list-tree",
    "list-filter",
    "lightbulb",
    "list-selection",
    "menu-network",
    "menu-settings",
    "menu-ssh",
    "minus",
    "monitor",
    "map",
    "moon",
    "panel-left",
    "panel-left-open",
    "pencil",
    "pin",
    "plus",
    "regex",
    "refresh",
    "play",
    "debug-stop",
    "arrow-left",
    "rotate-ccw-clock",
    "save",
    "save-as",
    "screen-full",
    "screen-normal",
    "search",
    "server",
    "settings",
    "square-pen",
    "star",
    "star-fill",
    "sun",
    "tab-corner-left",
    "tab-corner-right",
    "terminal",
    "text-cursor-input",
    "trash",
    "window",
    "chip",
    "apple",
    "clock",
    "pulse",
    "circuit-board",
    "radio-tower",
    "notebook",
    "link-external",
    "warning",
    "error",
    "info",
    "plug",
    "globe",
    "debug-restart",
    "layout-sidebar-left",
    "layout-sidebar-left-off",
    "arrow-down",
    "x",
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(if path == "app-icon.png" {
            Some(Cow::Borrowed(include_bytes!("../assets/app-icon.png")))
        } else {
            bundled(path).map(Cow::Borrowed)
        })
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub fn icon(name: &'static str, size: f32, color: u32) -> Svg {
    svg()
        .path(name)
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

/// A square button showing one icon, named by its tooltip.
pub fn icon_button(
    id: impl Into<ElementId>,
    name: &'static str,
    label: impl Into<SharedString>,
    theme: Theme,
) -> Stateful<Div> {
    let label = label.into();
    icon_button_base(id, name, theme)
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
}

pub(crate) fn icon_button_base(
    id: impl Into<ElementId>,
    name: &'static str,
    theme: Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |item| item.bg(rgb(theme.raised)))
        .child(icon(name, 16., theme.secondary))
}

/// `~/…` for paths under the home folder.
pub fn short_path(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if path == home => "~".into(),
        Ok(home) => path
            .strip_prefix(&home)
            .filter(|rest| rest.starts_with('/'))
            .map_or_else(|| path.to_owned(), |rest| format!("~{rest}")),
        Err(_) => path.to_owned(),
    }
}
