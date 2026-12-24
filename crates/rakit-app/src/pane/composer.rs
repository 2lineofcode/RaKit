//! The composer's own keys, and what is painted over its text field.

use super::Pane;
use crate::prefs::Prefs;
use gpui::{prelude::*, *};
use gpui_kit::component::input::{MoveDown, MoveUp};
use rakit_core::settings::Cursor;

/// RaKit's word separators; whitespace separates too.
const SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?«»";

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
fn word_start(text: &str, at: usize) -> usize {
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

impl Pane {
    /// Keys the text field has no action for, plus pairing.
    pub(super) fn composer_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        let control = modifiers.control && !modifiers.platform && !modifiers.alt;
        let editor = self.composer.read(cx);
        let draft = editor.value().to_string();
        let cursor = editor.cursor();
        let selection = editor.selected_range();
        let line = draft[..selection.start].rfind('\n').map_or(0, |at| at + 1)
            ..draft[selection.end..]
                .find('\n')
                .map_or(draft.len(), |at| selection.end + at);
        match key.key.as_str() {
            // Ctrl+C drops the draft and interrupts.
            "c" if control => {
                self.terminal.send(b"\x03");
                self.close_menu(cx);
                self.nav = None;
                if !draft.is_empty() {
                    self.set_draft("", window, cx);
                }
            }
            "d" if control && !modifiers.shift && draft.is_empty() => {
                self.terminal.send(b"\x04");
            }
            "l" if control => {
                self.composer_control("l", window, cx);
            }
            "r" if control => self.open_search(window, cx),
            "p" if control => self.composer_up(&MoveUp, window, cx),
            "n" if control => self.composer_down(&MoveDown, window, cx),
            "space" if control => {
                if !self.menu_open() && !draft.trim().is_empty() {
                    self.look_up(true, window, cx);
                }
            }
            "u" if control => self.kill(line, window, cx),
            "w" if control => {
                let range = if selection.is_empty() {
                    word_start(&draft, cursor)..cursor
                } else {
                    selection
                };
                self.kill(range, window, cx);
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
                self.kill(range, window, cx);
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

    /// Cut into the composer's own clipboard, which Ctrl+Y puts back.
    fn kill(&mut self, range: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self.composer.read(cx).value();
        let Some(text) = draft.get(range.clone()).filter(|text| !text.is_empty()) else {
            return;
        };
        self.killed = text.to_owned();
        self.composer.update(cx, |editor, cx| {
            editor.set_selected_range(range, cx);
            editor.replace("", window, cx);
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
                    .and_then(|rest| rest.split('\n').next())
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
                let ghost = shape_line(
                    window,
                    rest.to_owned().into(),
                    size,
                    (theme.muted << 8) | 0xb3,
                );
                let badge = shape_line(window, key.into(), px(11.), (theme.secondary << 8) | 0xff);
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    let height = caret.size.height;
                    let _ = ghost.paint(caret.origin, height, TextAlign::Left, None, window, cx);
                    let frame = Bounds::new(
                        point(
                            caret.left() + ghost.width() + px(10.),
                            caret.top() + (height - px(15.)) / 2.,
                        ),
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

#[cfg(test)]
mod tests {
    use super::{word_end, word_start};

    #[test]
    fn words_stop_at_punctuation() {
        let text = "git commit --amend";
        assert_eq!(word_end(text, 3), 10);
        assert_eq!(word_end(text, 10), text.len());
        assert_eq!(word_start(text, text.len()), 13);
        assert_eq!(word_start(text, 10), 4);
    }
}
