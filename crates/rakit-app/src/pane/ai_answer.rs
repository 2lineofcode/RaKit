//! Splits an AI answer into prose and code, and shell code into single steps,
//! so each command can be copied or put into the composer on its own.

use gpui::{HighlightStyle, rgb};
use rakit_core::theme::Theme;
use std::ops::Range;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Part {
    Text(String),
    Code { language: String, code: String },
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// A `#` comment, shown as the caption of what follows.
    Note(String),
    Command(String),
}

/// Control characters have no place in something that reaches the prompt.
pub(super) fn parts(answer: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut lines = answer.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        let mark = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'));
        let length = mark.map_or(0, |mark| trimmed.chars().take_while(|c| *c == mark).count());
        let Some(mark) = mark.filter(|_| length >= 3) else {
            text.push_str(line);
            text.push('\n');
            continue;
        };
        if !text.trim().is_empty() {
            parts.push(Part::Text(text.trim().to_owned()));
        }
        text.clear();
        let indent = line.len() - trimmed.len();
        let language = trimmed[length..].trim().to_ascii_lowercase();
        let mut code = Vec::new();
        for line in lines.by_ref() {
            let end = line.trim();
            if end.len() >= length && end.chars().all(|c| c == mark) {
                break;
            }
            let strip = line.len() - line.trim_start_matches(' ').len();
            code.push(line[strip.min(indent)..].replace(|c: char| c.is_control() && c != '\t', ""));
        }
        parts.push(Part::Code {
            language,
            code: code.join("\n").trim_end().to_owned(),
        });
    }
    if !text.trim().is_empty() {
        parts.push(Part::Text(text.trim().to_owned()));
    }
    parts
}

/// The steps of a shell block. `None` when its lines do not stand alone, so the
/// block has to stay whole.
pub(super) fn steps(language: &str, code: &str) -> Option<Vec<Step>> {
    if !matches!(language, "" | "sh" | "bash" | "zsh" | "shell") {
        return None;
    }
    let compound = |line: &str| {
        let first = line.split_whitespace().next().unwrap_or_default();
        matches!(
            first,
            "if" | "for" | "while" | "until" | "case" | "function" | "{" | "("
        ) || line.contains("<<")
            || line.ends_with('{')
            || line.matches('\'').count() % 2 == 1
            || line.matches('"').count() % 2 == 1
    };
    let mut steps = Vec::new();
    let mut pending = String::new();
    for line in code.lines() {
        let line = line.trim_end();
        if pending.is_empty() {
            let start = line.trim_start();
            if start.is_empty() {
                continue;
            }
            if let Some(note) = start.strip_prefix('#') {
                steps.push(Step::Note(note.trim().to_owned()));
                continue;
            }
        }
        if !pending.is_empty() {
            pending.push('\n');
        }
        pending.push_str(line);
        if ["\\", "|", "&&"].iter().any(|end| line.ends_with(end)) {
            continue;
        }
        let command = std::mem::take(&mut pending);
        if compound(command.trim()) {
            return None;
        }
        steps.push(Step::Command(command));
    }
    pending.is_empty().then_some(steps)
}

/// A light coloring: program names, options, strings and comments.
pub(super) fn highlights(code: &str, theme: Theme) -> Vec<(Range<usize>, HighlightStyle)> {
    let style = |color: u32| HighlightStyle {
        color: Some(rgb(color).into()),
        ..Default::default()
    };
    let mut found = Vec::new();
    let mut program = true;
    let mut chars = code.char_indices().peekable();
    while let Some(&(start, c)) = chars.peek() {
        if c.is_whitespace() {
            program |= c == '\n';
            chars.next();
        } else if c == '#' {
            let mut end = start;
            while let Some((at, c)) = chars.next_if(|(_, c)| *c != '\n') {
                end = at + c.len_utf8();
            }
            found.push((start..end, style(theme.muted)));
        } else if matches!(c, '\'' | '"') {
            chars.next();
            let mut end = start + 1;
            for (at, next) in chars.by_ref() {
                end = at + next.len_utf8();
                if next == c {
                    break;
                }
            }
            found.push((start..end, style(theme.success)));
            program = false;
        } else if matches!(c, '|' | '&' | ';') {
            chars.next();
            program = true;
        } else {
            let mut end = start;
            while let Some((at, c)) =
                chars.next_if(|(_, c)| !c.is_whitespace() && !matches!(c, '|' | '&' | ';'))
            {
                end = at + c.len_utf8();
            }
            if program {
                found.push((start..end, style(theme.accent)));
                program = false;
            } else if c == '-' {
                found.push((start..end, style(theme.warning)));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{Part, Step, parts, steps};

    #[test]
    fn splits_prose_from_fenced_code() {
        let answer = "Use:\n\n```bash\ndf -h\n```\nDone.";
        assert_eq!(
            parts(answer),
            [
                Part::Text("Use:".into()),
                Part::Code {
                    language: "bash".into(),
                    code: "df -h".into()
                },
                Part::Text("Done.".into()),
            ]
        );
    }

    #[test]
    fn splits_commands_but_keeps_compound_blocks_whole() {
        assert_eq!(
            steps("sh", "# Disk\ndf -h\n\ndu -sh * |\n  sort -hr"),
            Some(vec![
                Step::Note("Disk".into()),
                Step::Command("df -h".into()),
                Step::Command("du -sh * |\n  sort -hr".into()),
            ])
        );
        assert_eq!(steps("sh", "for f in *; do\n echo $f\ndone"), None);
        assert_eq!(steps("sh", "cat <<EOF\nrm x\nEOF"), None);
        assert_eq!(steps("sh", "echo 'a\nrm x'"), None);
        assert_eq!(steps("rust", "fn main() {}"), None);
    }
}
