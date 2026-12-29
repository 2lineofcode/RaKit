//! The icons the original RaKit draws (see `assets/icons/LICENSE-CODICONS`).

use gpui::{prelude::*, *};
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
    "lock",
    "keyboard",
    "list-flat",
    "references",
    "symbol-event",
    "symbol-field",
    "table",
    "discard",
    "redo",
    "dock",
    "docker-overview",
    "docker-container",
    "docker-compose",
    "docker-layers",
    "docker-volume",
    "docker-network",
    "docker-logs",
    "docker-pause",
    "docker-shell",
    "docker-start",
    "docker-stop",
    "docker-restart",
    "ellipsis",
    "apps",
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
    "sync-scroll",
    "x",
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(if path == "app-icon.png" {
            Some(Cow::Borrowed(include_bytes!("../assets/app-icon.png")))
        } else {
            // gpui-component's checkbox and toasts ask for marks by these paths.
            let path = match path {
                "icons/close.svg" => "x",
                "icons/info.svg" => "info",
                "icons/circle-check.svg" => "check",
                "icons/circle-x.svg" => "error",
                "icons/triangle-alert.svg" => "warning",
                "icons/check.svg" => "check",
                "icons/minus.svg" => "minus",
                path => path,
            };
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

pub use crate::ui::{icon_button, icon_button_base};

/// `~/…` for paths under the home folder.
pub fn short_path(path: &str) -> String {
    short_home(path, &std::env::var("HOME").unwrap_or_default())
}

/// `short_path` with the home folder of another machine; empty when unknown.
pub fn short_home(path: &str, home: &str) -> String {
    if home.len() > 1 && path == home {
        return "~".into();
    }
    path.strip_prefix(home)
        .filter(|rest| home.len() > 1 && rest.starts_with('/'))
        .map_or_else(|| path.to_owned(), |rest| format!("~{rest}"))
}
