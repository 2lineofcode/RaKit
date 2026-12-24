//! Mouse selection and links in the finished blocks, as RaKit's output behaves.

use super::Pane;
use gpui::{prelude::*, *};
use rakit_terminal::Block;
use std::{ops::Range, path::PathBuf, sync::Arc};

/// A byte in a block. The command precedes the output; ids grow with time, so the
/// derived order is reading order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Pos {
    pub block: u64,
    /// 0 for the command, 1 for the output.
    pub part: u8,
    pub line: usize,
    pub byte: usize,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Selection {
    anchor: Pos,
    head: Pos,
    pub dragging: bool,
}

impl Selection {
    pub(super) fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    fn ends(&self) -> (Pos, Pos) {
        (self.anchor.min(self.head), self.anchor.max(self.head))
    }

    /// The selected bytes of one line of `len` bytes.
    pub(super) fn range(
        &self,
        block: u64,
        part: u8,
        line: usize,
        len: usize,
    ) -> Option<Range<usize>> {
        let (from, to) = self.ends();
        let here = |byte| Pos {
            block,
            part,
            line,
            byte,
        };
        if to <= here(0) || from >= here(len) {
            return None;
        }
        let start = if from > here(0) { from.byte } else { 0 };
        let end = if to < here(len) { to.byte } else { len };
        (start < end).then_some(start..end)
    }
}

/// The word around `byte`, keeping paths and URLs whole.
fn word(text: &str, byte: usize) -> Range<usize> {
    let part = |c: char| !c.is_whitespace() && !"\"'`()[]{}<>|;,".contains(c);
    let byte = byte.min(text.len());
    let start = text.get(..byte).map_or(0, |head| {
        head.char_indices()
            .rev()
            .take_while(|(_, c)| part(*c))
            .last()
            .map_or(byte, |(at, _)| at)
    });
    let end = text.get(byte..).map_or(byte, |tail| {
        tail.char_indices()
            .find(|(_, c)| !part(*c))
            .map_or(text.len(), |(at, _)| byte + at)
    });
    start..end
}

/// The web links of a line.
pub(super) fn links(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for scheme in ["http://", "https://"] {
        for (start, _) in text.match_indices(scheme) {
            let rest = &text[start..];
            let end = rest
                .find(|c: char| c.is_whitespace() || "\"'`<>".contains(c))
                .unwrap_or(rest.len());
            let link = rest[..end].trim_end_matches(['.', ',', ')', ']', ':', ';']);
            if link.len() > scheme.len() {
                found.push(start..start + link.len());
            }
        }
    }
    found.sort_by_key(|range| range.start);
    found
}

/// `path:line:column` as compilers print it, without the position.
fn path_of(token: &str) -> &str {
    let mut path = token.trim_end_matches([':', '.']);
    while let Some((head, tail)) = path.rsplit_once(':') {
        if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_digit()) {
            break;
        }
        path = head;
    }
    path
}

fn line_text(block: &Block, part: u8, line: usize) -> &str {
    if part == 0 {
        block.command.lines().nth(line).unwrap_or_default()
    } else {
        block.lines.get(line).map_or("", |line| line.text.as_str())
    }
}

/// The selected text; soft wrapped rows are joined back together.
fn copied(
    blocks: &[Arc<Block>],
    selection: &Selection,
    visible: impl Fn(&Block) -> Vec<usize>,
) -> String {
    let mut text = String::new();
    let mut joined = true;
    for block in blocks {
        let command = (0..block.command.lines().count()).map(|line| (0, line));
        let output = visible(block).into_iter().map(|line| (1, line));
        for (part, line) in command.chain(output) {
            let value = line_text(block, part, line);
            // An empty line has no bytes but still ends a line.
            let range = match selection.range(block.id, part, line, value.len()) {
                Some(range) => range,
                None => {
                    let (from, to) = selection.ends();
                    let here = Pos {
                        block: block.id,
                        part,
                        line,
                        byte: 0,
                    };
                    if !value.is_empty() || here <= from || here >= to {
                        continue;
                    }
                    0..0
                }
            };
            if !joined {
                text.push('\n');
            }
            text.push_str(value.get(range).unwrap_or_default());
            joined = part == 1 && block.lines.get(line).is_some_and(|line| line.wrapped);
        }
    }
    text
}

impl Pane {
    pub(super) fn selected_text(&self) -> Option<String> {
        let selection = self.history.selection.filter(|s| !s.is_empty())?;
        let text = copied(&self.history.blocks, &selection, |block| {
            self.history.visible_lines(block)
        });
        (!text.is_empty()).then_some(text)
    }

    /// Copy the block selection; false when there is none.
    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selected_text() else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }

    pub(super) fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if self.history.selection.take().is_some() {
            cx.notify();
        }
    }

    /// Select every block, as Cmd+A on the output does.
    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        self.history.selection = None;
        self.history.pick_all();
        cx.notify();
    }

    /// A press on a line's text: place the caret, or take the word or the line.
    pub(super) fn press_text(&mut self, at: Pos, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(block) = self.history.blocks.iter().find(|b| b.id == at.block) else {
            return;
        };
        let text = line_text(block, at.part, at.line);
        let span = match event.click_count {
            2 => Some(word(text, at.byte)),
            3.. => Some(0..text.len()),
            _ => None,
        };
        let held = self.history.selection.filter(|_| event.modifiers.shift);
        self.history.selection = Some(match (span, held) {
            (Some(span), _) => Selection {
                anchor: Pos {
                    byte: span.start,
                    ..at
                },
                head: Pos {
                    byte: span.end,
                    ..at
                },
                dragging: false,
            },
            (None, Some(selection)) => Selection {
                head: at,
                dragging: true,
                ..selection
            },
            (None, None) => Selection {
                anchor: at,
                head: at,
                dragging: true,
            },
        });
        cx.notify();
    }

    pub(super) fn drag_text(&mut self, to: Pos, cx: &mut Context<Self>) {
        if let Some(selection) = &mut self.history.selection
            && selection.dragging
            && selection.head != to
        {
            selection.head = to;
            cx.notify();
        }
    }

    /// The end of a press: a click that never moved follows the link under it.
    pub(super) fn release_text(
        &mut self,
        at: Pos,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(selection) = &mut self.history.selection else {
            return;
        };
        selection.dragging = false;
        if !selection.is_empty() || event.click_count != 1 {
            return;
        }
        let Some(block) = self.history.blocks.iter().find(|b| b.id == at.block) else {
            return;
        };
        let text = line_text(block, at.part, at.line);
        if at.part == 1
            && let Some(link) = links(text).into_iter().find(|link| link.contains(&at.byte))
        {
            cx.open_url(&text[link]);
        } else if event.modifiers.platform {
            self.with_path(at, cx, |_, path, cx| cx.open_with_system(&path));
        } else if at.part == 1 && !event.modifiers.modified() {
            // A plain click on a path offers what to do with it.
            let position = point(event.position.x, event.position.y + px(4.));
            let window = window.window_handle();
            self.with_path(at, cx, move |_, path, cx| {
                let pane = cx.entity();
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        pane.update(cx, |pane, cx| {
                            pane.open_path_menu(at.block, position, path, window, cx)
                        });
                    });
                });
            });
        }
    }

    /// Run `then` with the file or folder named under `at`, if there is one.
    pub(super) fn with_path(
        &mut self,
        at: Pos,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        let Some(block) = self.history.blocks.iter().find(|b| b.id == at.block) else {
            return;
        };
        let text = line_text(block, at.part, at.line);
        let token = path_of(&text[word(text, at.byte)]).to_owned();
        let Some(cwd) = block.cwd.clone().filter(|_| !token.is_empty()) else {
            return;
        };
        // The check reads the disk, so it stays off the main thread.
        let found = cx.background_spawn(async move {
            let path = match token.strip_prefix("~/") {
                Some(rest) => PathBuf::from(std::env::var_os("HOME")?).join(rest),
                None => PathBuf::from(cwd).join(token),
            };
            path.exists().then_some(path)
        });
        cx.spawn(async move |pane, cx| {
            if let Some(path) = found.await {
                let _ = pane.update(cx, |pane, cx| then(pane, path, cx));
            }
        })
        .detach();
    }

    /// Handle one composer key for bracket and quote pairing.
    pub(super) fn pair_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys = &event.keystroke;
        if keys.modifiers.platform || keys.modifiers.control || keys.modifiers.alt {
            return false;
        }
        let editor = self.composer.read(cx);
        let draft = editor.value().to_string();
        let range = editor.selected_range();
        let (Some(before), Some(selected), Some(after)) = (
            draft.get(..range.start),
            draft.get(range.clone()),
            draft.get(range.end..),
        ) else {
            return false;
        };
        // Backspace between an empty pair takes both.
        if keys.key == "backspace" {
            let around = (before.chars().next_back(), after.chars().next());
            let empty = matches!(
                around,
                (Some('('), Some(')'))
                    | (Some('['), Some(']'))
                    | (Some('{'), Some('}'))
                    | (Some('"'), Some('"'))
                    | (Some('\''), Some('\''))
                    | (Some('`'), Some('`'))
            );
            if !selected.is_empty() || !empty {
                return false;
            }
            self.replace_range(range.start - 1..range.start + 1, "", window, cx);
            return true;
        }
        let Some(typed) = keys.key_char.as_deref() else {
            return false;
        };
        match pair(typed, before, selected, after) {
            Some(Pair::Skip) => {
                self.replace_range(range.start..range.start + typed.len(), typed, window, cx);
            }
            Some(Pair::Insert { text, head }) => {
                let (lead, tail) = text.split_at(head);
                let whole = format!("{tail}{after}");
                let lead = format!("{before}{lead}");
                self.composer.update(cx, |editor, cx| {
                    // Setting the rest first leaves the caret where the lead ends.
                    editor.set_value(whole, window, cx);
                    editor.insert(lead, window, cx);
                });
            }
            None => return false,
        }
        true
    }

    /// Ctrl+C drops a draft, or interrupts when there is none; Ctrl+L clears.
    pub(super) fn composer_control(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match key {
            "c" => {
                if self.composer.read(cx).value().is_empty() {
                    self.input(b"\x03", cx);
                } else {
                    self.set_draft("", window, cx);
                }
                true
            }
            "l" => {
                self.clear(cx);
                true
            }
            _ => false,
        }
    }
}

/// What pairing does with one typed key.
#[derive(Debug, PartialEq)]
pub(super) enum Pair {
    /// Insert `text` over the selection and leave the caret after `head` bytes.
    Insert { text: String, head: usize },
    /// The closer is already there; step over it.
    Skip,
}

/// RaKit's "Pair quotes and brackets", for a key typed between `before` and `after`.
pub(super) fn pair(typed: &str, before: &str, selected: &str, after: &str) -> Option<Pair> {
    let mut letters = typed.chars();
    let (typed, None) = (letters.next()?, letters.next()) else {
        return None;
    };
    let next = after.chars().next();
    if selected.is_empty() && next == Some(typed) && ")]}\"'`".contains(typed) {
        return Some(Pair::Skip);
    }
    let close = match typed {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' | '\'' | '`' => typed,
        _ => return None,
    };
    if !selected.is_empty() {
        return Some(Pair::Insert {
            head: typed.len_utf8() + selected.len(),
            text: format!("{typed}{selected}{close}"),
        });
    }
    // Not inside a word, and no second quote after one (`don't`).
    let roomy = next.is_none_or(|c| c.is_whitespace() || ")]};|&".contains(c));
    let quote = close == typed;
    let after_word = before
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric() || c == '\\' || c == typed);
    (roomy && !(quote && after_word)).then(|| Pair::Insert {
        head: typed.len_utf8(),
        text: format!("{typed}{close}"),
    })
}

#[cfg(test)]
mod tests {
    // Not `*`: GPUI's prelude has its own `test`.
    use super::{Pair, Pos, Selection, links, pair, path_of, word};

    #[test]
    fn pairs_like_an_editor() {
        let both = |text: &str| {
            Some(Pair::Insert {
                text: text.into(),
                head: 1,
            })
        };
        assert_eq!(pair("(", "echo ", "", ""), both("()"));
        assert_eq!(pair("\"", "echo ", "", ""), both("\"\""));
        assert_eq!(pair("'", "don", "", ""), None);
        assert_eq!(pair(")", "(a", "", ")"), Some(Pair::Skip));
        assert_eq!(pair("(", "", "", "word"), None);
    }

    #[test]
    fn selects_across_lines_and_finds_tokens() {
        let at = |line, byte| Pos {
            block: 1,
            part: 1,
            line,
            byte,
        };
        let selection = Selection {
            anchor: at(2, 3),
            head: at(0, 4),
            dragging: false,
        };
        assert_eq!(selection.range(1, 1, 0, 10), Some(4..10));
        assert_eq!(selection.range(1, 1, 1, 5), Some(0..5));
        assert_eq!(selection.range(1, 1, 2, 9), Some(0..3));
        assert_eq!(selection.range(1, 1, 3, 9), None);
        assert_eq!(
            &"see (src/a.rs:3:1) now"[word("see (src/a.rs:3:1) now", 8)],
            "src/a.rs:3:1"
        );
        assert_eq!(path_of("src/a.rs:3:1:"), "src/a.rs");
        assert_eq!(links("open https://a.dev/x. now").first(), Some(&(5..20)));
    }
}
