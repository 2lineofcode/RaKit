use super::colors::{color, dimmed};
use super::*;
use alacritty_terminal::vte::ansi::{Color, NamedColor};

impl Terminal {
    /// Screen rows in use from the top, for a running command drawn above the composer.
    pub fn content_rows(&self) -> usize {
        let term = self.shared.grid.lock().unwrap();
        let rows = term.screen_lines();
        if term.grid().display_offset() > 0 {
            return rows;
        }
        let used = |line: usize| {
            (0..term.columns()).any(|column| {
                let cell = &term.grid()[Line(line as i32)][Column(column)];
                cell.c != ' '
                    || cell.bg != Color::Named(NamedColor::Background)
                    || cell.flags.contains(Flags::INVERSE)
            })
        };
        let cursor = term.grid().cursor.point.line.0.max(0) as usize;
        let last = (cursor + 1..rows).rev().find(|&line| used(line));
        (last.unwrap_or(cursor) + 1).min(rows)
    }

    pub fn frame(&self) -> Frame {
        let mut term = self.shared.grid.lock().unwrap();
        let palette = *self.shared.colors.lock().unwrap();
        let visible = term.renderable_content();
        let highlight = self.shared.search.lock().unwrap();
        let highlight = highlight.as_ref().map(|(_, range)| range);
        let offset = visible.display_offset as i32;
        let point = visible.cursor.point;
        let caret = match visible.cursor.shape {
            CursorShape::Hidden => None,
            CursorShape::Beam => Some(Caret::Beam),
            CursorShape::Underline => Some(Caret::Underline),
            _ => Some(Caret::Block),
        };
        // Typing the server has not echoed yet, drawn underlined after the cursor.
        let predicted = self
            .shared
            .predictor
            .lock()
            .unwrap()
            .visible(Instant::now())
            .filter(|_| !visible.mode.contains(TermMode::ALT_SCREEN));
        let mut point = point;
        if let Some((line, col, typed)) = &predicted
            && point.line.0 == *line
        {
            point.column = Column(col + typed.len());
        }
        let row = point.line.0 + offset;
        let cursor = caret
            .filter(|_| (0..term.screen_lines() as i32).contains(&row))
            .map(|caret| (row as usize, point.column.0, caret));
        let mut runs: Vec<GlyphRun> = Vec::new();
        for cell in visible.display_iter {
            let row = (cell.point.line.0 + offset) as usize;
            let col = cell.point.column.0;
            let flags = cell.flags;
            if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let mut fg = color(cell.fg, visible.colors, &palette);
            let mut bg = color(cell.bg, visible.colors, &palette);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if flags.contains(Flags::DIM) {
                fg = dimmed(fg, bg);
            }
            if visible
                .selection
                .is_some_and(|range| range.contains(cell.point))
            {
                bg = palette.selection;
                fg = palette.selection_text.unwrap_or(fg);
            } else if highlight.is_some_and(|range| range.contains(&cell.point)) {
                bg = palette.highlight;
            }
            let width = if flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            let guess = predicted.as_ref().and_then(|(line, start, typed)| {
                let at = col.checked_sub(*start)?;
                (cell.point.line.0 == *line)
                    .then(|| typed.get(at).copied())
                    .flatten()
            });
            let c = if flags.contains(Flags::HIDDEN) {
                ' '
            } else {
                guess.unwrap_or(cell.c)
            };
            // A suggestion's grey must not color what was typed.
            if guess.is_some() {
                fg = palette.foreground;
            }
            let underline = guess.is_some() || flags.intersects(Flags::ALL_UNDERLINES);
            let strikeout = flags.contains(Flags::STRIKEOUT);
            if c == ' ' && bg == palette.background && !underline && !strikeout {
                continue;
            }
            let bold = flags.contains(Flags::BOLD);
            let italic = flags.contains(Flags::ITALIC);
            let combined = if c == ' ' { None } else { cell.zerowidth() };
            // Wide and combining glyphs use their own shaping run to preserve the next cell's column.
            if width == 1
                && combined.is_none()
                && let Some(last) = runs.last_mut()
                && last.text.is_ascii()
                && c.is_ascii()
                && last.row == row
                && last.col + last.width == col
                && last.fg == fg
                && last.bg == bg
                && last.bold == bold
                && last.italic == italic
                && last.underline == underline
                && last.strikeout == strikeout
            {
                last.text.push(c);
                last.width += 1;
            } else {
                let mut text = c.to_string();
                if let Some(chars) = combined {
                    text.extend(chars);
                }
                runs.push(GlyphRun {
                    row,
                    col,
                    width,
                    text,
                    fg,
                    bg,
                    bold,
                    italic,
                    underline,
                    strikeout,
                });
            }
        }
        let until = term.screen_lines() as i32 - offset;
        term.grid_mut().release_cached_rows(-offset, until);
        let caret_cell = (
            row.clamp(0, term.screen_lines() as i32 - 1) as usize,
            point.column.0,
        );
        Frame {
            runs,
            cursor,
            caret_cell,
        }
    }
}
