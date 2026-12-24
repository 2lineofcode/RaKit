//! Tab completion menu for the composer.

use super::Pane;
use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Enter, Escape, IndentInline, MoveDown, MoveUp};
use rakit_terminal::completion::{self, Suggestion};
use std::{
    ops::Range,
    sync::{Arc, atomic::AtomicBool},
};

const WIDTH: Pixels = px(330.);

pub(super) struct Menu {
    draft: String,
    range: Range<usize>,
    items: Vec<Suggestion>,
    selected: usize,
    scroll: ScrollHandle,
}

/// Cancels the lookup, and its Git child, when it is replaced or dropped.
pub(super) struct Lookup(Arc<AtomicBool>, #[allow(dead_code)] Task<()>);

impl Drop for Lookup {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

/// The longest start every replacement shares.
fn common(items: &[Suggestion]) -> &str {
    let mut prefix = items.first().map_or("", |item| item.insert.as_str());
    for item in items {
        let end = prefix
            .char_indices()
            .zip(item.insert.chars())
            .find(|((_, a), b)| a != b)
            .map_or(prefix.len().min(item.insert.len()), |((at, _), _)| at);
        prefix = &prefix[..end];
    }
    prefix
}

impl Pane {
    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.lookup = None;
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    /// The menu belongs to the draft it was opened for.
    pub(super) fn menu_outdated(&mut self, cx: &mut Context<Self>) {
        let value = self.composer.read(cx).value();
        if self.menu.as_ref().is_none_or(|menu| menu.draft != *value) {
            self.close_menu(cx);
        }
    }

    fn open_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.terminal.shell_context();
        if shell.busy {
            return;
        }
        let editor = self.composer.read(cx);
        let draft = editor.value().to_string();
        let cursor = editor.cursor();
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        let searched = cx.background_spawn({
            let draft = draft.clone();
            async move { completion::complete(&draft, cursor, &shell.catalog, &flag) }
        });
        let task = cx.spawn_in(window, async move |pane, cx| {
            let found = searched.await;
            let _ = pane.update_in(cx, |pane, window, cx| {
                let editor = pane.composer.read(cx);
                if *editor.value() != draft || editor.cursor() != cursor {
                    return;
                }
                let Ok(found) = found else {
                    return;
                };
                pane.menu = Some(Menu {
                    draft,
                    range: found.range,
                    items: found.items,
                    selected: 0,
                    scroll: ScrollHandle::new(),
                });
                pane.extend_or_accept(window, cx);
                cx.notify();
            });
        });
        self.lookup = Some(Lookup(stopped, task));
    }

    /// A single candidate is inserted; several first extend to their shared start.
    fn extend_or_accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.menu else {
            return;
        };
        match menu.items.len() {
            0 => self.menu = None,
            1 => self.accept(0, window, cx),
            _ => {
                let shared = common(&menu.items).to_owned();
                let typed = menu.draft.get(menu.range.clone()).unwrap_or_default();
                if shared.len() > typed.len() && shared.starts_with(typed) {
                    let range = menu.range.clone();
                    let draft = self.replace_range(range.clone(), &shared, window, cx);
                    if let Some(menu) = &mut self.menu {
                        menu.draft = draft;
                        menu.range = range.start..range.start + shared.len();
                    }
                }
            }
        }
    }

    /// Replace bytes of the draft and leave the caret after the replacement.
    pub(super) fn replace_range(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let draft = self.composer.read(cx).value().to_string();
        let (Some(head), Some(tail)) = (draft.get(..range.start), draft.get(range.end..)) else {
            return draft;
        };
        let head = format!("{head}{text}");
        let result = format!("{head}{tail}");
        let tail = tail.to_owned();
        self.composer.update(cx, |editor, cx| {
            // Setting a multiline value leaves the caret at the start.
            editor.set_value(tail, window, cx);
            editor.insert(head, window, cx);
        });
        result
    }

    fn accept(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        if let Some(item) = menu.items.get(index) {
            self.replace_range(menu.range.clone(), &item.insert, window, cx);
        }
        cx.notify();
    }

    fn step_menu(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let Some(menu) = &mut self.menu else {
            return false;
        };
        let count = menu.items.len();
        menu.selected = (menu.selected + if forward { 1 } else { count - 1 }) % count;
        menu.scroll.scroll_to_item(menu.selected);
        cx.notify();
        true
    }

    pub(super) fn completion_tab(
        &mut self,
        _: &IndentInline,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        if !self.step_menu(true, cx) {
            self.open_menu(window, cx);
        }
    }

    /// Shift+Tab steps back; Ctrl+Space opens the menu.
    pub(super) fn completion_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        if key.modifiers.shift && key.key == "tab" && self.step_menu(false, cx) {
            cx.stop_propagation();
        } else if key.modifiers.control && key.key == "space" {
            cx.stop_propagation();
            self.open_menu(window, cx);
        }
    }

    pub(super) fn completion_enter(
        &mut self,
        _: &Enter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A held Enter only takes the candidate; the next one runs the command.
        if let Some(menu) = &self.menu {
            let selected = menu.selected;
            cx.stop_propagation();
            self.accept(selected, window, cx);
        }
    }

    /// Arrows and Escape go to the open menu before history.
    pub(super) fn composer_up(
        &mut self,
        action: &MoveUp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.step_menu(false, cx) {
            cx.stop_propagation();
        } else {
            self.history_up(action, window, cx);
        }
    }

    pub(super) fn composer_down(
        &mut self,
        action: &MoveDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.step_menu(true, cx) {
            cx.stop_propagation();
        } else {
            self.history_down(action, window, cx);
        }
    }

    pub(super) fn composer_escape(
        &mut self,
        action: &Escape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu.is_some() {
            cx.stop_propagation();
            self.close_menu(cx);
        } else {
            self.history_cancel(action, window, cx);
        }
    }

    /// RaKit's completion popup, above the caret.
    pub(super) fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let theme = Prefs::get(cx).theme;
        let editor = self.composer.read(cx);
        let cursor = editor.cursor();
        let caret = editor.range_to_bounds(&(cursor..cursor))?;
        let rows = menu
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let selected = index == menu.selected;
                let (name, detail) = describe(item);
                let text = if selected {
                    theme.accent_contrast
                } else {
                    theme.text
                };
                let faint = if selected {
                    theme.accent_contrast
                } else {
                    theme.muted
                };
                div()
                    .id(("completion", index))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(3.))
                    .line_height(px(17.))
                    .text_color(rgb(text))
                    .cursor_pointer()
                    .map(|row| {
                        if selected {
                            row.bg(rgb(theme.accent))
                        } else {
                            row.hover(move |row| row.bg(rgb(theme.accent_soft)))
                        }
                    })
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.accept(index, window, cx)),
                    )
                    .child(icon(kind_icon(item), 14., faint))
                    .child(div().min_w_0().truncate().child(name))
                    .children(detail.map(|detail| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(".SystemUIFont")
                            .text_size(px(11.))
                            .text_color(rgb(faint))
                            .child(detail)
                    }))
            })
            .collect::<Vec<_>>();
        let popup = div()
            .occlude()
            .flex()
            .flex_col()
            .w(WIDTH)
            .max_h(px(185.))
            .overflow_hidden()
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(theme.control_border))
            .bg(rgb(theme.panel))
            .shadow(vec![BoxShadow {
                color: rgba(0x00000044).into(),
                offset: point(px(0.), px(-6.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .font_family("Menlo")
            .text_size(px(12.))
            .child(
                div()
                    .id("completions")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .p(px(4.))
                    .overflow_y_scroll()
                    .track_scroll(&menu.scroll)
                    .children(rows),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .py(px(1.))
                    .pl(px(9.))
                    .pr(px(4.))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .font_family(".SystemUIFont")
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted))
                    .child("↑ ↓ Navigate · ↵ Select")
                    .child(
                        icon_button("completions-close", "x", "Dismiss suggestions", theme)
                            .size(px(20.))
                            .on_click(cx.listener(|this, _, _, cx| this.close_menu(cx))),
                    ),
            );
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .position(point(caret.left(), caret.top() - px(4.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(popup),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

fn kind_icon(item: &Suggestion) -> &'static str {
    if item.is_dir {
        return "folder";
    }
    match item.kind.as_str() {
        "branch" => "git-branch",
        "tag" | "git_alias" => "code",
        "ssh" => "server",
        "option" => "flag",
        "command" | "subcommand" => "terminal",
        _ => "plus",
    }
}

/// The name with its matched letters marked, and the description if one adds to it.
fn describe(item: &Suggestion) -> (StyledText, Option<String>) {
    let kind = item.kind.as_str();
    let value = item.value.as_str();
    let path = matches!(kind, "path" | "file" | "directory");
    let start = match kind {
        "branch" | "tag" => value
            .rfind("..")
            .map(|at| at + 2)
            .filter(|at| *at < value.len())
            .unwrap_or(0),
        _ if item.is_dir || path => value
            .trim_end_matches('/')
            .rfind('/')
            .map_or(0, |at| at + 1),
        _ => 0,
    };
    let marked = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: None,
            wavy: false,
        }),
        ..Default::default()
    };
    let name = value[start..].to_owned();
    let highlights: Vec<_> = item
        .matches
        .iter()
        .filter(|range| range.end > start)
        .map(|range| range.start.saturating_sub(start)..range.end - start)
        .filter(|range| name.get(range.clone()).is_some())
        .map(|range| (range, marked))
        .collect();
    let detail = match kind {
        _ if item.is_dir || path || kind == "command" => None,
        "variable" => Some("Environment variable".to_owned()),
        "git_alias" => Some(format!("Alias for {}", item.detail)),
        "branch" => Some("Branch".to_owned()),
        "ssh" => Some("SSH host".to_owned()),
        "option" | "subcommand" | "argument" | "tag" => Some(item.detail.clone()),
        _ => None,
    };
    (
        StyledText::new(name).with_highlights(highlights),
        detail.filter(|detail| !detail.is_empty()),
    )
}
