//! The History, Branches, Stashes and Pull Requests tabs.

mod commits;
mod detail;
mod files;
mod lists;
mod menu;

use super::selection::Row;
use super::{Ask, GitPanel, Loaded, Menu, Picked, Source, Tab, date, diff_rows, graph, view};
use crate::motion::{self, Motion};
use crate::prefs::ui_text;
use crate::ui;
use crate::{explorer::view::file_icon, icons::icon};
use gpui::{prelude::*, *};
use rakit_core::i18n::t;
use rakit_core::theme::Theme;
use rakit_terminal::git::history;

const ROW: f32 = 44.;
const LANE: f32 = 12.;
/// The six graph colors of RaKit's history.
const LANES: [u32; 6] = [0x5c92d9, 0x62a971, 0xc29735, 0xa578d7, 0xd46c9a, 0x29a2ad];

fn empty(text: &str, theme: Theme) -> AnyElement {
    div()
        .flex_none()
        .p(px(12.))
        .text_color(rgb(theme.secondary))
        .child(text.to_owned())
        .into_any_element()
}

fn label(text: String, theme: Theme) -> Div {
    div()
        .flex_none()
        .px(px(12.))
        .py(px(6.))
        .text_size(ui_text(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme.secondary))
        .child(text)
}

fn pill(text: String, theme: Theme) -> Div {
    ui::badge(text, Some(theme.accent), theme)
        .text_size(ui_text(10.))
        .line_height(ui_text(12.))
        .font_weight(FontWeight::MEDIUM)
}

fn ref_badge(text: &str, kind: &str, theme: Theme) -> Div {
    let tone = (!matches!(kind, "remote" | "tag")).then_some(theme.accent);
    ui::badge(text.to_owned(), tone, theme)
        .flex_shrink(1.)
        .min_w_0()
        .text_size(ui_text(10.))
        .line_height(ui_text(12.))
        .font_weight(FontWeight::MEDIUM)
        .truncate()
}

/// `feat(git): subject` as its type and the rest.
fn conventional(subject: &str) -> Option<(&str, &str)> {
    const TYPES: [&str; 11] = [
        "feat", "fix", "chore", "docs", "refactor", "test", "perf", "build", "ci", "style",
        "revert",
    ];
    let (head, rest) = subject.split_once(": ")?;
    let name = head.trim_end_matches('!');
    let name = match name.split_once('(') {
        Some((name, scope)) if scope.ends_with(')') => name,
        Some(_) => return None,
        None => name,
    };
    let rest = rest.trim_start();
    (TYPES.contains(&name) && !rest.is_empty()).then_some((head, rest))
}

fn kind_chip(kind: String, theme: Theme) -> Div {
    let color = match kind.split(['(', '!']).next() {
        Some("feat") => theme.success,
        Some("fix" | "revert") => theme.warning,
        Some("refactor" | "perf") => theme.accent,
        _ => theme.secondary,
    };
    // The type stays whole; a long ref beside it gives way instead.
    div()
        .flex_none()
        .px(px(5.))
        .rounded(px(4.))
        .bg(rgba((color << 8) | 0x22))
        .text_color(rgb(color))
        .text_size(ui_text(10.))
        .line_height(ui_text(14.))
        .font_weight(FontWeight::MEDIUM)
        .child(kind)
}

/// The first letter of the author in a tinted circle.
fn avatar(author: &str) -> Div {
    let initial: String = author
        .trim()
        .chars()
        .next()
        .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().collect());
    let color = LANES[author.bytes().map(usize::from).sum::<usize>() % LANES.len()];
    div()
        .flex_none()
        .size(px(32.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba((color << 8) | 0x33))
        .text_color(rgb(color))
        .text_size(ui_text(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(initial)
}

#[cfg(test)]
mod tests {
    use super::conventional;

    #[test]
    fn splits_only_conventional_subjects() {
        assert_eq!(
            conventional("chore(docs): update"),
            Some(("chore(docs)", "update"))
        );
        assert_eq!(conventional("feat!: drop it"), Some(("feat!", "drop it")));
        for other in [
            "Merge branch: main",
            "fix(: broken",
            "feat: ",
            "plain subject",
        ] {
            assert_eq!(conventional(other), None, "{other}");
        }
    }

    #[gpui::test]
    fn copy_hash_uses_full_commit_id(cx: &mut gpui::TestAppContext) {
        use super::{GitPanel, Picked, Tab};
        use crate::prefs::Prefs;
        let hash = "0123456789abcdef0123456789abcdef01234567";
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Default::default()));
        });
        let (_panel, cx) = cx.add_window_view(|window, cx| {
            let mut panel = GitPanel::new(window, cx);
            panel.tab = Tab::History;
            panel.picked = Some(Picked {
                hash: hash.into(),
                subject: "fix: example".into(),
                author: "Test".into(),
                timestamp: 1,
                refs: Vec::new(),
                stash: false,
            });
            panel
        });
        cx.simulate_resize(gpui::size(gpui::px(1150.), gpui::px(850.)));
        cx.run_until_parked();
        let button = cx.debug_bounds("copy-hash").expect("commit hash button");
        cx.simulate_click(button.center(), Default::default());
        cx.run_until_parked();
        let copied = cx.read_from_clipboard().and_then(|item| item.text());
        assert_eq!(copied.as_deref(), Some(hash));
    }
}
