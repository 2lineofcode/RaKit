//! Block shortcuts, bookmarks, output filter, and the Command Timeline.

use super::{Pane, blocks::duration};
use crate::{
    icons::{icon, short_path},
    prefs::Prefs,
};
use gpui::{prelude::*, *};
use gpui_kit::component::{
    input::{Enter, Escape, Input, InputEvent, InputState, MoveDown, MoveToStart, MoveUp},
    tooltip::Tooltip,
};
use rakit_core::theme::Theme;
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
    pub sensitive: bool,
    pub invert: bool,
    pub context: usize,
}

impl Filter {
    /// Output lines to keep; an empty or invalid query keeps everything.
    pub(super) fn lines(&self, block: &Block, query: &str) -> Vec<usize> {
        let all = || (0..block.lines.len()).collect();
        let Ok(Some(pattern)) = self.pattern(query) else {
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

    fn pattern(&self, query: &str) -> Result<Option<Regex>, ()> {
        if query.is_empty() {
            return Ok(None);
        }
        if query.len() > 256 {
            return Err(());
        }
        let source = if self.regex {
            query.to_owned()
        } else {
            regex::escape(query)
        };
        RegexBuilder::new(&source)
            .case_insensitive(!self.sensitive)
            .size_limit(1 << 20)
            .build()
            .map(Some)
            .map_err(|_| ())
    }
}

/// Which outcomes the Command Timeline lists.
#[derive(Default, Clone, Copy, PartialEq)]
pub(super) enum Status {
    #[default]
    All,
    Failed,
    Success,
    Running,
    Unknown,
}

impl Status {
    const EVERY: [Self; 5] = [
        Self::All,
        Self::Failed,
        Self::Success,
        Self::Running,
        Self::Unknown,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All statuses",
            Self::Failed => "Failed",
            Self::Success => "Success",
            Self::Running => "Running…",
            Self::Unknown => "Unknown",
        }
    }

    fn of(exit: Option<u8>) -> Self {
        match exit {
            Some(0) => Self::Success,
            Some(_) => Self::Failed,
            None => Self::Unknown,
        }
    }
}

struct Entry {
    /// None for the command that is still running.
    block: Option<u64>,
    command: String,
    detail: String,
    status: Status,
}

/// A small toggle of the filter bar.
fn toggle(id: &'static str, label: &'static str, on: bool, theme: Theme) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .w(px(26.))
        .h(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .when(on, |item| item.bg(rgb(theme.accent_soft)))
        .hover(move |item| item.bg(rgb(theme.raised)))
        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
}

fn glyph(name: &'static str, on: bool, theme: Theme) -> Svg {
    icon(name, 14., if on { theme.accent } else { theme.secondary })
}

impl Pane {
    pub fn block_command(
        &mut self,
        command: BlockCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            BlockCommand::Previous => {
                self.history.select_previous();
                if self.history.selected().is_some() {
                    self.focus.focus(window, cx);
                }
            }
            BlockCommand::Start => self.history.scroll_to_edge(false),
            BlockCommand::End => self.history.scroll_to_edge(true),
            BlockCommand::BookmarkUp => self.history.jump_bookmark(false),
            BlockCommand::BookmarkDown => self.history.jump_bookmark(true),
            BlockCommand::Filter => {
                if let Some(id) = self.history.current() {
                    self.toggle_filter(id, window, cx);
                }
            }
            BlockCommand::Timeline => {
                self.timeline = !self.timeline;
                self.history.timeline_cursor = None;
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

    fn open_filter(&mut self, block: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.save_filter(cx);
        let (filter, query) = self.history.filters.get(&block).cloned().unwrap_or((
            Filter {
                block,
                ..Filter::default()
            },
            String::new(),
        ));
        self.filter_query
            .update(cx, |field, cx| field.set_value(query.clone(), window, cx));
        let context = filter.context.to_string();
        let field = cx.new(|cx| InputState::new(window, cx).default_value(context));
        let changed = cx.subscribe_in(
            &field,
            window,
            |this, field, event: &InputEvent, window, cx| {
                let text = field.read(cx).value();
                let number = text.parse::<usize>().ok().filter(|n| *n <= 20);
                match event {
                    InputEvent::Change => {
                        if let Some(number) = number {
                            this.apply_filter(|f| f.context = number, cx);
                        }
                    }
                    // Anything else goes back to the number in use.
                    InputEvent::Blur | InputEvent::PressEnter { .. } if number.is_none() => {
                        let current = this.history.filter.as_ref().map_or(0, |f| f.context);
                        field.update(cx, |field, cx| {
                            field.set_value(current.to_string(), window, cx)
                        });
                    }
                    _ => {}
                }
            },
        );
        self.history.context_field = Some((field, changed));
        self.history.expand(block);
        self.history.pick(block);
        self.history.set_filter(Some(filter), &query);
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

    /// Keep the options of the open filter for the next time.
    fn save_filter(&mut self, cx: &mut Context<Self>) {
        if let Some(filter) = self.history.filter.clone() {
            let query = self.filter_query.read(cx).value().to_string();
            self.history.filters.insert(filter.block, (filter, query));
        }
    }

    fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_filter(cx);
        self.history.context_field = None;
        self.history.set_filter(None, "");
        self.focus.focus(window, cx);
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

    /// The bar under a block's command, drawn over the rows kept for it.
    pub(super) fn render_filter(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let filter = self.history.filter.clone()?;
        let block = self.history.blocks.iter().find(|b| b.id == filter.block)?;
        let theme = Prefs::get(cx).theme;
        let query = self.filter_query.read(cx).value();
        let invalid = filter.pattern(&query).is_err();
        let status = if invalid {
            "Invalid regular expression.".to_owned()
        } else {
            let shown = filter.lines(block, &query).len();
            format!("{shown}/{} lines", block.lines.len())
        };
        let field = |input: Input| {
            div()
                .h(px(28.))
                .flex()
                .items_center()
                .rounded(px(5.))
                .border_1()
                .border_color(rgb(theme.control_border))
                .bg(rgb(theme.control))
                .child(input.appearance(false))
        };
        let context = self.history.context_field.as_ref().map(|(input, _)| {
            field(Input::new(input).aria_label("Context lines"))
                .ml(px(3.))
                .pl(px(5.))
                .w(px(62.))
                .child(glyph("list", false, theme))
                .flex_row_reverse()
        });
        let controls = div()
            .flex()
            .items_center()
            .gap(px(3.))
            .child(
                toggle(
                    "filter-regex",
                    "Use regular expression",
                    filter.regex,
                    theme,
                )
                .child(glyph("regex", filter.regex, theme))
                .on_click(
                    cx.listener(|this, _, _, cx| this.apply_filter(|f| f.regex = !f.regex, cx)),
                ),
            )
            .child(
                toggle("filter-case", "Match case", filter.sensitive, theme)
                    .child(glyph("case-sensitive", filter.sensitive, theme))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.apply_filter(|f| f.sensitive = !f.sensitive, cx)
                    })),
            )
            .child(
                toggle("filter-invert", "Invert filter", filter.invert, theme)
                    .child(glyph("exclude", filter.invert, theme))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.apply_filter(|f| f.invert = !f.invert, cx)
                    })),
            )
            .children(context)
            .child(
                div()
                    .max_w(px(160.))
                    .mx(px(4.))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(rgb(theme.muted))
                    .child(status),
            )
            .child(
                toggle("filter-copy", "Copy filtered output", false, theme)
                    .when(invalid, |button| button.opacity(0.4))
                    .child(glyph("copy", false, theme))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !invalid && let Some(text) = this.history.filtered_text() {
                            this.copy_block(filter.block, text, cx);
                        }
                    })),
            )
            .child(
                toggle("filter-close", "Close filter", false, theme)
                    .child(glyph("x", false, theme))
                    .on_click(cx.listener(|this, _, window, cx| this.close_filter(window, cx))),
            );
        Some(
            div()
                .id("block-filter-bar")
                .w_full()
                .mt(px(7.))
                .pt(px(6.))
                .pb(px(8.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .font_family(".SystemUIFont")
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(rgb(theme.text))
                .cursor_default()
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.close_filter(window, cx);
                }))
                .child(
                    field(Input::new(&self.filter_query).aria_label("Filter block output"))
                        .flex_1()
                        .min_w(px(180.)),
                )
                .child(controls)
                .into_any_element(),
        )
    }

    fn timeline_entries(&self, cx: &App) -> Vec<Entry> {
        let query = self.timeline_query.read(cx).value().trim().to_lowercase();
        let status = self.history.status;
        let detail = |outcome: String, cwd: Option<&str>| match cwd {
            Some(cwd) => format!("{outcome} · {}", short_path(cwd)),
            None => outcome,
        };
        let running = self.history.live.as_ref().map(|(command, _)| Entry {
            block: None,
            command: command.clone(),
            detail: detail(
                "Running…".into(),
                self.terminal.shell_context().cwd.as_deref(),
            ),
            status: Status::Running,
        });
        let finished = self
            .history
            .blocks
            .iter()
            .rev()
            .filter(|block| !block.command.is_empty())
            .map(|block| {
                let mut outcome = match block.exit_status {
                    Some(0) => "Success".to_owned(),
                    Some(code) => format!("Exit {code}"),
                    None => "Exit status unknown".to_owned(),
                };
                if let Some(seconds) = block.seconds {
                    outcome = format!("{outcome} · {}", duration(seconds));
                }
                Entry {
                    block: Some(block.id),
                    command: block.command.replace('\n', " ⏎ "),
                    detail: detail(outcome, block.cwd.as_deref()),
                    status: Status::of(block.exit_status),
                }
            });
        running
            .into_iter()
            .chain(finished)
            .filter(|entry| status == Status::All || entry.status == status)
            .filter(|entry| entry.command.to_lowercase().contains(&query))
            .collect()
    }

    fn jump_to_entry(&mut self, block: Option<u64>, cx: &mut Context<Self>) {
        match block {
            Some(id) => {
                self.history.expand(id);
                self.history.select(id);
            }
            None => self.history.scroll_to_live(),
        }
        self.raw = false;
        cx.notify();
    }

    fn step_timeline(&mut self, up: bool, cx: &mut Context<Self>) {
        let count = self.timeline_entries(cx).len();
        if count == 0 {
            return;
        }
        let next = match self.history.timeline_cursor {
            Some(at) if up => at.saturating_sub(1),
            Some(at) => (at + 1).min(count - 1),
            None => 0,
        };
        self.history.timeline_cursor = Some(next);
        cx.notify();
    }

    pub(super) fn render_timeline(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.timeline {
            return None;
        }
        let theme = Prefs::get(cx).theme;
        let entries = self.timeline_entries(cx);
        let empty = entries.is_empty().then(|| {
            if self.history.blocks.is_empty() && self.history.live.is_none() {
                "No commands to show."
            } else {
                "No matching commands."
            }
        });
        let cursor = self.history.timeline_cursor;
        let rows = entries
            .into_iter()
            .enumerate()
            .map(|(index, entry)| {
                let block = entry.block;
                let mark = match entry.status {
                    Status::Success => glyph("check", false, theme)
                        .text_color(rgb(theme.success))
                        .into_any_element(),
                    Status::Failed => glyph("x", false, theme)
                        .text_color(rgb(theme.error))
                        .into_any_element(),
                    Status::Running => glyph("rotate-ccw-clock", true, theme).into_any_element(),
                    _ => div().child("·").into_any_element(),
                };
                div()
                    .id(("timeline", index))
                    .flex()
                    .gap(px(6.))
                    .p(px(6.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .when(cursor == Some(index), |row| row.bg(rgb(theme.raised)))
                    .hover(move |row| row.bg(rgb(theme.raised)))
                    .on_click(cx.listener(move |this, _, _, cx| this.jump_to_entry(block, cx)))
                    .child(
                        div()
                            .flex_none()
                            .w(px(14.))
                            .flex()
                            .justify_center()
                            .text_color(rgb(theme.muted))
                            .child(mark),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_family("Menlo").child(entry.command))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.))
                                    .text_color(rgb(theme.muted))
                                    .child(entry.detail),
                            ),
                    )
            })
            .collect::<Vec<_>>();
        let status = self.history.status;
        let filtered = status != Status::All;
        let statuses = self.history.status_menu.then(|| {
            div()
                .px(px(6.))
                .pb(px(4.))
                .children(
                    Status::EVERY
                        .into_iter()
                        .enumerate()
                        .map(|(index, choice)| {
                            div()
                                .id(("timeline-status", index))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(4.))
                                .cursor_pointer()
                                .when(choice == status, |row| row.bg(rgb(theme.accent_soft)))
                                .hover(move |row| row.bg(rgb(theme.raised)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.history.status = choice;
                                    this.history.status_menu = false;
                                    this.history.timeline_cursor = None;
                                    cx.notify();
                                }))
                                .child(choice.label())
                        }),
                )
        });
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
                .border_l_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.surface))
                .text_size(px(12.))
                .text_color(rgb(theme.text))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    // Escape empties the search before it closes the timeline.
                    if this.timeline_query.read(cx).value().is_empty() {
                        this.block_command(BlockCommand::Timeline, window, cx);
                    } else {
                        this.timeline_query
                            .update(cx, |query, cx| query.set_value("", window, cx));
                        cx.notify();
                    }
                }))
                .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                    cx.stop_propagation();
                    this.step_timeline(true, cx);
                }))
                .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                    cx.stop_propagation();
                    this.step_timeline(false, cx);
                }))
                .capture_action(cx.listener(|this, _: &Enter, _, cx| {
                    cx.stop_propagation();
                    let at = this.history.timeline_cursor.unwrap_or(0);
                    if let Some(entry) = this.timeline_entries(cx).get(at) {
                        this.jump_to_entry(entry.block, cx);
                    }
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(6.))
                        .border_b_1()
                        .border_color(rgb(theme.line))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.timeline_query).aria_label("Search commands"),
                            ),
                        )
                        .child(
                            toggle("timeline-filter", "Filter by status", filtered, theme)
                                .h(px(26.))
                                .child(glyph("filter", filtered, theme))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.history.status_menu = !this.history.status_menu;
                                    cx.notify();
                                })),
                        ),
                )
                .children(statuses)
                .child(
                    div()
                        .id("timeline-rows")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(px(6.))
                        .pt(px(3.))
                        .pb(px(8.))
                        .children(empty.map(|message| {
                            div()
                                .px(px(6.))
                                .py(px(5.))
                                .text_color(rgb(theme.muted))
                                .child(message)
                        }))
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
