//! Aligns unified hunks into old and new columns, ported from RaKit's `diffRows`.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    pub line: u32,
    pub text: String,
    pub changed: bool,
    /// The words that differ from the paired line.
    pub words: Vec<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    Hunk(String),
    Lines(Option<Cell>, Option<Cell>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ChangeKind {
    Edit,
    Insert,
    Delete,
}

pub fn blocks(rows: &[Row]) -> Vec<(Range<usize>, ChangeKind)> {
    let mut blocks: Vec<(Range<usize>, ChangeKind)> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let kind = match row {
            Row::Lines(Some(old), Some(_)) if old.changed => ChangeKind::Edit,
            Row::Lines(None, Some(_)) => ChangeKind::Insert,
            Row::Lines(Some(_), None) => ChangeKind::Delete,
            _ => continue,
        };
        if let Some((range, previous)) = blocks.last_mut()
            && *previous == kind
            && range.end == index
        {
            range.end += 1;
        } else {
            blocks.push((index..index + 1, kind));
        }
    }
    blocks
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

/// The lines a hunk covers and how many it adds and removes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hunk {
    pub old_start: u32,
    pub new_start: u32,
    /// Lines of the changed side.
    pub lines: u32,
    pub added: usize,
    pub removed: usize,
}

impl Hunk {
    pub fn start(&self) -> u32 {
        self.new_start.max(1)
    }

    /// Inclusive; a hunk with no lines left names the line before it.
    pub fn end(&self) -> u32 {
        (self.new_start + self.lines.saturating_sub(1)).max(1)
    }
}

/// Each hunk header's row index with what it covers.
pub fn hunks(rows: &[Row]) -> Vec<(usize, Hunk)> {
    let mut found: Vec<(usize, Hunk)> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        match row {
            Row::Hunk(text) => {
                if let Some((old_start, _, new_start, lines)) = hunk(text) {
                    let hunk = Hunk {
                        old_start,
                        new_start,
                        lines,
                        added: 0,
                        removed: 0,
                    };
                    found.push((index, hunk));
                }
            }
            Row::Lines(old, new) => {
                if let Some((_, hunk)) = found.last_mut() {
                    hunk.removed += usize::from(old.as_ref().is_some_and(|cell| cell.changed));
                    hunk.added += usize::from(new.as_ref().is_some_and(|cell| cell.changed));
                }
            }
        }
    }
    found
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
        let (mut left, mut right) = (removed.drain(..), added.drain(..));
        while left.len() > 0 && right.len() > 0 {
            // Look ahead only on the longer side so an insertion need not steal an edit.
            let (long, short, is_new) = if right.len() > left.len() {
                (&mut right, &left, true)
            } else {
                (&mut left, &right, false)
            };
            if long.len() > short.len() {
                let target = short.as_slice()[0].text.trim_start();
                let mut best = (0, 0);
                for (skip, candidate) in long
                    .as_slice()
                    .iter()
                    .take((long.len() - short.len() + 1).min(16))
                    .enumerate()
                {
                    let code = candidate.text.trim_start();
                    let score = code
                        .bytes()
                        .zip(target.bytes())
                        .take(96)
                        .take_while(|(a, b)| a == b)
                        .count();
                    if score > best.0 && score >= 3 {
                        best = (score, skip);
                    }
                }
                for cell in long.take(best.1) {
                    rows.push(if is_new {
                        Row::Lines(None, Some(cell))
                    } else {
                        Row::Lines(Some(cell), None)
                    });
                }
            }
            let mut old = left.next().unwrap();
            let mut new = right.next().unwrap();
            mark_words(&mut old, &mut new, budget);
            rows.push(Row::Lines(Some(old), Some(new)));
        }
        rows.extend(left.map(|cell| Row::Lines(Some(cell), None)));
        rows.extend(right.map(|cell| Row::Lines(None, Some(cell))));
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
    use super::{Row, hunks, rows};

    #[test]
    fn connectors_stop_at_context_and_change_of_kind() {
        use super::ChangeKind::*;
        let diff = rows("@@ -1,4 +1,6 @@\n-a\n+b\n+c\n+d\n e\n+f\n g\n-h").unwrap();
        assert_eq!(
            super::blocks(&diff),
            vec![(1..2, Edit), (2..4, Insert), (5..6, Insert), (7..8, Delete)]
        );
    }

    #[test]
    fn counts_each_hunk_on_its_own() {
        let found = rows("@@ -1,2 +1,3 @@\n a\n-b\n+c\n+d\n@@ -9 +9,0 @@\n-x\n").unwrap();
        let found = hunks(&found);
        let first = found[0].1;
        assert_eq!(
            (first.start(), first.end(), first.added, first.removed),
            (1, 3, 2, 1)
        );
        let second = found[1].1;
        assert_eq!(
            (second.start(), second.end(), second.added, second.removed),
            (9, 9, 0, 1)
        );
    }

    #[test]
    fn separates_insertions_and_deletions_from_adjacent_edits() {
        for (patch, inserted) in [
            (
                "@@ -1 +1,2 @@\n-let name = old;\n+let depth = 1;\n+let name = new;",
                true,
            ),
            (
                "@@ -1,2 +1 @@\n-let depth = 1;\n-let name = old;\n+let name = new;",
                false,
            ),
        ] {
            let found = rows(patch).unwrap();
            let Row::Lines(left, right) = &found[1] else {
                panic!()
            };
            assert_eq!((left.is_none(), right.is_none()), (inserted, !inserted));
            let Row::Lines(Some(old), Some(new)) = &found[2] else {
                panic!()
            };
            assert_eq!(&old.text[old.words[0].clone()], "old");
            assert_eq!(&new.text[new.words[0].clone()], "new");
        }
    }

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
