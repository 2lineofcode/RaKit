//! RaKit's word, subword and visual-row movement in the composer.

use super::Pane;
use super::composer::{SEPARATORS, word_end, word_start};
use gpui::{prelude::*, *};
use gpui_kit::component::input::{
    Backspace, Delete, DeleteToNextWordEnd, DeleteToPreviousWordStart, MoveToNextWord,
    MoveToPreviousWord, SelectToNextWordEnd, SelectToPreviousWordStart,
};

#[derive(Clone, Copy)]
pub(super) enum Motion {
    Word,
    Subword,
    /// Start or end of the logical line, or of the next one when already there.
    Paragraph,
    Draft,
}

/// The next camelCase, snake_case or punctuation boundary from byte `at`.
fn subword(text: &str, at: usize, forward: bool) -> usize {
    let characters: Vec<char> = if forward {
        text[at..].chars().collect()
    } else {
        text[..at].chars().rev().collect()
    };
    let step = |end: usize, bytes: usize| {
        if forward { end + bytes } else { end - bytes }
    };
    let mut end = at;
    let mut inside = false;
    for (index, &current) in characters.iter().enumerate() {
        let next = characters.get(index + 1).copied();
        let after = characters.get(index + 2).copied();
        let separator = current == '_' || current.is_whitespace() || SEPARATORS.contains(current);
        if separator && inside {
            return end;
        }
        inside |= !separator;
        if inside && let Some(next) = next {
            let (lower, upper) = (current.is_lowercase(), current.is_uppercase());
            if forward {
                let camel = lower && next.is_uppercase();
                let acronym = upper && next.is_uppercase() && after.is_some_and(char::is_lowercase);
                if camel || acronym {
                    return end + current.len_utf8();
                }
            } else {
                if lower && next.is_uppercase() {
                    return end - current.len_utf8() - next.len_utf8();
                }
                if upper && next.is_lowercase() {
                    return end - current.len_utf8();
                }
            }
        }
        end = step(end, current.len_utf8());
    }
    end
}

fn paragraph(text: &str, at: usize, forward: bool) -> usize {
    if forward {
        match text[at..].find('\n') {
            None => text.len(),
            Some(0) => text[at + 1..]
                .find('\n')
                .map_or(text.len(), |end| at + 1 + end),
            Some(end) => at + end,
        }
    } else {
        let start = text[..at].rfind('\n').map_or(0, |end| end + 1);
        if start == at && start > 0 {
            text[..start - 1].rfind('\n').map_or(0, |end| end + 1)
        } else {
            start
        }
    }
}

fn boundary(text: &str, at: usize, motion: Motion, forward: bool) -> usize {
    match motion {
        Motion::Word if forward => word_end(text, at),
        Motion::Word => word_start(text, at),
        Motion::Subword => subword(text, at, forward),
        Motion::Paragraph => paragraph(text, at, forward),
        Motion::Draft if forward => text.len(),
        Motion::Draft => 0,
    }
}

/// Cmd+Left alternates between the first text of a row and the row's start.
fn row_home(text: &str, row: usize, cursor: usize) -> usize {
    let indent = text[row..]
        .find(|c: char| c == '\n' || !c.is_whitespace())
        .unwrap_or(0);
    if cursor == row + indent {
        row
    } else {
        row + indent
    }
}

impl Pane {
    /// Move the caret to a boundary, keeping the anchor when `select`.
    pub(super) fn composer_move(
        &mut self,
        motion: Motion,
        forward: bool,
        select: bool,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let editor = self.composer.read(cx);
        if editor.is_composing() || self.terminal.shell_context().busy {
            return;
        }
        let draft = editor.value();
        let selection = editor.selected_range();
        let head = editor.cursor();
        let anchor = if head == selection.start {
            selection.end
        } else {
            selection.start
        };
        let target = boundary(&draft, head, motion, forward);
        let anchor = if select { anchor } else { target };
        self.end_last_argument(cx);
        self.composer.update(cx, |editor, cx| {
            editor.set_selected_range_with_direction(
                anchor.min(target)..anchor.max(target),
                target < anchor,
                cx,
            )
        });
    }

    /// Option+Backspace and Option+Delete, which leave the cut buffer alone.
    fn composer_delete_word(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let editor = self.composer.read(cx);
        if editor.is_composing() || self.terminal.shell_context().busy {
            return;
        }
        let mut range = editor.selected_range();
        if range.is_empty() {
            let at = editor.cursor();
            let to = boundary(&editor.value(), at, Motion::Word, forward);
            range = at.min(to)..at.max(to);
        }
        self.end_last_argument(cx);
        self.delete_range(range, false, window, cx);
    }

    pub(super) fn composer_row_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let editor = self.composer.read(cx);
        if editor.is_composing() || self.terminal.shell_context().busy {
            return;
        }
        let cursor = editor.cursor();
        let Some(caret) = editor.range_to_bounds(&(cursor..cursor)) else {
            return;
        };
        let (row, _) =
            editor.index_for_mouse_position(point(px(0.), caret.top() + caret.size.height / 2.));
        let target = row_home(&editor.value(), row.min(cursor), cursor);
        let _ = window;
        self.composer.update(cx, |editor, cx| {
            editor.set_selected_range(target..target, cx)
        });
    }

    /// Capture the text field's word actions to use RaKit's separators.
    pub(super) fn with_word_actions(&self, element: Div, cx: &mut Context<Self>) -> Div {
        element
            .capture_action(cx.listener(|this, _: &Backspace, window, cx| {
                if this.delete_pair(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Delete, window, cx| {
                if this.delete_pair(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveToPreviousWord, _, cx| {
                this.composer_move(Motion::Word, false, false, cx)
            }))
            .capture_action(cx.listener(|this, _: &MoveToNextWord, _, cx| {
                this.composer_move(Motion::Word, true, false, cx)
            }))
            .capture_action(cx.listener(|this, _: &SelectToPreviousWordStart, _, cx| {
                this.composer_move(Motion::Word, false, true, cx)
            }))
            .capture_action(cx.listener(|this, _: &SelectToNextWordEnd, _, cx| {
                this.composer_move(Motion::Word, true, true, cx)
            }))
            .capture_action(
                cx.listener(|this, _: &DeleteToPreviousWordStart, window, cx| {
                    this.composer_delete_word(false, window, cx)
                }),
            )
            .capture_action(cx.listener(|this, _: &DeleteToNextWordEnd, window, cx| {
                this.composer_delete_word(true, window, cx)
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{Motion, boundary, paragraph, row_home, subword};

    /// Legacy fixtures count characters.
    fn walk(text: &str, forward: bool, motion: Motion, expected: &[usize]) {
        let count = |byte: usize| text[..byte].chars().count();
        let mut at = if forward { 0 } else { text.len() };
        for &expected in expected {
            at = boundary(text, at, motion, forward);
            assert_eq!(count(at), expected, "{text} {forward}");
        }
        assert_eq!(boundary(text, at, motion, forward), at);
    }

    // From RaKit's `terminal-words.test.mjs`.
    #[test]
    fn words_skip_separators_and_keep_underscores() {
        let text = "git /tmp/foo_bar.ts --dry-run";
        walk(text, true, Motion::Word, &[3, 8, 16, 19, 25, 29]);
        walk(text, false, Motion::Word, &[26, 22, 17, 9, 5, 0]);
        for separators in [" --/%% ", "\n\t", "\u{85}\u{a0}", "«»"] {
            assert_eq!(
                boundary(separators, 0, Motion::Word, true),
                separators.len()
            );
            assert_eq!(
                boundary(separators, separators.len(), Motion::Word, false),
                0
            );
        }
    }

    #[test]
    fn subwords_match_the_warp_fixtures() {
        for (text, forward, backward) in [
            ("snake_case", &[5, 10][..], &[6, 0][..]),
            ("camelCase", &[5, 9], &[5, 0]),
            ("ALetter", &[1, 7], &[1, 0]),
            ("endWithA", &[3, 7, 8], &[7, 3, 0]),
            ("ABcD", &[1, 3, 4], &[3, 1, 0]),
            ("oneTwo_threeFour", &[3, 6, 12, 16], &[12, 7, 3, 0]),
            ("s_hOrt_Word", &[1, 3, 6, 11], &[7, 3, 2, 0]),
            (
                "test/c/ab/word_with_underscoresAndUHHCaps {восибing}",
                &[4, 6, 9, 14, 19, 31, 34, 37, 41, 51, 52],
                &[43, 37, 34, 31, 20, 15, 10, 7, 5, 0],
            ),
        ] {
            walk(text, true, Motion::Subword, forward);
            walk(text, false, Motion::Subword, backward);
        }
        let text = "👩‍💻_éTest__日本";
        assert_eq!(subword(text, 0, true), "👩‍💻".len());
        assert_eq!(subword(text, "👩‍💻".len(), true), "👩‍💻_é".len());
        assert_eq!(subword(text, text.len(), false), "👩‍💻_éTest__".len());
    }

    #[test]
    fn paragraphs_and_row_starts() {
        let text = "one\n  日本 two\nend";
        assert_eq!(paragraph(text, 1, true), 3);
        assert_eq!(paragraph(text, 3, true), 16);
        assert_eq!(paragraph(text, 6, false), 4);
        assert_eq!(paragraph(text, 4, false), 0);
        assert_eq!(row_home(text, 4, 12), 6);
        assert_eq!(row_home(text, 4, 6), 4);
        assert_eq!(row_home(text, 4, 4), 6);
    }
}
