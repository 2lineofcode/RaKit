use super::*;
use alacritty_terminal::{
    grid::Scroll,
    index::{Boundary, Direction, Point, Side},
    selection::{Selection, SelectionType},
    term::search::{RegexIter, RegexSearch},
};

impl Terminal {
    pub fn select(&self, row: usize, col: usize, right: bool, extend: bool) {
        let mut term = self.shared.grid.lock().unwrap();
        let row = row.min(term.screen_lines() - 1) as i32;
        let col = col.min(term.columns() - 1);
        let point = Point::new(Line(row - term.grid().display_offset() as i32), Column(col));
        let side = if right { Side::Right } else { Side::Left };
        if extend {
            if let Some(selection) = &mut term.selection {
                selection.update(point, side);
            }
        } else {
            term.selection = Some(Selection::new(SelectionType::Simple, point, side));
        }
    }

    /// Select the word, or the whole logical line, under a visible cell.
    pub fn select_unit(&self, row: usize, col: usize, line: bool) {
        let mut term = self.shared.grid.lock().unwrap();
        let point = visible_point(&term, row, col);
        let kind = if line {
            SelectionType::Lines
        } else {
            SelectionType::Semantic
        };
        term.selection = Some(Selection::new(kind, point, Side::Left));
    }

    /// The `http` or `https` URL under a visible cell, following soft wraps.
    pub fn url_at(&self, row: usize, col: usize) -> Option<String> {
        const LIMIT: usize = 2048;
        let term = self.shared.grid.lock().unwrap();
        let point = visible_point(&term, row, col);
        if let Some(link) = term.grid()[point.line][point.column].hyperlink() {
            let uri = link.uri();
            return (uri.len() <= LIMIT
                && !uri.chars().any(|c| c.is_whitespace() || c.is_control())
                && reqwest::Url::parse(uri)
                    .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host()))
            .then(|| uri.to_owned());
        }
        let start = term.line_search_left(point);
        let end = term.line_search_right(point);
        let columns = term.columns();
        let mut chars = Vec::new();
        let mut clicked = None;
        let mut line = start.line;
        while line <= end.line && chars.len() < columns * 32 {
            for column in 0..columns {
                let cell = &term.grid()[line][Column(column)];
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                if line == point.line && column == point.column.0 {
                    clicked = Some(chars.len());
                }
                chars.push(cell.c);
            }
            line += 1;
        }
        let clicked = clicked?;
        let boundary = |c: &char| c.is_whitespace() || c.is_control() || "\"'<>`".contains(*c);
        if chars.get(clicked).is_none_or(boundary) {
            return None;
        }
        let from = chars[..clicked]
            .iter()
            .rposition(boundary)
            .map_or(0, |i| i + 1);
        let to = chars[clicked..]
            .iter()
            .position(boundary)
            .map_or(chars.len(), |i| clicked + i);
        let word: String = chars[from..to].iter().collect();
        let at = word.find("https://").or_else(|| word.find("http://"))?;
        let url = word[at..].trim_end_matches(['.', ',', ';', ':', ')', ']', '}']);
        (url.len() <= LIMIT && !url.ends_with("//")).then(|| url.to_owned())
    }

    pub fn clear_search(&self) {
        self.shared.search.lock().unwrap().take();
    }

    /// Count grid matches and optionally move the active match.
    pub fn find(
        &self,
        needle: &str,
        navigate: Option<bool>,
        regex: bool,
        sensitive: bool,
        limit: usize,
    ) -> Option<(usize, Option<usize>)> {
        if needle.is_empty() || needle.len() > 256 || needle.chars().any(char::is_control) {
            return None;
        }
        // The inline flag overrides alacritty's smart case.
        let mut pattern = String::from(if sensitive { "(?-i)" } else { "(?i)" });
        for character in needle.chars() {
            if !regex && "\\.[]{}()*+?$^|".contains(character) {
                pattern.push('\\');
            }
            pattern.push(character);
        }
        let mut regex = RegexSearch::new(&pattern).ok()?;
        let mut term = self.shared.grid.lock().unwrap();
        let mut search = self.shared.search.lock().unwrap();
        let top = term.topmost_line();
        let bottom = term.bottommost_line();
        let first = Point::new(top, Column(0));
        let last = Point::new(bottom, term.last_column());
        let previous = search.as_ref().filter(|(query, _)| *query == pattern);
        let active = if let Some(backwards) = navigate {
            let direction = if backwards {
                Direction::Left
            } else {
                Direction::Right
            };
            let origin = match previous {
                Some((_, range)) if backwards => range.start().sub(&*term, Boundary::None, 1),
                Some((_, range)) => range.end().add(&*term, Boundary::None, 1),
                None if backwards => last,
                None => first,
            };
            term.search_next(&mut regex, origin, direction, direction.opposite(), None)
        } else {
            previous.map(|(_, range)| range.clone())
        };
        let mut count = 0;
        let mut current = None;
        for matched in
            RegexIter::new(last, first, Direction::Left, &*term, &mut regex).take(limit + 1)
        {
            count += 1;
            if active.as_ref() == Some(&matched) && count <= limit {
                current = Some(count);
            }
        }
        term.grid_mut().release_cached_rows(top.0, bottom.0 + 1);
        if navigate.is_some() {
            if let Some(range) = &active {
                let delta = -range.start().line.0 - term.grid().display_offset() as i32;
                term.scroll_display(Scroll::Delta(delta));
            }
            *search = active.map(|range| (pattern, range));
        }
        Some((count, current))
    }

    /// Take a selection that lies on one visible `row`, as its first column and length without
    /// the trailing blanks.
    pub fn take_row_selection(&self, row: usize) -> Option<(usize, usize)> {
        let mut term = self.shared.grid.lock().unwrap();
        let range = term.selection.as_ref()?.to_range(&term)?;
        let line = Line(row as i32 - term.grid().display_offset() as i32);
        if range.start.line != line || range.end.line != line {
            return None;
        }
        let length = term.selection_to_string()?.chars().count();
        term.selection = None;
        (length > 0).then_some((range.start.column.0, length))
    }

    pub fn copy(&self) -> Option<String> {
        let mut term = self.shared.grid.lock().unwrap();
        let range = term.renderable_content().selection;
        let text = term.selection_to_string();
        if let Some(range) = range {
            term.grid_mut()
                .release_cached_rows(range.start.line.0, range.end.line.0 + 1);
        }
        text
    }
}

fn visible_point<T>(term: &Term<T>, row: usize, col: usize) -> Point {
    let row = row.min(term.screen_lines() - 1) as i32;
    Point::new(
        Line(row - term.grid().display_offset() as i32),
        Column(col.min(term.columns() - 1)),
    )
}
