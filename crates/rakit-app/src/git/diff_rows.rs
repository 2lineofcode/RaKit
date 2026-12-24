//! Aligns unified hunks into old and new columns, ported from RaKit's `diffRows`.

use std::ops::Range;

#[derive(Debug, PartialEq)]
pub struct Cell {
    pub line: u32,
    pub text: String,
    pub changed: bool,
    /// The words that differ from the paired line.
    pub words: Vec<Range<usize>>,
}

#[derive(Debug, PartialEq)]
pub enum Row {
    Hunk(String),
    Lines(Option<Cell>, Option<Cell>),
}

/// Runs of letters, of spaces, or single other characters.
fn words(text: &str) -> Vec<Range<usize>> {
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            1
        } else if c.is_whitespace() {
            2
        } else {
            0
        }
    };
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut last = 0;
    for (at, c) in text.char_indices() {
        let kind = class(c);
        match found.last_mut() {
            Some(range) if kind != 0 && kind == last => range.end = at + c.len_utf8(),
            _ => found.push(at..at + c.len_utf8()),
        }
        last = kind;
    }
    found
}

/// Mark the words outside the longest common run of both lines.
fn mark_words(old: &mut Cell, new: &mut Cell, budget: &mut usize) {
    if old.text == new.text || old.text.len() + new.text.len() > 8192 {
        return;
    }
    let (before, after) = (words(&old.text), words(&new.text));
    let stride = after.len() + 1;
    let size = (before.len() + 1) * stride;
    if size > 65_536 || size > *budget {
        return;
    }
    *budget -= size;
    let same = |i: usize, j: usize| old.text[before[i].clone()] == new.text[after[j].clone()];
    let mut matches = vec![0u16; size];
    for i in (0..before.len()).rev() {
        for j in (0..after.len()).rev() {
            let at = i * stride + j;
            matches[at] = if same(i, j) {
                1 + matches[at + stride + 1]
            } else {
                matches[at + 1].max(matches[at + stride])
            };
        }
    }
    let (mut i, mut j, mut shared) = (0, 0, false);
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    while i < before.len() || j < after.len() {
        if i < before.len() && j < after.len() && same(i, j) {
            shared |= !old.text[before[i].clone()].trim().is_empty();
            (i, j) = (i + 1, j + 1);
        } else if j >= after.len()
            || i < before.len() && matches[(i + 1) * stride + j] >= matches[i * stride + j + 1]
        {
            removed.push(before[i].clone());
            i += 1;
        } else {
            added.push(after[j].clone());
            j += 1;
        }
    }
    // Lines with nothing in common are replaced as a whole.
    if shared {
        old.words = removed;
        new.words = added;
    }
}

/// The counts of `@@ -a,b +c,d @@`.
fn hunk(line: &str) -> Option<(u32, u32, u32, u32)> {
    let ranges = line.strip_prefix("@@ -")?;
    let (old, rest) = ranges.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let range = |text: &str| match text.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    };
    let ((old, old_count), (new, new_count)) = (range(old)?, range(new)?);
    Some((old, old_count, new, new_count))
}

/// `None` when the text is not a well formed, bounded unified diff.
pub fn rows(text: &str) -> Option<Vec<Row>> {
    if text.len() > 256 * 1024 || text.contains('\0') {
        return None;
    }
    let mut rows = Vec::new();
    let (mut removed, mut added): (Vec<Cell>, Vec<Cell>) = Default::default();
    let (mut old, mut new, mut old_left, mut new_left) = (0, 0, 0, 0);
    let mut inside = false;
    let mut budget = 1_000_000;
    let flush = |rows: &mut Vec<Row>,
                 removed: &mut Vec<Cell>,
                 added: &mut Vec<Cell>,
                 budget: &mut usize| {
        if removed.len() == added.len() {
            for (old, new) in removed.iter_mut().zip(added.iter_mut()) {
                mark_words(old, new, budget);
            }
        }
        let count = removed.len().max(added.len());
        let (mut left, mut right) = (removed.drain(..), added.drain(..));
        rows.extend((0..count).map(|_| Row::Lines(left.next(), right.next())));
    };
    let cell = |line: u32, text: &str, changed: bool| Cell {
        line,
        text: text.replace('\t', "    "),
        changed,
        words: Vec::new(),
    };
    for line in text.split('\n') {
        if let Some((from, from_count, to, to_count)) = hunk(line) {
            if old_left != 0 || new_left != 0 {
                return None;
            }
            flush(&mut rows, &mut removed, &mut added, &mut budget);
            inside = true;
            (old, old_left, new, new_left) = (from, from_count, to, to_count);
            rows.push(Row::Hunk(line.to_owned()));
        } else if inside && line.starts_with('-') && old_left > 0 {
            removed.push(cell(old, &line[1..], true));
            (old, old_left) = (old + 1, old_left - 1);
        } else if inside && line.starts_with('+') && new_left > 0 {
            added.push(cell(new, &line[1..], true));
            (new, new_left) = (new + 1, new_left - 1);
        } else if inside && line.starts_with(' ') && old_left > 0 && new_left > 0 {
            flush(&mut rows, &mut removed, &mut added, &mut budget);
            rows.push(Row::Lines(
                Some(cell(old, &line[1..], false)),
                Some(cell(new, &line[1..], false)),
            ));
            (old, old_left) = (old + 1, old_left - 1);
            (new, new_left) = (new + 1, new_left - 1);
        } else if line == "\\ No newline at end of file" {
            flush(&mut rows, &mut removed, &mut added, &mut budget);
            rows.push(Row::Hunk(line.to_owned()));
        } else if inside && !line.is_empty() {
            return None;
        }
        if rows.len() + removed.len() + added.len() > 4000 {
            return None;
        }
    }
    flush(&mut rows, &mut removed, &mut added, &mut budget);
    (inside && old_left == 0 && new_left == 0).then_some(rows)
}

#[cfg(test)]
mod tests {
    use super::{Row, rows};

    #[test]
    fn pairs_a_replaced_line_and_marks_the_word() {
        let found = rows("diff\n@@ -1,2 +1,2 @@\n a\n-let x = 1;\n+let y = 1;\n").unwrap();
        let Row::Lines(Some(old), Some(new)) = &found[2] else {
            panic!("expected a pair");
        };
        assert_eq!((old.line, new.line), (2, 2));
        assert_eq!(&old.text[old.words[0].clone()], "x");
        assert_eq!(&new.text[new.words[0].clone()], "y");
        assert!(rows("plain file\n").is_none());
    }
}
