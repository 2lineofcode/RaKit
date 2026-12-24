//! Block selection, bookmarks, output filter, and the Command Timeline.

use super::Pane;
use crate::prefs::Prefs;
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, Input, InputState, MoveToStart};
use rakit_terminal::Block;
use regex::{Regex, RegexBuilder};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlockCommand {
    Previous,
    Start,
    End,
    BookmarkUp,
    BookmarkDown,
    Filter,
    Timeline,
    Sticky,
}

#[derive(Default, Clone)]
pub(super) struct Filter {
    pub block: u64,
    pub regex: bool,
    pub invert: bool,
    pub context: usize,
}

impl Filter {
    /// Output lines to keep; an empty or invalid query keeps everything.
    pub(super) fn lines(&self, block: &Block, query: &str) -> Vec<usize> {
        let all = || (0..block.lines.len()).collect();
        let Some(pattern) = self.pattern(query) else {
            return all();
        };
        let mut keep = vec![false; block.lines.len()];
        for (index, line) in block.lines.iter().enumerate() {
            if pattern.is_match(&line.text) != self.invert {
                let end = (index + self.context + 1).min(keep.len());
                keep[index.saturating_sub(self.context)..end].fill(true);
            }
        }
        (0..keep.len()).filter(|&index| keep[index]).collect()
    }

    fn pattern(&self, query: &str) -> Option<Regex> {
        if query.is_empty() {
            return None;
        }
        let source = if self.regex {
            query.to_owned()
        } else {
            regex::escape(query)
        };
        RegexBuilder::new(&source)
            .case_insensitive(!query.chars().any(char::is_uppercase))
            .size_limit(1 << 20)
            .build()
            .ok()
    }
}

impl Pane {
    pub fn block_command(
        &mut self,
        command: BlockCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            BlockCommand::Previous => self.history.select_step(false),
            BlockCommand::Start => self.history.scroll_to_edge(false),
            BlockCommand::End => self.history.scroll_to_edge(true),
            BlockCommand::BookmarkUp => self.history.jump_bookmark(false),
            BlockCommand::BookmarkDown => self.history.jump_bookmark(true),
            BlockCommand::Filter => {
                if let Some(id) = self.history.current() {
                    self.open_filter(id, window, cx);
                }
            }
            BlockCommand::Timeline => {
                self.timeline = !self.timeline;
                let focus = if self.timeline {
                    self.timeline_query.focus_handle(cx)
                } else {
                    self.composer.focus_handle(cx)
                };
                focus.focus(window, cx);
            }
            BlockCommand::Sticky => self.history.sticky_off = !self.history.sticky_off,
        }
        cx.notify();
    }

    pub(super) fn open_filter(&mut self, block: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_query
            .update(cx, |query, cx| query.set_value("", window, cx));
        self.history.set_filter(
            Some(Filter {
                block,
                ..Filter::default()
            }),
            "",
        );
        self.filter_query.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn toggle_filter(
        &mut self,
        block: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .history
            .filter
            .as_ref()
            .is_some_and(|f| f.block == block)
        {
            self.close_filter(window, cx);
        } else {
            self.open_filter(block, window, cx);
        }
    }

    fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.set_filter(None, "");
        self.composer.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn apply_filter(
        &mut self,
        change: impl FnOnce(&mut Filter),
        cx: &mut Context<Self>,
    ) {
        let Some(mut filter) = self.history.filter.clone() else {
            return;
        };
        change(&mut filter);
        let query = self.filter_query.read(cx).value();
        self.history.set_filter(Some(filter), &query);
        cx.notify();
    }

    /// ⌘↑ moves to the start of the draft first, then selects the newest block.
    pub(super) fn composer_top(
        &mut self,
        _: &MoveToStart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composer.read(cx).cursor() == 0 && self.showing_blocks() {
            cx.stop_propagation();
            self.block_command(BlockCommand::Previous, window, cx);
        }
    }

    pub(super) fn render_filter(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let filter = self.history.filter.clone()?;
        let theme = Prefs::get(cx).theme;
        let toggle = |id: &'static str, label: String, on: bool| {
            div()
                .id(id)
                .cursor_pointer()
                .px_1()
                .rounded(px(4.))
                .when(on, |item| item.bg(rgb(theme.accent_soft)))
                .child(label)
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                .text_sm()
                .text_color(rgb(theme.text))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.close_filter(window, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .child(Input::new(&self.filter_query).aria_label("Filter block output")),
                )
                .child(toggle("filter-regex", ".*".into(), filter.regex).on_click(
                    cx.listener(|this, _, _, cx| this.apply_filter(|f| f.regex = !f.regex, cx)),
                ))
                .child(
                    toggle("filter-invert", "Invert".into(), filter.invert).on_click(cx.listener(
                        |this, _, _, cx| this.apply_filter(|f| f.invert = !f.invert, cx),
                    )),
                )
                .child(
                    toggle(
                        "filter-context",
                        format!("±{}", filter.context),
                        filter.context > 0,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.apply_filter(|f| f.context = (f.context + 1) % 6, cx)
                    })),
                )
                .child(
                    toggle("filter-copy", "Copy".into(), false).on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(text) = this.history.filtered_text() {
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            }
                        },
                    )),
                )
                .child(
                    toggle("filter-close", "×".into(), false)
                        .on_click(cx.listener(|this, _, window, cx| this.close_filter(window, cx))),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_timeline(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.timeline {
            return None;
        }
        let theme = Prefs::get(cx).theme;
        let query = self.timeline_query.read(cx).value().to_lowercase();
        let failed_only = self.timeline_failed;
        let rows = self
            .history
            .blocks
            .iter()
            .rev()
            .filter(|block| !block.command.is_empty())
            .filter(|block| block.command.to_lowercase().contains(&query))
            .filter(|block| !failed_only || block.exit_status.is_some_and(|code| code != 0))
            .map(|block| {
                let id = block.id;
                let failed = block.exit_status.is_some_and(|code| code != 0);
                let mark = if self.history.bookmarked(id) {
                    "★ "
                } else {
                    ""
                };
                div()
                    .id(("timeline", id as usize))
                    .px_2()
                    .py(px(2.))
                    .cursor_pointer()
                    .truncate()
                    .text_color(rgb(if failed { theme.warning } else { theme.text }))
                    .hover(move |row| row.bg(rgb(theme.raised)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history.select(id);
                        this.raw = false;
                        cx.notify();
                    }))
                    .child(format!("{mark}{}", block.command.replace('\n', " ⏎ ")))
            })
            .collect::<Vec<_>>();
        Some(
            div()
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .w(px(260.))
                .occlude()
                .flex()
                .flex_col()
                .gap_1()
                .p_1()
                .border_l_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.surface))
                .text_sm()
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.block_command(BlockCommand::Timeline, window, cx);
                }))
                .child(Input::new(&self.timeline_query).aria_label("Search Command Timeline"))
                .child(
                    div()
                        .id("timeline-failed")
                        .px_2()
                        .cursor_pointer()
                        .text_color(rgb(theme.muted))
                        .child(if failed_only {
                            "☑ Failed only"
                        } else {
                            "☐ Failed only"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.timeline_failed = !this.timeline_failed;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("timeline-rows")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    pub(super) fn new_query(
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
    }
}
