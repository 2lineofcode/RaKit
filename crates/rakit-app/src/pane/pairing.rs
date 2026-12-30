//! Composer edits for paired delimiters and control keys.

use super::Pane;
use gpui::{prelude::*, *};
use std::ops::Range;

impl Pane {
    /// Handle one typed composer key for bracket and quote pairing.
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
        let Some(typed) = keys.key_char.as_deref() else {
            return false;
        };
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
        match pair(typed, before, selected, after) {
            Some(Pair::Skip) => {
                let next = range.start + typed.len();
                self.pair_run = None;
                self.composer
                    .update(cx, |editor, cx| editor.set_selected_range(next..next, cx));
            }
            Some(Pair::Insert { text, select }) => {
                let run = self.pair_run.take().map_or(0, |run| run.count);
                let caret = range.start + select.start..range.start + select.end;
                self.composer.update(cx, |editor, cx| {
                    editor.replace(text, window, cx);
                    editor.set_selected_range(caret.clone(), cx);
                });
                // Wrapping a selection is not a run that Backspace takes back.
                if caret.is_empty() {
                    self.pair_run = Some(PairRun {
                        count: run + 1,
                        draft: self.composer.read(cx).value().to_string(),
                        cursor: caret.start,
                    });
                }
            }
            None => return false,
        }
        true
    }

    /// Any other edit or caret move ends a run of automatic pairs.
    pub(super) fn check_pair_run(&mut self, cx: &App) {
        let editor = self.composer.read(cx);
        if self.pair_run.as_ref().is_some_and(|run| {
            editor.cursor() != run.cursor
                || !editor.selected_range().is_empty()
                || *editor.value() != run.draft
        }) {
            self.pair_run = None;
        }
    }

    /// Backspace or Delete inside a fresh pair takes both halves.
    pub(super) fn delete_pair(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.check_pair_run(cx);
        let editor = self.composer.read(cx);
        if editor.is_composing() || self.terminal.shell_context().busy {
            return false;
        }
        let Some(mut run) = self.pair_run.take() else {
            return false;
        };
        let draft = run.draft.as_str();
        let before = draft[..run.cursor].chars().next_back();
        let after = draft[run.cursor..].chars().next();
        let range = run.cursor - before.map_or(0, char::len_utf8)
            ..run.cursor + after.map_or(0, char::len_utf8);
        run.cursor = range.start;
        self.composer.update(cx, |editor, cx| {
            editor.begin_undo_group();
            editor.set_selected_range(range, cx);
            editor.replace("", window, cx);
            editor.end_undo_group();
        });
        run.draft = self.composer.read(cx).value().to_string();
        run.count -= 1;
        if run.count > 0 {
            self.pair_run = Some(run);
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

/// Automatic pairs typed in a row, and where the caret must still be.
pub(super) struct PairRun {
    count: usize,
    draft: String,
    cursor: usize,
}

/// What pairing does with one typed key.
#[derive(Debug, PartialEq)]
enum Pair {
    /// Insert `text` over the selection, then select these bytes of it.
    Insert { text: String, select: Range<usize> },
    /// The closer is already there; step over it.
    Skip,
}

/// RaKit's "Pair quotes and brackets", for a key typed between `before` and `after`.
fn pair(typed: &str, before: &str, selected: &str, after: &str) -> Option<Pair> {
    let mut letters = typed.chars();
    let (typed, None) = (letters.next()?, letters.next()) else {
        return None;
    };
    let next = after.chars().next();
    if selected.is_empty() && next == Some(typed) && ")]}\"'".contains(typed) {
        return Some(Pair::Skip);
    }
    let close = match typed {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' | '\'' => typed,
        _ => return None,
    };
    let text = format!("{typed}{selected}{close}");
    let open = typed.len_utf8();
    // No quote pair beside a word (`don't`).
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    if selected.is_empty() && close == typed && (word(before.chars().next_back()) || word(next)) {
        return None;
    }
    Some(Pair::Insert {
        text,
        select: open..open + selected.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::{Pair, pair};
    // Cases of RaKit's pairing tests in `terminal-editor.test.mjs`.
    #[test]
    fn pairs_like_an_editor() {
        let insert = |text: &str, select| {
            Some(Pair::Insert {
                text: text.into(),
                select,
            })
        };
        for (symbol, both) in [("(", "()"), ("[", "[]"), ("{", "{}")] {
            assert_eq!(pair(symbol, "ab", "", "cd"), insert(both, 1..1));
        }
        for quote in ["'", "\""] {
            for (before, after) in [("", "hello"), ("hello", ""), ("日", "本"), ("𝟙", "")] {
                assert_eq!(pair(quote, before, "", after), None, "{before}{after}");
            }
            assert_eq!(
                pair(quote, "a _", "", " b"),
                insert(&format!("{quote}{quote}"), 1..1)
            );
            assert_eq!(
                pair(quote, "a", "日本😀", "b"),
                insert(&format!("{quote}日本😀{quote}"), 1..11)
            );
        }
        assert_eq!(pair(")", "x", "", ")y"), Some(Pair::Skip));
        assert_eq!(pair("`", "", "", ""), None);
        assert_eq!(pair("(text", "", "", ""), None, "paste is not rewritten");
    }
}
