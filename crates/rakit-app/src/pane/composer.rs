//! The composer's own keys, and what is painted over its text field.

use super::Pane;
use super::words::Motion;
use crate::prefs::Prefs;
use gpui::{prelude::*, *};
use gpui_kit::component::input::{MoveDown, MoveToEnd, MoveToStart, MoveUp, Paste};
use rakit_core::settings::Cursor;
use std::ops::Range;

/// Hint lines drawn after the caret, so a long saved command cannot cover the composer.
pub(super) const MAX_HINT_LINES: usize = 24;

#[derive(Action, Clone, Copy, PartialEq)]
#[action(namespace = rakit, no_json)]
pub(super) enum ComposerLine {
    MoveEnd,
    SelectEnd,
    DeleteStart,
    DeleteEnd,
    CutEnd,
    CutLine,
    RowStart,
    SubwordLeft,
    SubwordRight,
    SelectSubwordLeft,
    SelectSubwordRight,
}

pub(crate) fn bind(cx: &mut App) {
    let context = Some(super::COMPOSER_INPUT_KEYS);
    cx.bind_keys([
        #[cfg(target_os = "linux")]
        KeyBinding::new("ctrl-shift-z", gpui_kit::component::input::Redo, context),
        #[cfg(target_os = "linux")]
        KeyBinding::new("ctrl-shift-c", gpui_kit::component::input::Copy, context),
        #[cfg(target_os = "linux")]
        KeyBinding::new("ctrl-shift-v", Paste, context),
        KeyBinding::new("home", MoveToStart, context),
        KeyBinding::new("end", MoveToEnd, context),
        KeyBinding::new("ctrl-e", ComposerLine::MoveEnd, context),
        KeyBinding::new("shift-end", ComposerLine::SelectEnd, context),
        KeyBinding::new("cmd-shift-right", ComposerLine::SelectEnd, context),
        KeyBinding::new("cmd-backspace", ComposerLine::DeleteStart, context),
        KeyBinding::new("cmd-delete", ComposerLine::DeleteEnd, context),
        KeyBinding::new("ctrl-k", ComposerLine::CutEnd, context),
        KeyBinding::new("ctrl-u", ComposerLine::CutLine, context),
        KeyBinding::new("cmd-shift-k", ComposerLine::CutLine, context),
        KeyBinding::new("cmd-left", ComposerLine::RowStart, context),
        KeyBinding::new("ctrl-alt-left", ComposerLine::SubwordLeft, context),
        KeyBinding::new("ctrl-alt-right", ComposerLine::SubwordRight, context),
        KeyBinding::new(
            "ctrl-alt-shift-left",
            ComposerLine::SelectSubwordLeft,
            context,
        ),
        KeyBinding::new(
            "ctrl-alt-shift-right",
            ComposerLine::SelectSubwordRight,
            context,
        ),
    ]);
}

fn logical_line(text: &str, offset: usize) -> Range<usize> {
    let start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |at| offset + at);
    start..end
}

fn line_deletion(text: &str, selection: Range<usize>, action: ComposerLine) -> Range<usize> {
    match action {
        ComposerLine::DeleteStart => {
            let start = logical_line(text, selection.start).start;
            if start == selection.end {
                start.saturating_sub(1)..selection.end
            } else {
                start..selection.end
            }
        }
        ComposerLine::DeleteEnd | ComposerLine::CutEnd => {
            selection.start..logical_line(text, selection.end).end
        }
        ComposerLine::CutLine => logical_line(text, selection.start),
        _ => unreachable!("movement is handled before deletion"),
    }
}

/// RaKit's word separators; whitespace separates too.
pub(super) const SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?«»";

fn separator(c: char) -> bool {
    c.is_whitespace() || SEPARATORS.contains(c)
}

/// Where the word after byte `at` ends.
pub(super) fn word_end(text: &str, at: usize) -> usize {
    let mut inside = false;
    for (offset, c) in text[at..].char_indices() {
        if !separator(c) {
            inside = true;
        } else if inside {
            return at + offset;
        }
    }
    text.len()
}

/// Where the word before byte `at` starts.
pub(super) fn word_start(text: &str, at: usize) -> usize {
    let mut inside = false;
    for (offset, c) in text[..at].char_indices().rev() {
        if !separator(c) {
            inside = true;
        } else if inside {
            return offset + c.len_utf8();
        }
    }
    0
}

pub(super) fn last_argument_key(key: &Keystroke) -> bool {
    let mods = key.modifiers;
    key.key == "." && mods.alt && !mods.control && !mods.shift && !mods.platform
}

impl Pane {
    /// Whether `text` may replace the selection; the shell takes less than 64 KiB.
    pub(super) fn fits_draft(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let editor = self.composer.read(cx);
        let fits = draft_fits(editor.value().len(), editor.selected_range().len(), text);
        if !fits {
            self.composer_error = Some("Command is too large (maximum 64 KiB).");
            cx.notify();
        }
        fits
    }

    /// Refuse an oversized paste before the editor takes it.
    pub(super) fn composer_paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        // Files copied in Finder are uploaded, not typed as paths of this Mac.
        if self.pastes_files(cx) {
            cx.stop_propagation();
            return self.paste_clipboard(cx);
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
            && !self.fits_draft(&text, cx)
        {
            cx.stop_propagation();
        }
    }

    pub(super) fn composer_line(
        &mut self,
        action: &ComposerLine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.composer.read(cx);
        if editor.is_composing() || self.terminal.shell_context().busy {
            cx.stop_propagation();
            return;
        }
        self.end_last_argument(cx);
        cx.stop_propagation();
        match action {
            ComposerLine::RowStart => return self.composer_row_home(window, cx),
            ComposerLine::SubwordLeft => {
                return self.composer_move(Motion::Subword, false, false, cx);
            }
            ComposerLine::SubwordRight => {
                return self.composer_move(Motion::Subword, true, false, cx);
            }
            ComposerLine::SelectSubwordLeft => {
                return self.composer_move(Motion::Subword, false, true, cx);
            }
            ComposerLine::SelectSubwordRight => {
                return self.composer_move(Motion::Subword, true, true, cx);
            }
            _ => {}
        }
        if *action == ComposerLine::MoveEnd
            && let Some(command) = self.ghost(cx)
        {
            self.set_draft(&command, window, cx);
            return;
        }
        let editor = self.composer.read(cx);
        let draft = editor.value();
        let selection = editor.selected_range();
        match action {
            ComposerLine::MoveEnd | ComposerLine::SelectEnd => {
                let end = logical_line(&draft, selection.end).end;
                let anchor = match action {
                    ComposerLine::SelectEnd if editor.cursor() == selection.start => selection.end,
                    ComposerLine::SelectEnd => selection.start,
                    _ => end,
                };
                self.composer
                    .update(cx, |editor, cx| editor.set_selected_range(anchor..end, cx));
            }
            _ => {
                let range = line_deletion(&draft, selection, *action);
                let cut = matches!(action, ComposerLine::CutEnd | ComposerLine::CutLine);
                self.delete_range(range, cut, window, cx);
            }
        }
    }

    /// Keys the text field has no action for, plus pairing.
    pub(super) fn composer_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        if self.composer.read(cx).is_composing() {
            return;
        }
        if modifiers.alt
            && !modifiers.control
            && !modifiers.platform
            && !modifiers.shift
            && matches!(key.key.as_str(), "up" | "down")
            && !self.menu_open()
            && self.cycle_hint(key.key == "up", cx)
        {
            cx.stop_propagation();
            return;
        }
        if last_argument_key(key)
            && super::option_as_meta(&Prefs::get(cx).settings.option_as_meta_mode)
        {
            self.yank_last_argument(window, cx);
            cx.stop_propagation();
            return;
        }
        self.end_last_argument(cx);
        if modifiers.alt
            && !modifiers.control
            && !modifiers.platform
            && super::option_as_meta(&Prefs::get(cx).settings.option_as_meta_mode)
            && self.composer_meta_key(&key.key, modifiers.shift, cx)
        {
            cx.stop_propagation();
            return;
        }
        let control = modifiers.control && !modifiers.platform && !modifiers.alt;
        let editor = self.composer.read(cx);
        let draft = editor.value().to_string();
        let cursor = editor.cursor();
        let selection = editor.selected_range();
        match key.key.as_str() {
            #[cfg(target_os = "linux")]
            "c" if control && (!selection.is_empty() || modifiers.shift) => return,
            // Ctrl+C drops the draft and interrupts.
            "c" if control => {
                self.terminal.send(b"\x03");
                self.close_menu(cx);
                self.nav = None;
                if !draft.is_empty() {
                    self.set_draft("", window, cx);
                }
            }
            "d" if control && !modifiers.shift && self.delete_pair(window, cx) => {}
            "d" if control && !modifiers.shift && draft.is_empty() => {
                self.terminal.send(b"\x04");
            }
            "l" if control => {
                self.composer_control("l", window, cx);
            }
            "p" if control => self.composer_up(&MoveUp, window, cx),
            "n" if control => self.composer_down(&MoveDown, window, cx),
            "w" if control => {
                let range = if selection.is_empty() {
                    word_start(&draft, cursor)..cursor
                } else {
                    selection
                };
                self.delete_range(range, true, window, cx);
            }
            "y" if control => {
                let text = self.killed.clone();
                self.composer
                    .update(cx, |editor, cx| editor.replace(text, window, cx));
            }
            "d" if modifiers.alt && !modifiers.control && !modifiers.platform => {
                let range = if selection.is_empty() {
                    cursor..word_end(&draft, cursor)
                } else {
                    selection
                };
                self.delete_range(range, true, window, cx);
            }
            "enter" if modifiers.control || modifiers.alt => self
                .composer
                .update(cx, |editor, cx| editor.insert("\n", window, cx)),
            _ => {
                if Prefs::get(cx).settings.pair_brackets && self.pair_key(event, window, cx) {
                    cx.stop_propagation();
                }
                return;
            }
        }
        cx.stop_propagation();
    }

    /// Emacs movement while Option sends Meta.
    fn composer_meta_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        let (motion, forward, select) = match (key, shift) {
            ("b", _) => (Motion::Word, false, shift),
            ("f", _) => (Motion::Word, true, shift),
            ("a", false) => (Motion::Paragraph, false, false),
            ("e", false) => (Motion::Paragraph, true, false),
            ("[" | "{", _) => (Motion::Paragraph, false, false),
            ("]" | "}", _) => (Motion::Paragraph, true, false),
            ("<", _) | (",", true) => (Motion::Draft, false, false),
            (">", _) | (".", true) => (Motion::Draft, true, false),
            _ => return false,
        };
        self.composer_move(motion, forward, select, cx);
        true
    }

    pub(super) fn composer_double_click(
        &mut self,
        event: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.composer.read(cx);
        if event.click_count != 2 || event.modifiers.modified() || editor.is_composing() {
            return;
        }
        let (offset, _) = editor.index_for_mouse_position(event.position);
        let settings = &Prefs::get(cx).settings;
        let range = super::select::double_click(
            &editor.value(),
            offset,
            settings.smart_select,
            &settings.word_chars,
        );
        if !range.is_empty() {
            self.composer
                .update(cx, |editor, cx| editor.set_selected_range(range, cx));
        }
    }

    /// Optionally cut into the composer's own clipboard, which Ctrl+Y puts back.
    pub(super) fn delete_range(
        &mut self,
        range: Range<usize>,
        cut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = self.composer.read(cx).value();
        let Some(text) = draft.get(range.clone()).filter(|text| !text.is_empty()) else {
            return;
        };
        if cut {
            self.killed = text.to_owned();
        }
        self.composer.update(cx, |editor, cx| {
            editor.begin_undo_group();
            editor.set_selected_range(range, cx);
            editor.replace("", window, cx);
            editor.end_undo_group();
        });
    }

    /// The suggestion after the caret, and the block or underline cursor.
    pub(super) fn render_overlay(&self, family: SharedString, cx: &App) -> impl IntoElement {
        let prefs = Prefs::get(cx);
        let theme = prefs.theme;
        let size = prefs.font_size();
        let shape = prefs.settings.cursor;
        let key = if prefs.settings.tab_behavior == "autosuggestions" {
            "⇥"
        } else {
            "→"
        };
        let key: SharedString = match self.hint_position() {
            Some((index, count)) => format!("{key}  {index}/{count}  Alt ↑↓").into(),
            None => key.into(),
        };
        let cell = self.cell;
        let composer = self.composer.clone();
        let command = self.ghost(cx);
        canvas(
            |_, _, _| (),
            // Painted after the field, so the caret position is this frame's.
            move |bounds, _, window, cx| {
                let editor = composer.read(cx);
                if !composer.focus_handle(cx).is_focused(window)
                    || !editor.selected_range().is_empty()
                {
                    return;
                }
                let draft = editor.value();
                let cursor = editor.cursor();
                let Some(caret) = editor.range_to_bounds(&(cursor..cursor)) else {
                    return;
                };
                let cursor_fill = match shape {
                    Cursor::Bar => None,
                    Cursor::Block => Some(Bounds::new(
                        caret.origin,
                        gpui::size(cell, caret.size.height),
                    )),
                    Cursor::Underline => Some(Bounds::new(
                        point(caret.left(), caret.bottom() - px(2.)),
                        gpui::size(cell, px(2.)),
                    )),
                };
                if let Some(area) = cursor_fill {
                    window.paint_quad(fill(area, rgba((theme.cursor << 8) | 0x8c)));
                }
                let Some(rest) = command
                    .as_deref()
                    .and_then(|command| command.strip_prefix(&*draft))
                else {
                    return;
                };
                let run = |text: &str, color: u32| TextRun {
                    len: text.len(),
                    font: font(family.clone()),
                    color: rgba(color).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shape_line = |window: &mut Window, text: SharedString, size, color| {
                    let run = run(&text, color);
                    window.text_system().shape_line(text, size, &[run], None)
                };
                let muted = (theme.muted << 8) | 0xb3;
                let badge = shape_line(window, key, px(11.), (theme.secondary << 8) | 0xff);
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    // Like RaKit's hint: the first line continues the caret, the rest
                    // wrap from the left edge, and the key sits after the last word.
                    let line_height = caret.size.height;
                    let (left, right) = (bounds.left(), bounds.right());
                    let mut origin = caret.origin;
                    let mut start_x = caret.left();
                    let mut badge_at = None;
                    for (index, text) in rest.split('\n').take(MAX_HINT_LINES).enumerate() {
                        if index > 0 {
                            origin = point(left, origin.y + line_height);
                            start_x = left;
                        }
                        let wrap = (right - start_x).max(line_height * 4.);
                        let shaped = (!text.is_empty())
                            .then(|| {
                                let run = run(text, muted);
                                window
                                    .text_system()
                                    .shape_text(
                                        text.to_owned().into(),
                                        size,
                                        &[run],
                                        Some(wrap),
                                        None,
                                    )
                                    .ok()
                                    .and_then(|lines| lines.into_iter().next())
                            })
                            .flatten();
                        let Some(line) = shaped else {
                            badge_at = Some(point(start_x, origin.y));
                            continue;
                        };
                        let rows = line.wrap_boundaries.len() + 1;
                        let _ = line.paint(origin, line_height, TextAlign::Left, None, window, cx);
                        let last_row = origin.y + line_height * (rows - 1) as f32;
                        let end_x = if rows == 1 {
                            start_x + line.width()
                        } else {
                            left + (line.width() - wrap * (rows - 1) as f32).max(px(0.))
                        };
                        badge_at = Some(point(end_x, last_row));
                        origin.y = last_row;
                    }
                    let Some(at) = badge_at else {
                        return;
                    };
                    let frame = Bounds::new(
                        point(at.x + px(10.), at.y + (line_height - px(15.)) / 2.),
                        gpui::size(badge.width() + px(12.), px(15.)),
                    );
                    window.paint_quad(quad(
                        frame,
                        px(4.),
                        rgba(0),
                        px(1.),
                        rgb(theme.control_border),
                        BorderStyle::Solid,
                    ));
                    let _ = badge.paint(
                        frame.origin + point(px(6.), px(0.)),
                        px(15.),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

fn draft_fits(draft: usize, selected: usize, text: &str) -> bool {
    draft.saturating_sub(selected) + text.len() < 64 * 1024
}

#[cfg(test)]
mod tests {
    use super::{ComposerLine, line_deletion, logical_line, word_end, word_start};

    #[test]
    fn line_deletion_expands_to_selection_edges_without_consuming_the_next_line() {
        let draft = "first\nsecond line\nthird";
        assert_eq!(
            line_deletion(draft, 9..12, ComposerLine::DeleteStart),
            6..12
        );
        assert_eq!(line_deletion(draft, 9..12, ComposerLine::DeleteEnd), 9..17);
        assert_eq!(line_deletion(draft, 5..5, ComposerLine::DeleteEnd), 5..5);
        assert_eq!(line_deletion(draft, 6..6, ComposerLine::DeleteStart), 5..6);
        assert_eq!(line_deletion(draft, 9..19, ComposerLine::CutLine), 6..17);
        assert_eq!(logical_line("é\n東京", 6), 3..9);
    }

    #[test]
    fn words_stop_at_punctuation() {
        let text = "git commit --amend";
        assert_eq!(word_end(text, 3), 10);
        assert_eq!(word_end(text, 10), text.len());
        assert_eq!(word_start(text, text.len()), 13);
        assert_eq!(word_start(text, 10), 4);
    }
}

#[cfg(test)]
mod paste_limit_tests {
    #[test]
    fn a_paste_keeps_the_draft_under_64_kib() {
        let most = "x".repeat(64 * 1024 - 1);
        assert!(super::draft_fits(0, 0, &most));
        assert!(!super::draft_fits(1, 0, &most));
        // Replacing a selection frees its room.
        assert!(super::draft_fits(1, 1, &most));
    }
}
