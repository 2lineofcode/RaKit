//! Find in terminal, with RaKit's count, regex, case and block scope.

use super::Pane;
use crate::{icons::icon, prefs::Prefs};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{Escape, Input};
use rakit_terminal::Block;
use regex::{Regex, RegexBuilder};
use std::{collections::BTreeSet, ops::Range, sync::Arc};

/// Matches kept, as in RaKit.
const LIMIT: usize = 1000;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Match {
    pub block: u64,
    /// In the command rather than the output.
    pub command: bool,
    pub line: usize,
    pub range: Range<usize>,
}

#[derive(Default)]
pub(super) struct Search {
    regex: bool,
    sensitive: bool,
    /// Only the selected block.
    scoped: bool,
    matches: Vec<Match>,
    /// Zero is the match nearest the bottom.
    index: usize,
    truncated: bool,
    invalid: bool,
}

fn pattern(query: &str, sensitive: bool, regex: bool) -> Result<Regex, ()> {
    let source = if regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    RegexBuilder::new(&source)
        .case_insensitive(!sensitive)
        .size_limit(1 << 20)
        .build()
        .map_err(|_| ())
}

/// Newest block first, each from its bottom up; also whether some were left out.
fn matches(
    blocks: &[Arc<Block>],
    pattern: &Regex,
    visible: impl Fn(&Block) -> Vec<usize>,
    scope: Option<&BTreeSet<u64>>,
) -> (Vec<Match>, bool) {
    let mut found = Vec::new();
    for block in blocks.iter().rev() {
        if scope.is_some_and(|ids| !ids.contains(&block.id)) {
            continue;
        }
        let output = visible(block)
            .into_iter()
            .rev()
            .map(|line| (false, line, block.lines[line].text.as_str()));
        let mut command: Vec<_> = block
            .command
            .lines()
            .enumerate()
            .map(|(line, text)| (true, line, text))
            .collect();
        command.reverse();
        for (command, line, text) in output.chain(command) {
            let ranges: Vec<_> = pattern
                .find_iter(text)
                .map(|found| found.range())
                .filter(|range| !range.is_empty())
                .collect();
            for range in ranges.into_iter().rev() {
                if found.len() == LIMIT {
                    return (found, true);
                }
                found.push(Match {
                    block: block.id,
                    command,
                    line,
                    range,
                });
            }
        }
    }
    (found, false)
}

impl Pane {
    /// Recompute the block matches after the query, an option or the output changed.
    pub(super) fn search_blocks(&mut self, reveal: bool, cx: &mut Context<Self>) {
        let query = self.find.read(cx).value();
        let search = &mut self.search_state;
        search.matches.clear();
        search.truncated = false;
        search.invalid = false;
        if self.find_open && !query.is_empty() && query.len() <= 256 {
            match pattern(&query, search.sensitive, search.regex) {
                Ok(pattern) => {
                    let picked = self.history.picked();
                    let scope = Some(picked).filter(|ids| search.scoped && !ids.is_empty());
                    (search.matches, search.truncated) = matches(
                        &self.history.blocks,
                        &pattern,
                        |block| self.history.visible_lines(block),
                        scope,
                    );
                }
                Err(()) => search.invalid = true,
            }
        }
        if reveal {
            search.index = 0;
        }
        search.index = search.index.min(search.matches.len().saturating_sub(1));
        self.history
            .set_marks(&search.matches, search.index, reveal);
        cx.notify();
    }

    /// Move towards older output, or back towards the newest.
    pub(super) fn step_find(&mut self, older: bool, cx: &mut Context<Self>) {
        if !self.block_search() {
            self.run_find(older, cx);
            return;
        }
        let search = &mut self.search_state;
        let count = search.matches.len();
        if count == 0 {
            return;
        }
        search.index = (search.index + if older { 1 } else { count - 1 }) % count;
        self.history.set_marks(&search.matches, search.index, true);
        cx.notify();
    }

    /// Finished blocks are searched as a whole; a live grid only steps.
    pub(super) fn block_search(&self) -> bool {
        self.showing_blocks() && !self.live()
    }

    pub(super) fn search_flags(&self) -> (bool, bool) {
        (self.search_state.regex, self.search_state.sensitive)
    }

    fn change_search(&mut self, change: impl FnOnce(&mut Search), cx: &mut Context<Self>) {
        change(&mut self.search_state);
        self.found = None;
        self.terminal.clear_search();
        self.search_blocks(true, cx);
    }

    pub(super) fn render_find(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.find_open {
            return None;
        }
        let theme = Prefs::get(cx).theme;
        let search = &self.search_state;
        let blocks = self.block_search();
        let query = self.find.read(cx).value();
        let count = search.matches.len();
        let status = if query.is_empty() {
            "No matches".into()
        } else if search.invalid {
            "Invalid regular expression.".into()
        } else if !blocks {
            match self.found {
                Some(false) => "No matches".into(),
                _ => String::new(),
            }
        } else if count == 0 {
            "No matches".into()
        } else {
            let more = if search.truncated { "+" } else { "" };
            format!("{}/{count}{more}", search.index + 1)
        };
        let button = |id: &'static str, label: &'static str, on: bool, enabled: bool| {
            div()
                .id(id)
                .flex_none()
                .w(px(26.))
                .h(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx)
                })
                .when(on, |item| item.bg(rgb(theme.accent_soft)))
                .when(!enabled, |item| item.opacity(0.4))
                .when(enabled, |item| {
                    item.cursor_pointer()
                        .hover(move |item| item.bg(rgb(theme.raised)))
                })
        };
        let glyph = |name: &'static str, on: bool| {
            icon(name, 16., if on { theme.accent } else { theme.secondary })
        };
        let scopable = blocks && !self.history.picked().is_empty();
        let scope_label = if self.history.picked().len() > 1 {
            "Find in selected blocks"
        } else {
            "Search selected block"
        };
        let steps = !blocks || count > 0;
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(10.))
                .py(px(5.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.panel))
                .text_size(px(12.))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.close_find(window, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(40.))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(theme.control_border))
                        .bg(rgb(theme.control))
                        .child(
                            Input::new(&self.find)
                                .appearance(false)
                                .aria_label("Find terminal output"),
                        ),
                )
                .child(
                    div()
                        .max_w(px(180.))
                        .truncate()
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted))
                        .child(status),
                )
                .child(
                    button("find-regex", "Use regular expression", search.regex, true)
                        .child(glyph("regex", search.regex))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change_search(|search| search.regex = !search.regex, cx)
                        })),
                )
                .child(
                    button("find-case", "Match case", search.sensitive, true)
                        .child(glyph("case-sensitive", search.sensitive))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.change_search(|search| search.sensitive = !search.sensitive, cx)
                        })),
                )
                .child(
                    button(
                        "find-scope",
                        scope_label,
                        search.scoped && scopable,
                        scopable,
                    )
                    .text_color(rgb(theme.secondary))
                    .child("▣")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if scopable {
                            this.change_search(|search| search.scoped = !search.scoped, cx)
                        }
                    })),
                )
                .child(
                    button("find-previous", "Previous match", false, steps)
                        .child(glyph("chevron-up", false))
                        .on_click(cx.listener(|this, _, _, cx| this.step_find(true, cx))),
                )
                .child(
                    button("find-next", "Next match", false, steps)
                        .child(glyph("chevron-down", false))
                        .on_click(cx.listener(|this, _, _, cx| this.step_find(false, cx))),
                )
                .child(
                    button("find-close", "Close search", false, true)
                        .child(glyph("x", false))
                        .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
                )
                .into_any_element(),
        )
    }

    /// A bar that opens searches the selected blocks, if there are any.
    pub(super) fn scope_find(&mut self) {
        self.search_state.scoped = !self.history.picked().is_empty();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find_open = false;
        self.found = None;
        self.terminal.clear_search();
        self.history.clear_search();
        self.focus.focus(window, cx);
        self.search_blocks(true, cx);
    }

    /// Find in the selected blocks, from the block menu.
    pub(super) fn find_in_block(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.history.picked().contains(&id) {
            self.history.pick(id);
        }
        self.toggle_find(window, cx);
        self.search_state.scoped = true;
        self.search_blocks(true, cx);
    }
}

#[cfg(test)]
mod tests {
    // Not `*`: GPUI's prelude has its own `test`.
    use super::pattern;

    #[test]
    fn literal_and_case_options() {
        assert!(pattern("a.b", false, false).unwrap().is_match("A.B"));
        assert!(!pattern("a.b", true, false).unwrap().is_match("A.B"));
        assert!(!pattern("a.b", false, false).unwrap().is_match("axb"));
        assert!(pattern("a.b", false, true).unwrap().is_match("axb"));
        assert!(pattern("(", false, true).is_err());
    }
}
