//! Mouse selection and links in the finished blocks, as RaKit's output behaves.

use super::{Pane, blocks::HoveredPath};
use crate::prefs::Prefs;
use gpui::{prelude::*, *};
use rakit_terminal::Block;
use regex::{Regex, RegexBuilder};
use std::{
    ops::Range,
    path::PathBuf,
    sync::{Arc, LazyLock},
};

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

/// Warp's default word separators, as RaKit ports them.
const SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?«»";

/// The word around `byte` when Smart Select is off; `allow` lists characters kept inside words.
fn plain_word(text: &str, byte: usize, allow: &str) -> Range<usize> {
    let part = |c: char| !c.is_whitespace() && (!SEPARATORS.contains(c) || allow.contains(c));
    let (head, tail) = text.split_at(byte);
    let start = head
        .char_indices()
        .rev()
        .take_while(|(_, c)| part(*c))
        .last()
        .map_or(byte, |(at, _)| at);
    let end = tail
        .char_indices()
        .find(|(_, c)| !part(*c))
        .map_or(text.len(), |(at, _)| byte + at);
    start..end
}

/// URL, e-mail, number, path and dotted name, tried in this order.
static SMART: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let word = r"\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\x{200c}\x{200d}";
    [
        r"[a-z][a-z\d.-]*://(([W.-]+(:[W.-]+)?@)?([W-]+((\.[W-]+)+)|(\[[:\da-f]+\]))(:\d{1,5})?)?([W.,@?^=%&:/~+#-]*[W@?^=%&/~+#-])?",
        r"[W\d!#$%&'*+\-/=?^\x60{|}~.]+@[a-z\d-]+\.[a-z\d.-]+[a-z\d-]",
        r"-?\d(\.\d+)?(e[+-]?\d+)",
        r"(~|\b[a-z]:|[W.*-]+)?[/\\][/\\W.*-]*",
        r"[W]+([.-][W]+)*",
    ]
    .iter()
    .map(|pattern| {
        RegexBuilder::new(&pattern.replace('W', word))
            .case_insensitive(true)
            .build()
            .expect("Smart Select pattern")
    })
    .collect()
});

/// What a double-click takes. Smart Select keeps whole URLs, paths and numbers.
pub(super) fn double_click(text: &str, byte: usize, smart: bool, allow: &str) -> Range<usize> {
    let mut byte = byte.min(text.len());
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    if !smart {
        return plain_word(text, byte, allow);
    }
    let base = plain_word(text, byte, "");
    // Matching stays within the run of non-space text, at most 1,000 characters a side.
    let start = text[..byte]
        .char_indices()
        .rev()
        .take(1000)
        .take_while(|(_, c)| !c.is_whitespace())
        .last()
        .map_or(byte, |(at, _)| at);
    let end = text[byte..]
        .char_indices()
        .take(1000)
        .take_while(|(_, c)| !c.is_whitespace())
        .last()
        .map_or(byte, |(at, c)| byte + at + c.len_utf8());
    for pattern in SMART.iter() {
        for found in pattern.find_iter(&text[start..end]) {
            let (from, to) = (start + found.start(), start + found.end());
            if from <= byte && byte < to {
                return base.start.min(from)..base.end.max(to);
            }
        }
    }
    base
}

/// The web links of a line.
pub(super) fn links(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    for scheme in ["http://", "https://"] {
        let mut end = 0;
        for (start, _) in text.match_indices(scheme) {
            if start >= end {
                let rest = &text[start..];
                let delimiter = rest
                    .find(|c: char| c.is_whitespace() || "\"'`<>".contains(c))
                    .unwrap_or(rest.len());
                let link = rest[..delimiter].trim_end_matches(['.', ',', ')', ']', ':', ';']);
                end = start + link.len();
            }
            if end > start + scheme.len() {
                found.push(start..end);
            }
        }
    }
    found.sort_by_key(|range| range.start);
    found
}

fn path_word(text: &str, byte: usize) -> Option<Range<usize>> {
    let found = word(text, byte);
    // Between words, `word` reaches back to the one before.
    let on_word = text
        .get(byte..)
        .and_then(|tail| tail.chars().next())
        .is_some_and(|c| !c.is_whitespace() && !"\"'`()[]{}<>|;,".contains(c));
    let link = links(text).iter().any(|link| link.contains(&byte));
    (on_word && !link).then_some(found)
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
            2 => {
                let settings = &Prefs::get(cx).settings;
                Some(double_click(
                    text,
                    at.byte,
                    settings.smart_select,
                    &settings.word_chars,
                ))
            }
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

    /// The word a path could be at `at`; none between words or on a web link.
    pub(super) fn path_word(&self, at: Pos) -> Option<Range<usize>> {
        let block = self.history.blocks.iter().find(|b| b.id == at.block)?;
        path_word(line_text(block, at.part, at.line), at.byte)
    }

    /// Track the pointer so a file or folder name under it looks clickable.
    pub(super) fn hover_path(&mut self, at: Option<Pos>, cx: &mut Context<Self>) {
        let next = at.and_then(|at| {
            Some(HoveredPath {
                block: at.block,
                line: at.line,
                word: self.path_word(at)?,
                exists: false,
            })
        });
        let same = match (&self.history.hovered_path, &next) {
            (Some(old), Some(new)) => {
                (old.block, old.line, &old.word) == (new.block, new.line, &new.word)
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.history.hovered_path = next;
        cx.notify();
        if let Some(at) = at {
            self.with_path(at, cx, move |pane, _, cx| {
                if let Some(path) = &mut pane.history.hovered_path
                    && (path.block, path.line) == (at.block, at.line)
                    && path.word.contains(&at.byte)
                {
                    path.exists = true;
                    cx.notify();
                }
            });
        }
    }

    /// The end of a press: a click that never moved follows the link under it.
    pub(super) fn release_text(
        &mut self,
        at: Pos,
        anchor: Option<Point<Pixels>>,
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
        } else if anchor.is_none() {
            // Blank space beside a name is not the name.
        } else if block.remote_session != 0 {
            let shell = self.terminal.shell_context();
            if !event.modifiers.platform || shell.remote_session != block.remote_session {
                return;
            }
            let token = path_of(&text[word(text, at.byte)]);
            if token.is_empty() {
                return;
            }
            let path = if let Some(rest) = token.strip_prefix("~/") {
                PathBuf::from(&shell.remote_catalog.home).join(rest)
            } else if let Some(cwd) = &block.cwd {
                PathBuf::from(cwd).join(token)
            } else {
                return;
            };
            if let Some(path) = path.to_str() {
                window
                    .dispatch_action(Box::new(crate::workspace::PreviewPath(path.to_owned())), cx);
            }
        } else if event.modifiers.platform {
            self.with_path(at, cx, |_, path, cx| cx.open_with_system(&path));
        } else if at.part == 1
            && !event.modifiers.modified()
            && let Some(position) = anchor
        {
            // A plain click on a path offers what to do with it.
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
        if block.remote_session != 0 {
            return;
        }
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
pub(super) enum Pair {
    /// Insert `text` over the selection, then select these bytes of it.
    Insert { text: String, select: Range<usize> },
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
    // Not `*`: GPUI's prelude has its own `test`.
    use super::{Pair, Pos, Selection, double_click, links, pair, path_of, word};

    #[test]
    fn double_click_follows_smart_select() {
        let text = "see https://a.io/x?y=1, or src/main.rs:12 (foo-bar)";
        let take = |at: &str, smart, allow| {
            let byte = text.find(at).unwrap();
            &text[double_click(text, byte, smart, allow)]
        };
        assert_eq!(take("a.io", true, ""), "https://a.io/x?y=1");
        assert_eq!(take("main", true, ""), "src/main.rs");
        assert_eq!(take("bar", true, ""), "foo-bar");
        assert_eq!(take("bar", false, ""), "bar");
        assert_eq!(take("main", false, "./"), "src/main.rs");
    }

    // From RaKit's `terminal-mouse-selection.test.mjs`.
    #[test]
    fn smart_select_follows_the_legacy_precedence() {
        for (text, at, expected) in [
            (
                "'https://example.com/a-file.ts?q=one#part.'",
                "file",
                "https://example.com/a-file.ts?q=one#part",
            ),
            (
                "(user.name+tag@example.co.id)",
                "tag",
                "user.name+tag@example.co.id",
            ),
            ("value=-6.02e+23;", "02", "-6.02e+23"),
            ("value=-٦.٠٢e+٢٣;", "٠٢", "-٦.٠٢e+٢٣"),
            ("cat ~/src/my-file.ts", "file", "~/src/my-file.ts"),
            ("cat 日本/実験ファイル.txt", "実験", "日本/実験ファイル.txt"),
            (r"日本C:\path", "path", r"\path"),
            ("echo e\u{301}quipe-name", "quipe", "e\u{301}quipe-name"),
            ("(foo-bar.baz)", "bar", "foo-bar.baz"),
            ("--foo--bar", "bar", "bar"),
            ("foo + bar", "+", ""),
        ] {
            let range = double_click(text, text.find(at).unwrap(), true, "");
            assert_eq!(&text[range], expected, "{text}");
        }
        let long = "a".repeat(4_000);
        assert_eq!(double_click(&long, 2_000, true, ""), 0..long.len());
        assert_eq!(double_click("", 0, true, ""), 0..0);
        let text = "cat ~/src/foo-bar.txt next";
        let take =
            |smart, allow| &text[double_click(text, text.find("bar").unwrap(), smart, allow)];
        assert_eq!(take(false, ""), "bar");
        assert_eq!(take(false, "-.~/\\ \t\n"), "~/src/foo-bar.txt");
    }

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

    #[test]
    fn blank_space_beside_a_name_is_not_a_path() {
        use super::path_word;
        let line = "go    flutter";
        assert_eq!(path_word(line, 0), Some(0..2));
        assert_eq!(path_word(line, 3), None);
        assert_eq!(path_word(line, line.len()), None);
        assert_eq!(path_word(line, 8), Some(6..13));
    }
}
