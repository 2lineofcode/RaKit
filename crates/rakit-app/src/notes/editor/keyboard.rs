use super::*;

impl NoteEditor {
    fn previous(&self, at: usize) -> usize {
        self.text[..at]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn next(&self, at: usize) -> usize {
        self.text[at..]
            .chars()
            .next()
            .map_or(at, |character| at + character.len_utf8())
    }

    fn word(&self, at: usize, forward: bool) -> usize {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        if forward {
            let rest = &self.text[at..];
            let start = rest.find(word).unwrap_or(rest.len());
            at + start
                + rest[start..]
                    .find(|c| !word(c))
                    .unwrap_or(rest.len() - start)
        } else {
            let head = self.text[..at].trim_end_matches(|c| !word(c));
            head.trim_end_matches(word).len()
        }
    }

    /// Up and Down follow the screen, so wrapped lines and widgets work.
    fn vertical(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let cursor = self.cursor();
        let target = {
            let rows = self.rows.borrow();
            let Some(index) = rows
                .iter()
                .position(|row| row.range.start <= cursor && cursor <= row.range.end)
            else {
                return;
            };
            let row = &rows[index];
            let display = to_display(&row.segments, cursor);
            let position = row
                .line
                .position_for_index(display, row.line_height)
                .unwrap_or_default();
            let x = self.goal.unwrap_or(position.x);
            self.goal = Some(x);
            let y = position.y
                + if down {
                    row.line_height
                } else {
                    -row.line_height
                };
            let inside = y >= px(0.) && y < row.line.size(row.line_height).height;
            if inside {
                index_at(row, point(x, y))
            } else if down {
                // A gap before the next row means a widget sits there.
                let next = self.text.len().min(row.range.end + 1);
                match rows.get(index + 1) {
                    Some(below) if below.range.start == next => index_at(below, point(x, px(0.))),
                    _ => next,
                }
            } else {
                let previous = row.range.start.saturating_sub(1);
                match index.checked_sub(1).map(|index| &rows[index]) {
                    Some(above) if above.range.end == previous => {
                        let y = above.line.size(above.line_height).height - above.line_height;
                        index_at(above, point(x, y))
                    }
                    _ => previous,
                }
            }
        };
        let goal = self.goal;
        self.go(self.floor(target), extend, cx);
        self.goal = goal;
    }

    pub(super) fn key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.marked.is_some() || !self.focus.is_focused(window) {
            return;
        }
        let key = &event.keystroke;
        let modifiers = key.modifiers;
        let shift = modifiers.shift;
        let cursor = self.cursor();
        let selection = self.selection.clone();
        let command = modifiers.platform;
        let option = modifiers.alt;
        if modifiers.control && !command && !option {
            if self.control_key(&key.key, shift, cx) {
                cx.stop_propagation();
            }
            return;
        }
        match key.key.as_str() {
            "up" | "down" if option && !command => {
                let down = key.key == "down";
                if let Some(edit) = document::move_lines(&self.text, selection, down, shift) {
                    self.edit(edit, false, cx);
                }
            }
            "[" | "]" if command && !shift => self.indent(key.key == "[", cx),
            "k" if command && shift => {
                let edit = document::delete_lines(&self.text, selection);
                self.edit(edit, false, cx);
            }
            "enter" if command => {
                let edit = document::blank_line(&self.text, cursor);
                self.edit(edit, false, cx);
            }
            "pageup" | "pagedown" => self.page(key.key == "pagedown", shift, cx),
            "left" | "right" => {
                let forward = key.key == "right";
                let at = if command {
                    self.screen_line_edge(cursor, forward)
                } else if option {
                    self.word(cursor, forward)
                } else if !shift && !selection.is_empty() {
                    if forward {
                        selection.end
                    } else {
                        selection.start
                    }
                } else if forward {
                    self.next(cursor)
                } else {
                    self.previous(cursor)
                };
                self.goal = None;
                self.go(at, shift, cx);
            }
            "up" | "down" if command => {
                let at = if key.key == "up" { 0 } else { self.text.len() };
                self.go(at, shift, cx);
            }
            "up" | "down" => self.vertical(key.key == "down", shift, cx),
            "home" => self.go(document::line_start(&self.text, cursor), shift, cx),
            "end" => self.go(document::line_end(&self.text, cursor), shift, cx),
            "backspace" | "delete" => {
                if key.key == "backspace"
                    && !command
                    && !option
                    && let Some(edit) = document::delete_markup(&self.text, selection.clone())
                {
                    self.edit(edit, false, cx);
                    cx.stop_propagation();
                    return;
                }
                let range = if !selection.is_empty() {
                    selection
                } else if key.key == "delete" && option {
                    cursor..self.word(cursor, true)
                } else if key.key == "delete" {
                    cursor..self.next(cursor)
                } else if command {
                    document::line_start(&self.text, cursor)..cursor
                } else if option {
                    self.word(cursor, false)..cursor
                } else {
                    self.previous(cursor)..cursor
                };
                if !range.is_empty() {
                    self.insert(range, "", cx);
                }
            }
            "enter" if !command => {
                let edit = if shift {
                    let cursor = selection.start + 1;
                    Edit {
                        range: selection,
                        insert: "\n".into(),
                        select: cursor..cursor,
                    }
                } else {
                    document::newline(&self.text, selection)
                };
                if self.edit(edit, false, cx)
                    && !shift
                    && let Some(numbers) = document::renumber(&self.text, self.cursor())
                {
                    // One undo step covers the new item and the numbers after it.
                    let at = self.cursor();
                    self.edit(
                        Edit {
                            select: at..at,
                            ..numbers
                        },
                        false,
                        cx,
                    );
                    self.undo.pop();
                }
            }
            "a" if command && !shift => self.select_all(cx),
            "c" if command => self.copy(cx),
            "x" if command => self.cut(cx),
            "v" if command => self.paste_clipboard(cx),
            "z" if command => self.history(shift, cx),
            "i" if command && !shift => self.command(document::Action::Italic, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The Emacs keys macOS text fields also answer to.
    fn control_key(&mut self, key: &str, extend: bool, cx: &mut Context<Self>) -> bool {
        let cursor = self.cursor();
        let end = document::line_end(&self.text, cursor);
        self.goal = None;
        match key {
            "a" => self.go(document::line_start(&self.text, cursor), extend, cx),
            "e" => self.go(end, extend, cx),
            "b" => self.go(self.previous(cursor), extend, cx),
            "f" => self.go(self.next(cursor), extend, cx),
            "p" => self.vertical(false, extend, cx),
            "n" => self.vertical(true, extend, cx),
            "d" | "h" | "k" => {
                let range = match key {
                    _ if !self.selection.is_empty() => self.selection.clone(),
                    "d" => cursor..self.next(cursor),
                    "h" => self.previous(cursor)..cursor,
                    _ if cursor == end => cursor..self.next(cursor),
                    _ => cursor..end,
                };
                if !range.is_empty() {
                    self.insert(range, "", cx);
                }
            }
            _ => return false,
        }
        true
    }

    /// Command+Left/Right stop at the edge of the wrapped line on screen.
    fn screen_line_edge(&self, cursor: usize, forward: bool) -> usize {
        let rows = self.rows.borrow();
        let Some(row) = rows
            .iter()
            .find(|row| row.range.start <= cursor && cursor <= row.range.end)
        else {
            return cursor;
        };
        let y = row
            .line
            .position_for_index(to_display(&row.segments, cursor), row.line_height)
            .map_or(px(0.), |position| position.y);
        let edge = if forward { px(100_000.) } else { px(0.) };
        index_at(row, point(edge, y))
    }

    fn page(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let cursor = self.cursor();
        let target = {
            let rows = self.rows.borrow();
            rows.iter()
                .find(|row| row.range.start <= cursor && cursor <= row.range.end)
                .and_then(|row| {
                    row.line
                        .position_for_index(to_display(&row.segments, cursor), row.line_height)
                })
                .zip(
                    rows.iter()
                        .find(|row| row.range.start <= cursor && cursor <= row.range.end),
                )
                .map(|(position, row)| row.bounds.origin + position)
        };
        let Some(mut target) = target else {
            return;
        };
        let height = self.scroll.bounds().size.height;
        target.y += if down { height } else { -height };
        if let Some(at) = self.hit(target) {
            self.go(at, extend, cx);
        }
    }

    pub(super) fn indent(&mut self, outdent: bool, cx: &mut Context<Self>) {
        let edit = document::indent(&self.text, self.selection.clone(), outdent);
        self.edit(edit, false, cx);
    }
}
