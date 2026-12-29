//! Tab completion menu for the composer.

use super::Pane;
use crate::motion::Motion;
use crate::prefs::ui_text;
use crate::{
    icons::{icon, icon_button},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Enter, Escape, IndentInline, MoveDown, MoveUp, OutdentInline};
use rakit_core::i18n::{t, tf};
use rakit_core::{DataDir, ssh};
use rakit_terminal::{
    ShellContext,
    completion::{self, SavedHost, ShellCatalog, Suggestion},
};
use std::{
    ops::Range,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

const WIDTH: Pixels = px(330.);

pub(super) struct Menu {
    source: Source,
    draft: String,
    cursor: usize,
    selection: Range<usize>,
    range: Range<usize>,
    items: Vec<Suggestion>,
    selected: usize,
    scroll: ScrollHandle,
    /// Asked for with Tab, not opened by typing.
    explicit: bool,
}

struct Source {
    session: u64,
    revision: u64,
    catalog: Arc<ShellCatalog>,
}

impl Source {
    fn ready_catalog(shell: &ShellContext) -> Option<&Arc<ShellCatalog>> {
        if shell.busy || shell.remote != (shell.remote_session != 0) {
            return None;
        }
        Some(if shell.remote {
            &shell.remote_catalog
        } else {
            &shell.catalog
        })
    }

    fn at_prompt(shell: &ShellContext) -> Option<Self> {
        Some(Self {
            session: shell.remote_session,
            revision: shell.prompt_revision,
            catalog: Self::ready_catalog(shell)?.clone(),
        })
    }

    fn is_current(&self, shell: &ShellContext) -> bool {
        self.session == shell.remote_session
            && self.revision == shell.prompt_revision
            && Self::ready_catalog(shell).is_some_and(|catalog| Arc::ptr_eq(catalog, &self.catalog))
    }
}

/// Cancels the lookup, and its Git child, when it is replaced or dropped.
pub(super) struct Lookup(Arc<AtomicBool>, #[allow(dead_code)] Task<()>);

impl Drop for Lookup {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

fn saved_hosts() -> Vec<SavedHost> {
    let hosts = DataDir::from_env()
        .ok()
        .and_then(|data| ssh::hosts(&data).ok());
    hosts
        .unwrap_or_default()
        .into_iter()
        .map(|host| SavedHost {
            label: host.label,
            address: host.address,
            username: host.username,
        })
        .collect()
}

/// The longest start every replacement shares.
fn common<'a>(items: &[&'a Suggestion]) -> &'a str {
    let mut prefix = items.first().map_or("", |item| item.insert.as_str());
    for item in items {
        let end = prefix
            .char_indices()
            .zip(item.insert.chars())
            .find(|((_, a), b)| a != b)
            .map_or(prefix.len().min(item.insert.len()), |((at, _), _)| at);
        prefix = &prefix[..end];
    }
    // Never stop in the middle of an escape.
    if prefix.chars().rev().take_while(|c| *c == '\\').count() % 2 == 1 {
        prefix = &prefix[..prefix.len() - 1];
    }
    prefix
}

/// The replacement without the space the engine adds after a finished word.
fn bare(item: &Suggestion) -> &str {
    if item.is_dir || item.insert.ends_with("\\ ") {
        return &item.insert;
    }
    item.insert.strip_suffix(' ').unwrap_or(&item.insert)
}

impl Pane {
    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.lookup = None;
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn menu_open(&self) -> bool {
        self.current_menu().is_some()
    }

    fn current_menu(&self) -> Option<&Menu> {
        self.menu
            .as_ref()
            .filter(|menu| menu.source.is_current(&self.terminal.shell_context()))
    }

    /// An edit narrows the open menu, or opens it when completing while typing.
    pub(super) fn draft_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.is_some() && !self.menu_open() {
            self.close_menu(cx);
        }
        let editor = self.composer.read(cx);
        let value = editor.value().to_string();
        if value.starts_with("?? ") {
            self.close_menu(cx);
            return;
        }
        let typing = Prefs::get(cx).settings.completions_while_typing
            && editor.cursor() == value.len()
            && value.len() >= 2;
        // Text set by a completion or by history does not open anything.
        if self.quiet.take().is_some_and(|quiet| quiet == value) {
            if self.menu.as_ref().is_some_and(|menu| menu.draft != value) {
                self.close_menu(cx);
            }
            return;
        }
        if self.menu.as_ref().is_some_and(|menu| menu.draft == value) {
            return;
        }
        self.dismissed = false;
        if value.trim().is_empty() {
            self.close_menu(cx);
        } else if self.menu.is_some() || typing {
            self.look_up(false, window, cx);
        } else {
            self.lookup = None;
        }
    }

    /// A moved caret leaves the word the menu was made for.
    pub(super) fn caret_moved(&mut self, cx: &mut Context<Self>) {
        let editor = self.composer.read(cx);
        if editor.is_composing() {
            self.close_menu(cx);
            return;
        }
        let cursor = editor.cursor();
        if self.menu.as_ref().is_some_and(|menu| {
            menu.draft == *editor.value()
                && (menu.cursor != cursor || menu.selection != editor.selected_range())
        }) {
            self.close_menu(cx);
        }
    }

    pub(super) fn completion_shortcut(
        &mut self,
        _: &super::ComposerCompletion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composer.read(cx).is_composing() || !self.composer_ready() {
            return;
        }
        cx.stop_propagation();
        self.end_last_argument(cx);
        if !self.menu_open() && !self.composer.read(cx).value().trim().is_empty() {
            self.look_up(true, window, cx);
        }
    }

    /// Ask for candidates off the main thread. `explicit` is Tab or Ctrl+Space,
    /// which may insert at once.
    pub(super) fn look_up(&mut self, explicit: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = Source::at_prompt(&self.terminal.shell_context()) else {
            return;
        };
        let editor = self.composer.read(cx);
        let draft = editor.value().to_string();
        let cursor = editor.cursor();
        let selection = editor.selected_range();
        if editor.is_composing() || draft.starts_with("?? ") {
            return;
        }
        let query_end = selection.start;
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        let remote = source.session != 0;
        let target = self.remote_tools();
        let query = {
            let draft = draft.clone();
            let catalog = source.catalog.clone();
            async move {
                if let Some(target) = target.filter(|_| remote) {
                    completion::complete_remote_on(&draft, query_end, &catalog, &target, &flag)
                } else if remote {
                    completion::complete_remote(&draft, query_end, &catalog)
                } else {
                    completion::complete(&draft, query_end, &catalog, &flag, &saved_hosts)
                }
            }
        };
        let task = cx.spawn_in(window, async move |pane, cx| {
            // Each remote lookup is an SSH request, so wait for typing to pause.
            if remote && !explicit {
                cx.background_executor()
                    .timer(Duration::from_millis(150))
                    .await;
            }
            let found = cx.background_spawn(query).await;
            let _ = pane.update_in(cx, |pane, window, cx| {
                let editor = pane.composer.read(cx);
                if !source.is_current(&pane.terminal.shell_context())
                    || *editor.value() != draft
                    || editor.cursor() != cursor
                    || editor.selected_range() != selection
                    || editor.is_composing()
                {
                    return;
                }
                let Ok(found) = found else {
                    pane.menu = None;
                    cx.notify();
                    return;
                };
                if found.items.is_empty() {
                    pane.menu = None;
                } else {
                    // Keep the chosen candidate while the list narrows.
                    let selected = pane
                        .current_menu()
                        .filter(|menu| menu.selected > 0)
                        .and_then(|menu| menu.items.get(menu.selected))
                        .and_then(|old| found.items.iter().position(|item| item.value == old.value))
                        .unwrap_or(0);
                    let asked = explicit || pane.current_menu().is_some_and(|menu| menu.explicit);
                    pane.menu = Some(Menu {
                        explicit: asked,
                        source,
                        draft,
                        cursor,
                        range: found.range.start..selection.end,
                        selection,
                        items: found.items,
                        selected,
                        scroll: ScrollHandle::new(),
                    });
                    if explicit {
                        pane.decide(window, cx);
                    }
                }
                cx.notify();
            });
        });
        self.lookup = Some(Lookup(stopped, task));
    }

    /// Tab's first answer: a single prefix match is inserted, several extend to
    /// their shared start, anything else only shows the menu.
    fn decide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.current_menu() else {
            return;
        };
        let matching = |sensitive| {
            menu.items
                .iter()
                .enumerate()
                .filter(move |(_, item)| item.prefix == Some(sensitive))
        };
        let exact: Vec<_> = matching(true).collect();
        if let [(index, _)] = exact[..] {
            self.accept(index, window, cx);
        } else if exact.is_empty() {
            let loose: Vec<_> = matching(false).collect();
            if let [(index, _)] = loose[..] {
                self.accept(index, window, cx);
            }
        } else {
            self.extend(window, cx);
        }
    }

    /// Grow the word to what every prefix match shares.
    fn extend(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.current_menu() else {
            return false;
        };
        let exact: Vec<_> = menu
            .items
            .iter()
            .filter(|item| item.prefix == Some(true))
            .collect();
        let shared = if let [only] = exact[..] {
            bare(only).to_owned()
        } else {
            common(&exact).to_owned()
        };
        let typed = menu
            .draft
            .get(menu.range.start..menu.selection.start)
            .unwrap_or_default();
        if shared.len() <= typed.len() || !shared.starts_with(typed) {
            return false;
        }
        let single = exact.len() == 1;
        let range = menu.range.clone();
        let draft = self.replace_range(range.clone(), &shared, window, cx);
        if single {
            self.close_menu(cx);
        } else if let Some(menu) = &mut self.menu {
            menu.draft = draft;
            menu.cursor = range.start + shared.len();
            menu.range = range.start..menu.cursor;
            menu.selection = menu.cursor..menu.cursor;
        }
        true
    }

    /// Replace bytes of the draft and leave the caret after the replacement.
    pub(super) fn replace_range(
        &mut self,
        range: Range<usize>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> String {
        let mut draft = self.composer.read(cx).value().to_string();
        if draft.get(range.clone()).is_none() {
            return draft;
        }
        draft.replace_range(range.clone(), text);
        self.quiet = Some(draft.clone());
        self.composer.update(cx, |editor, cx| {
            editor.begin_undo_group();
            editor.set_selected_range(range, cx);
            editor.replace(text.to_owned(), window, cx);
            editor.end_undo_group();
        });
        draft
    }

    fn accept(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.menu_open() {
            self.close_menu(cx);
            return;
        }
        let Some(menu) = self.menu.take() else {
            return;
        };
        self.lookup = None;
        let editor = self.composer.read(cx);
        if editor.is_composing()
            || *editor.value() != menu.draft
            || editor.selected_range() != menu.selection
        {
            cx.notify();
            return;
        }
        if let Some(item) = menu.items.get(index) {
            // A space follows only a finished word at the end of the draft.
            let spaced = !Prefs::get(cx).settings.completions_while_typing
                && menu.range.end == menu.draft.len();
            let insert = if spaced { &item.insert } else { bare(item) };
            self.replace_range(menu.range.clone(), insert, window, cx);
            self.dismissed = true;
        }
        cx.notify();
    }

    fn step_menu(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        if !self.menu_open() {
            return false;
        }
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
        if Prefs::get(cx).settings.tab_behavior == "autosuggestions"
            && let Some(command) = self.ghost(cx)
        {
            cx.stop_propagation();
            self.set_draft(&command, window, cx);
            return;
        }
        if self.menu_open() {
            cx.stop_propagation();
            let draft = self.composer.read(cx).value();
            if self.current_menu().is_some_and(|menu| menu.draft != *draft) {
                // A list still catching up is asked again, not applied.
                self.look_up(true, window, cx);
            } else if !self.extend(window, cx) {
                self.step_menu(true, cx);
            }
            return;
        }
        let editor = self.composer.read(cx);
        let value = editor.value();
        let selection = editor.selected_range();
        if Prefs::get(cx).settings.tab_behavior != "autosuggestions"
            && !value.trim().is_empty()
            && selection.len() < value.len()
        {
            cx.stop_propagation();
            self.look_up(true, window, cx);
        } else if selection.is_empty() {
            cx.stop_propagation();
            self.composer
                .update(cx, |editor, cx| editor.insert("    ", window, cx));
        }
        // A selection is indented by the editor.
    }

    pub(super) fn completion_back_tab(
        &mut self,
        _: &OutdentInline,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.step_menu(false, cx) {
            cx.stop_propagation();
        }
    }

    pub(super) fn completion_enter(
        &mut self,
        action: &Enter,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.composer.read(cx);
        if action.shift || action.secondary || editor.is_composing() {
            return;
        }
        // Reveal a draft hidden by scrollback before allowing Enter to run it.
        if self.shell_mode() && self.terminal.is_scrolled() {
            self.terminal.follow_prompt();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let value = editor.value().to_string();
        let cursor = editor.cursor();
        // A list still catching up with the draft takes nothing. One that typing
        // opened lets Enter through; one asked for with Tab holds it.
        let selection = editor.selected_range();
        let stale = self
            .current_menu()
            .filter(|menu| menu.draft != value || menu.selection != selection)
            .map(|menu| menu.explicit);
        if let Some(explicit) = stale {
            if explicit {
                cx.stop_propagation();
                return;
            }
            self.close_menu(cx);
        }
        if let Some(menu) = self.current_menu() {
            let selected = menu.selected;
            let typed = Prefs::get(cx).settings.completions_while_typing
                && cursor == value.len()
                && menu
                    .items
                    .get(selected)
                    .zip(value.get(menu.range.clone()))
                    .is_some_and(|(item, word)| {
                        let insert = bare(item);
                        insert == word || item.is_dir && insert.strip_suffix('/') == Some(word)
                    });
            if typed {
                self.close_menu(cx);
            } else {
                cx.stop_propagation();
                self.accept(selected, window, cx);
                return;
            }
        }
        // A trailing backslash continues the command on a new line.
        let slashes = value.get(..cursor).map_or(0, |head| {
            head.chars().rev().take_while(|c| *c == '\\').count()
        });
        if slashes % 2 == 1 {
            cx.stop_propagation();
            self.composer
                .update(cx, |editor, cx| editor.insert("\n", window, cx));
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
        if self.menu_open() {
            cx.stop_propagation();
            self.close_menu(cx);
        } else {
            self.close_menu(cx);
            self.history_cancel(action, window, cx);
        }
        self.cancel_ai_hint();
        self.dismissed = true;
        cx.notify();
    }

    /// RaKit's completion popup, above the caret.
    pub(super) fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.current_menu()?;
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
                    .line_height(ui_text(17.))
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
                            .text_size(ui_text(11.))
                            .text_color(rgb(faint))
                            .child(detail)
                    }))
            })
            .collect::<Vec<_>>();
        let popup = div()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_menu(cx)))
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
            .text_size(ui_text(12.))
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
                    .text_size(ui_text(10.))
                    .text_color(rgb(theme.muted))
                    .child(if Prefs::get(cx).settings.completions_while_typing {
                        t("↑ ↓ Navigate")
                    } else {
                        "↑ ↓ Navigate · ↵ Select"
                    })
                    .child(
                        icon_button("completions-close", "x", t("Dismiss suggestions"), theme)
                            .size(px(20.))
                            .on_click(cx.listener(|this, _, _, cx| this.close_menu(cx))),
                    ),
            );
        let (anchor, y) = if self.shell_mode() && caret.top() - self.origin.y < px(190.) {
            (Anchor::TopLeft, caret.bottom() + px(4.))
        } else {
            (Anchor::BottomLeft, caret.top() - px(4.))
        };
        Some(
            deferred(
                anchored()
                    .anchor(anchor)
                    .position(point(caret.left(), y))
                    .snap_to_window_with_margin(px(8.))
                    .child(popup.menu_in("completion-menu")),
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
        "variable" => Some(t("Environment variable").to_owned()),
        "git_alias" => Some(tf("Alias for {0}", &[&item.detail])),
        "branch" => Some(t("Branch").to_owned()),
        // A saved host is described by its name.
        "ssh" if !item.detail.is_empty() && item.detail != item.value => Some(item.detail.clone()),
        "ssh" => Some(t("SSH host").to_owned()),
        "option" | "subcommand" | "argument" | "tag" => Some(item.detail.clone()),
        _ => None,
    };
    (
        StyledText::new(name).with_highlights(highlights),
        detail.filter(|detail| !detail.is_empty()),
    )
}
