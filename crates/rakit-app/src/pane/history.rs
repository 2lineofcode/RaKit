//! Composer history: ↑/↓ by prefix, Ctrl+R search, and the inline suggestion.

use super::Pane;
use crate::{
    history::History,
    icons::{icon, icon_button},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{
    Escape, IndentInline, Input, MoveDown, MoveEnd, MoveRight, MoveToNextWord, MoveUp,
    OutdentInline,
};
use rakit_core::{history::Record, theme::Theme};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

// shortcut: the lists are not virtualized; raise this once they are.
const RESULTS: usize = 100;

/// A preview of older commands; the draft comes back when it is dismissed.
pub(super) struct Nav {
    draft: String,
    matches: Vec<String>,
    index: usize,
    /// Where the caret was in `draft`.
    cursor: usize,
}

/// A command submitted from the composer that has not finished.
pub(super) struct Running {
    command: String,
    cwd: Option<String>,
    revision: u64,
    started: Instant,
    started_at: i64,
}

impl Running {
    pub(super) fn command(&self) -> &str {
        &self.command
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

impl Pane {
    /// Put a command in the composer without running it.
    pub fn insert_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.nav = None;
        self.composer.update(cx, |editor, cx| {
            editor.replace(command.to_owned(), window, cx)
        });
        self.composer.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// Replace the whole draft, keeping it undoable and the caret at its end.
    pub(super) fn set_draft(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.quiet = Some(text.to_owned());
        self.composer.update(cx, |editor, cx| {
            editor.set_selected_range(0..editor.value().len(), cx);
            editor.replace(text.to_owned(), window, cx);
        });
        cx.notify();
    }

    /// Editing a previewed command keeps it as the new draft.
    pub(super) fn draft_changed(&mut self, cx: &mut Context<Self>) {
        if self
            .nav
            .as_ref()
            .is_some_and(|nav| *self.composer.read(cx).value() != nav.matches[nav.index])
        {
            self.nav = None;
        }
        cx.notify();
    }

    pub(super) fn history_up(&mut self, _: &MoveUp, window: &mut Window, cx: &mut Context<Self>) {
        let next = match &mut self.nav {
            Some(nav) => {
                nav.index = (nav.index + 1).min(nav.matches.len() - 1);
                nav.matches[nav.index].clone()
            }
            None => {
                let editor = self.composer.read(cx);
                let cursor = editor.cursor();
                // Below the first row the arrow still moves the caret.
                let row = |at: usize| editor.range_to_bounds(&(at..at)).map(|bounds| bounds.top());
                if !editor.selected_range().is_empty() || row(cursor) != row(0) {
                    return;
                }
                let draft = editor.value().to_string();
                let mut matches = History::prefixed(cx, &draft);
                matches.truncate(RESULTS);
                let Some(first) = matches.first().cloned() else {
                    return;
                };
                self.nav = Some(Nav {
                    draft,
                    matches,
                    index: 0,
                    cursor,
                });
                self.history_scroll.scroll_to_bottom();
                first
            }
        };
        cx.stop_propagation();
        self.close_menu(cx);
        self.reveal_preview();
        self.set_draft(&next, window, cx);
    }

    /// Lists show the newest command at the bottom.
    fn reveal_preview(&self) {
        if let Some(nav) = &self.nav {
            self.history_scroll
                .scroll_to_item(nav.matches.len() - 1 - nav.index);
        }
    }

    pub(super) fn history_down(
        &mut self,
        _: &MoveDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(nav) = &mut self.nav else {
            return;
        };
        cx.stop_propagation();
        if nav.index == 0 {
            self.cancel_preview(window, cx);
            return;
        }
        nav.index -= 1;
        let next = nav.matches[nav.index].clone();
        self.reveal_preview();
        self.set_draft(&next, window, cx);
    }

    /// Put back the draft that was there before the preview.
    pub(super) fn cancel_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(nav) = self.nav.take() {
            self.set_draft(&nav.draft, window, cx);
            self.composer.update(cx, |editor, cx| {
                editor.set_selected_range(nav.cursor..nav.cursor, cx)
            });
        }
    }

    pub(super) fn history_cancel(
        &mut self,
        _: &Escape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.nav.is_some() {
            cx.stop_propagation();
            self.cancel_preview(window, cx);
        }
    }

    /// Moving the caret inside a previewed command keeps it.
    pub(super) fn keep_preview(&mut self, cx: &mut Context<Self>) {
        let editor = self.composer.read(cx);
        if self.nav.as_ref().is_some_and(|nav| {
            let shown = &nav.matches[nav.index];
            *editor.value() == *shown && editor.cursor() != shown.len()
        }) {
            self.nav = None;
            cx.notify();
        }
    }

    /// The command offered after the caret, when it may be shown and taken.
    pub(super) fn ghost(&self, cx: &App) -> Option<String> {
        let editor = self.composer.read(cx);
        let settings = &Prefs::get(cx).settings;
        if !settings.autosuggestions
            || self.dismissed
            || !editor.selected_range().is_empty()
            || editor.cursor() != editor.value().len()
            || self.menu_open() && !settings.completions_while_typing
        {
            return None;
        }
        self.suggestion(cx)
    }

    fn suggestion(&self, cx: &App) -> Option<String> {
        if self.nav.is_some() || self.search_open {
            return None;
        }
        let shell = self.terminal.shell_context();
        if shell.busy {
            return None;
        }
        History::suggest(cx, &self.composer.read(cx).value(), shell.cwd.as_deref())
    }

    /// → at the end of the draft takes the suggestion, or keeps a preview.
    pub(super) fn accept_suggestion(
        &mut self,
        _: &MoveRight,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.nav.take().is_some() {
            cx.stop_propagation();
            cx.notify();
        } else if let Some(command) = self.ghost(cx) {
            cx.stop_propagation();
            self.set_draft(&command, window, cx);
        }
    }

    /// ⌘→ and Ctrl+E take it as well.
    pub(super) fn accept_at_end(
        &mut self,
        _: &MoveEnd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(command) = self.ghost(cx) {
            cx.stop_propagation();
            self.set_draft(&command, window, cx);
        }
    }

    /// ⌥→ takes the suggestion's next word.
    pub(super) fn accept_word(
        &mut self,
        _: &MoveToNextWord,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(command) = self.ghost(cx) else {
            return;
        };
        let typed = self.composer.read(cx).value().len();
        let end = super::composer::word_end(&command, typed);
        cx.stop_propagation();
        self.set_draft(&command[..end], window, cx);
    }

    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(nav) = self.nav.take() {
            self.set_draft(&nav.draft, window, cx);
        }
        self.search_open = true;
        self.search_index = 0;
        self.search.update(cx, |query, cx| {
            query.set_value("", window, cx);
        });
        self.search.focus_handle(cx).focus(window, cx);
        self.history_scroll.scroll_to_bottom();
        cx.notify();
    }

    pub(super) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = false;
        self.composer.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn results(&self, cx: &App) -> Vec<String> {
        History::search(cx, &self.search.read(cx).value(), RESULTS)
    }

    /// The command highlighted in history, which ⌘S saves.
    pub fn search_selection(&self, cx: &App) -> Option<String> {
        if !self.search_open {
            return self.nav.as_ref().map(|nav| nav.matches[nav.index].clone());
        }
        let mut results = self.results(cx);
        let index = self.search_index.min(results.len().checked_sub(1)?);
        Some(results.swap_remove(index))
    }

    pub(super) fn choose(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(command) = self.results(cx).get(index) {
            self.set_draft(command, window, cx);
        }
        self.close_search(window, cx);
    }

    pub(super) fn track(&mut self, command: &str) {
        let shell = self.terminal.shell_context();
        self.running = Some(Running {
            command: command.trim_end_matches('\r').to_owned(),
            cwd: shell.cwd,
            revision: shell.prompt_revision,
            started: Instant::now(),
            started_at: now_ms(),
        });
    }

    /// Remember the submitted command once its prompt has returned.
    pub fn finish_command(&mut self, cx: &mut Context<Self>) {
        let shell = self.terminal.shell_context();
        if shell.busy
            || self
                .running
                .as_ref()
                .is_none_or(|run| run.revision == shell.prompt_revision)
        {
            return;
        }
        let Some(run) = self.running.take() else {
            return;
        };
        History::push(cx, &run.command, run.cwd.clone(), run.started_at);
        if let Some(exit_code) = shell.exit_status {
            self.record = Some(Record {
                command: run.command,
                cwd: run.cwd,
                started_at: run.started_at,
                completed_at: now_ms(),
                duration_ms: run.started.elapsed().as_secs_f64() * 1000.,
                exit_code,
            });
        }
    }

    pub fn take_record(&mut self) -> Option<Record> {
        self.record.take()
    }

    pub fn take_forgotten(&mut self) -> Vec<String> {
        std::mem::take(&mut self.forgotten)
    }

    fn forget(&mut self, command: String, cx: &mut Context<Self>) {
        History::remove(cx, &command);
        if let Some(mut nav) = self.nav.take() {
            nav.matches.retain(|found| *found != command);
            if !nav.matches.is_empty() {
                nav.index = nav.index.min(nav.matches.len() - 1);
                self.nav = Some(nav);
            }
        }
        self.forgotten.push(command);
        cx.notify();
    }

    fn history_rows(
        &self,
        commands: Vec<String>,
        selected: usize,
        query: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let times = History::times(cx, &commands);
        let count = commands.len();
        let now = now_ms();
        let rows = commands
            .into_iter()
            .zip(times)
            .enumerate()
            .rev()
            .map(|(index, (command, started))| {
                let chosen = index == selected;
                let text = if chosen {
                    theme.accent_contrast
                } else {
                    theme.text
                };
                let faint = if chosen {
                    theme.accent_contrast
                } else {
                    theme.muted
                };
                let line = command.replace('\n', " ⏎ ");
                let marked = matched(&line, query);
                let forgotten = command.clone();
                let saved = index;
                // The newest command sits at the bottom even in a short list.
                let top = index + 1 == count;
                div()
                    .group("history-row")
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .h(px(28.))
                    .when(top, |row| row.mt_auto())
                    .child(
                        div()
                            .id(("history-row", index))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .px(px(7.))
                            .rounded(px(3.))
                            .cursor_pointer()
                            .text_color(rgb(text))
                            .map(|row| {
                                if chosen {
                                    row.bg(rgb(theme.accent))
                                } else {
                                    row.hover(move |row| row.bg(rgb(theme.accent_soft)))
                                }
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.search_open {
                                    this.choose(index, window, cx);
                                } else if let Some(mut nav) = this.nav.take() {
                                    nav.index = index.min(nav.matches.len() - 1);
                                    let command = nav.matches[nav.index].clone();
                                    this.set_draft(&command, window, cx);
                                }
                            }))
                            .child(icon("rotate-ccw-clock", 14., faint))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(StyledText::new(line).with_highlights(marked)),
                            )
                            .children(started.map(|started| {
                                div()
                                    .flex_none()
                                    .font_family(".SystemUIFont")
                                    .text_size(px(11.))
                                    .text_color(rgb(faint))
                                    .child(ago(now - started))
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .invisible()
                            .group_hover("history-row", |actions| actions.visible())
                            .child(
                                icon_button(("history-save", index), "save", "Save command", theme)
                                    .size(px(24.))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.search_open {
                                            this.search_index = saved;
                                        } else if let Some(nav) = &mut this.nav {
                                            nav.index = saved.min(nav.matches.len() - 1);
                                        }
                                        window.dispatch_action(
                                            Box::new(crate::workspace::SaveCommand),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                icon_button(
                                    ("history-forget", index),
                                    "x",
                                    "Remove from history",
                                    theme,
                                )
                                .size(px(24.))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| this.forget(forgotten.clone(), cx),
                                )),
                            ),
                    )
            })
            .collect::<Vec<_>>();
        div()
            .id("history-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(4.))
            .overflow_y_scroll()
            .track_scroll(&self.history_scroll)
            .children(rows)
    }

    /// RaKit's history panels: by prefix on ↑, searchable on Ctrl+R.
    pub(super) fn render_history(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let height = window.viewport_size().height;
        let theme = Prefs::get(cx).theme;
        let panel = div()
            .absolute()
            .bottom_0()
            .occlude()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(theme.panel))
            .border_color(rgb(theme.control_border))
            .font_family("Menlo")
            .text_size(px(12.));
        let footer = || {
            div()
                .flex_none()
                .flex()
                .items_center()
                .px(px(10.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .font_family(".SystemUIFont")
        };
        let panel = if let Some(nav) = self.nav.as_ref() {
            panel
                .left_0()
                .right_0()
                .h(px(240.).min(height * 0.35))
                .border_t_1()
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(10.))
                        .py(px(4.))
                        .border_b_1()
                        .border_color(rgb(theme.line))
                        .font_family(".SystemUIFont")
                        .text_size(px(11.))
                        .text_color(rgb(theme.secondary))
                        .child("HISTORY")
                        .child(
                            icon_button("history-dismiss", "x", "Dismiss suggestions", theme)
                                .size(px(20.))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.history_cancel(&Escape, window, cx)
                                })),
                        ),
                )
                .child(self.history_rows(nav.matches.clone(), nav.index, &nav.draft, theme, cx))
                .child(
                    footer()
                        .py(px(5.))
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child("↑ ↓ to navigate · Esc to dismiss"),
                )
        } else if self.search_open {
            let results = self.results(cx);
            let count = results.len();
            let selected = self.search_index.min(count.saturating_sub(1));
            let query = self.search.read(cx).value();
            let step = move |this: &mut Self, index: usize, cx: &mut Context<Self>| {
                this.search_index = index;
                this.history_scroll
                    .scroll_to_item(count.saturating_sub(index + 1));
                cx.stop_propagation();
                cx.notify();
            };
            panel
                .left_0()
                .w(self.history_width)
                .max_w_full()
                .max_h(px(260.).min(height * 0.5))
                .mb(px(2.))
                .rounded(px(6.))
                .border_1()
                .shadow(vec![BoxShadow {
                    color: rgba(0x00000044).into(),
                    offset: point(px(0.), px(-6.)),
                    blur_radius: px(24.),
                    spread_radius: px(0.),
                    inset: false,
                }])
                // Older results sit higher up.
                .capture_action(cx.listener(move |this, _: &MoveUp, _, cx| {
                    step(this, (selected + 1).min(count.saturating_sub(1)), cx)
                }))
                .capture_action(cx.listener(move |this, _: &MoveDown, _, cx| {
                    step(this, selected.saturating_sub(1), cx)
                }))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.close_search(window, cx);
                }))
                // Tab stays in the field.
                .capture_action(|_: &IndentInline, _, cx| cx.stop_propagation())
                .capture_action(|_: &OutdentInline, _, cx| cx.stop_propagation())
                .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    let key = &event.keystroke;
                    if !key.modifiers.control {
                        return;
                    }
                    match key.key.as_str() {
                        "r" | "p" => step(this, (selected + 1).min(count.saturating_sub(1)), cx),
                        "n" => step(this, selected.saturating_sub(1), cx),
                        "c" => {
                            cx.stop_propagation();
                            this.close_search(window, cx);
                        }
                        _ => {}
                    }
                }))
                .on_mouse_down_out(cx.listener(|this, _, window, cx| this.close_search(window, cx)))
                // Its right edge resizes the panel.
                .child(
                    div()
                        .id("history-resize")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(5.))
                        .cursor_col_resize()
                        .on_drag(HistoryResize(cx.entity_id()), |_, _, _, cx| {
                            cx.new(|_| gpui::Empty)
                        }),
                )
                .child(if results.is_empty() {
                    div()
                        .p(px(10.))
                        .text_size(px(11.))
                        .text_color(rgb(theme.muted))
                        .child("No matching command history.")
                        .into_any_element()
                } else {
                    self.history_rows(results, selected, &query, theme, cx)
                        .into_any_element()
                })
                .child(
                    footer()
                        .gap(px(8.))
                        .py(px(6.))
                        .child(icon("search", 14., theme.muted))
                        .child(
                            div().flex_1().mx(px(-10.)).font_family("Menlo").child(
                                Input::new(&self.search)
                                    .appearance(false)
                                    .aria_label("Search command history"),
                            ),
                        )
                        .child(
                            icon_button("history-close", "x", "Dismiss suggestions", theme)
                                .size(px(24.))
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.close_search(window, cx)
                                    }),
                                ),
                        ),
                )
        } else {
            return None;
        };
        // A zero-height anchor above the composer; the panel grows upwards over the output.
        let inset = if self.search_open { px(8.) } else { px(0.) };
        let anchor = div()
            .absolute()
            .bottom(if self.search_open { px(2.) } else { px(0.) })
            .left(inset)
            .right(inset)
            .h_0()
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<HistoryResize>, _, cx| {
                    if event.drag(cx).0 == cx.entity_id() {
                        this.history_width =
                            (event.event.position.x - event.bounds.left()).max(px(280.));
                        cx.notify();
                    }
                }),
            )
            .child(panel);
        Some(
            div()
                .relative()
                .flex_none()
                .h_0()
                .child(anchor)
                .into_any_element(),
        )
    }
}

/// Dragging the search panel's edge, for the pane that owns it.
struct HistoryResize(EntityId);

/// The part of `line` that `query` found.
fn matched(line: &str, query: &str) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let found = line.to_lowercase().find(&query.to_lowercase());
    found
        .filter(|_| !query.is_empty())
        .map(|at| at..at + query.len())
        .filter(|range| line.get(range.clone()).is_some())
        .map(|range| {
            let bold = HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            };
            (range, bold)
        })
        .into_iter()
        .collect()
}

/// "3 days ago", as RaKit words it.
fn ago(elapsed: i64) -> String {
    const HOUR: i64 = 3_600_000;
    let elapsed = elapsed.max(0);
    for (unit, size) in [
        ("year", 365 * 24 * HOUR),
        ("month", 30 * 24 * HOUR),
        ("week", 7 * 24 * HOUR),
        ("day", 24 * HOUR),
        ("hour", HOUR),
    ] {
        let count = elapsed / size;
        if count > 0 {
            let plural = if count == 1 { "" } else { "s" };
            return format!("{count} {unit}{plural} ago");
        }
    }
    match elapsed / 60_000 {
        0 => "just now".into(),
        minutes => format!("{minutes} min ago"),
    }
}
