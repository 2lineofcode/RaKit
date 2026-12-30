use super::{Edit, Range, line_end, line_start};

pub(super) fn marker_length(line: &str) -> usize {
    let indent = line.len() - line.trim_start().len();
    let rest = &line[indent..];
    let after = |length: usize| {
        let tail = &rest[length..];
        indent + length + tail.len() - tail.trim_start().len()
    };
    if rest.starts_with('#') {
        let hashes = rest.len() - rest.trim_start_matches('#').len();
        if hashes <= 6 && rest[hashes..].starts_with([' ', '\t']) {
            return after(hashes);
        }
    } else if rest.starts_with('>') {
        return after(1);
    } else if rest.starts_with(['-', '+', '*']) && rest[1..].starts_with([' ', '\t']) {
        let length = after(1);
        let tail = &line[length..];
        let task = ["[ ] ", "[x] ", "[X] "]
            .iter()
            .any(|mark| tail.starts_with(mark));
        return length + if task { 4 } else { 0 };
    } else {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0
            && rest[digits..].starts_with(['.', ')'])
            && rest[digits + 1..].starts_with([' ', '\t'])
        {
            return after(digits + 1);
        }
    }
    0
}

/// Enter continues a list or quote; on an empty item it ends it.
pub fn newline(text: &str, selection: Range<usize>) -> Edit {
    let start = line_start(text, selection.start);
    let line = &text[start..line_end(text, selection.start)];
    let indent = line.len() - line.trim_start().len();
    let length = marker_length(line);
    let marker = &line[..length.max(indent)];
    let continues = length > 0 && !marker.trim_start().starts_with('#');
    if continues && line[length..].trim().is_empty() && selection.is_empty() {
        return Edit {
            range: start..start + line.len(),
            insert: String::new(),
            select: start..start,
        };
    }
    let mut prefix = if selection.start - start >= length && continues {
        marker.replace("[x]", "[ ]").replace("[X]", "[ ]")
    } else {
        line[..indent.min(selection.start - start)].to_owned()
    };
    let trimmed = prefix.trim_start();
    let digits = trimmed.len()
        - trimmed
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .len();
    if digits > 0 {
        let at = prefix.len() - trimmed.len();
        if let Ok(number) = prefix[at..at + digits].parse::<u64>() {
            prefix.replace_range(at..at + digits, &number.saturating_add(1).to_string());
        }
    }
    let insert = format!("\n{prefix}");
    let cursor = selection.start + insert.len();
    Edit {
        range: selection,
        insert,
        select: cursor..cursor,
    }
}

/// Backspace right after a list or quote marker removes the whole marker.
pub fn delete_markup(text: &str, selection: Range<usize>) -> Option<Edit> {
    if !selection.is_empty() {
        return None;
    }
    let start = line_start(text, selection.start);
    let line = &text[start..line_end(text, selection.start)];
    let length = marker_length(line);
    let indent = line.len() - line.trim_start().len();
    if length == 0 || selection.start - start != length || line[indent..].starts_with('#') {
        return None;
    }
    Some(Edit {
        range: start + indent..start + length,
        insert: String::new(),
        select: start + indent..start + indent,
    })
}

/// Number the ordered items that follow `at` after a new item was inserted.
pub fn renumber(text: &str, at: usize) -> Option<Edit> {
    let item = |line: &str| {
        let indent = line.len() - line.trim_start().len();
        let digits = line[indent..].len()
            - line[indent..]
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .len();
        let number: u64 = line.get(indent..indent + digits)?.parse().ok()?;
        line[indent + digits..]
            .starts_with(['.', ')'])
            .then_some((indent, digits, number))
    };
    let current = item(&text[line_start(text, at)..line_end(text, at)])?;
    let start = line_end(text, at) + 1;
    let mut end = start;
    let mut expected = current.2;
    let mut lines = Vec::new();
    for line in text.get(start..)?.split('\n') {
        let Some((indent, digits, number)) = item(line) else {
            break;
        };
        if indent != current.0 {
            break;
        }
        expected = expected.saturating_add(1);
        if number == expected {
            break;
        }
        lines.push(format!(
            "{}{expected}{}",
            &line[..indent],
            &line[indent + digits..]
        ));
        end += line.len() + 1;
    }
    (!lines.is_empty()).then(|| Edit {
        range: start..end - 1,
        insert: lines.join("\n"),
        select: at..at,
    })
}

/// Option+Up/Down moves the selected lines; with Shift it copies them.
pub fn move_lines(text: &str, selection: Range<usize>, down: bool, copy: bool) -> Option<Edit> {
    let start = line_start(text, selection.start);
    let end = line_end(text, selection.end);
    let block = &text[start..end];
    if copy {
        let shift = if down { block.len() + 1 } else { 0 };
        return Some(Edit {
            range: start..end,
            insert: format!("{block}\n{block}"),
            select: selection.start + shift..selection.end + shift,
        });
    }
    if down {
        if end == text.len() {
            return None;
        }
        let next = line_end(text, end + 1);
        let other = &text[end + 1..next];
        let shift = other.len() + 1;
        Some(Edit {
            range: start..next,
            insert: format!("{other}\n{block}"),
            select: selection.start + shift..selection.end + shift,
        })
    } else {
        if start == 0 {
            return None;
        }
        let previous = line_start(text, start - 1);
        let other = &text[previous..start - 1];
        let shift = other.len() + 1;
        Some(Edit {
            range: previous..end,
            insert: format!("{block}\n{other}"),
            select: selection.start - shift..selection.end - shift,
        })
    }
}

/// Shift+Command+K.
pub fn delete_lines(text: &str, selection: Range<usize>) -> Edit {
    let start = line_start(text, selection.start);
    let end = line_end(text, selection.end);
    let range = if end < text.len() {
        start..end + 1
    } else {
        start.saturating_sub(1)..end
    };
    let cursor = range.start;
    Edit {
        range,
        insert: String::new(),
        select: cursor..cursor,
    }
}

/// Command+Return opens a line below without splitting this one.
pub fn blank_line(text: &str, at: usize) -> Edit {
    let start = line_start(text, at);
    let end = line_end(text, at);
    let line = &text[start..end];
    let indent = &line[..line.len() - line.trim_start().len()];
    let insert = format!("\n{indent}");
    let cursor = end + insert.len();
    Edit {
        range: end..end,
        insert,
        select: cursor..cursor,
    }
}

/// Tab and Shift+Tab indent the selected lines by two spaces.
pub fn indent(text: &str, selection: Range<usize>, outdent: bool) -> Edit {
    let start = line_start(text, selection.start);
    let end = line_end(text, selection.end);
    let mut first = 0isize;
    let mut total = 0isize;
    let lines: Vec<String> = text[start..end]
        .split('\n')
        .enumerate()
        .map(|(index, line)| {
            let changed = if outdent {
                let spaces = line.len() - line.trim_start_matches(' ').len();
                line[spaces.min(2)..].to_owned()
            } else {
                format!("  {line}")
            };
            let delta = changed.len() as isize - line.len() as isize;
            if index == 0 {
                first = delta;
            }
            total += delta;
            changed
        })
        .collect();
    let shift = |at: usize, delta: isize| at.saturating_add_signed(delta).max(start);
    let from = shift(selection.start, first);
    let to = if selection.is_empty() {
        from
    } else {
        shift(selection.end, total)
    };
    Edit {
        range: start..end,
        insert: lines.join("\n"),
        select: from..to,
    }
}
