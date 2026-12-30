use super::{Edit, Range, line_end, line_start, lines::marker_length};

pub(super) fn toggle_mark(text: &str, selection: Range<usize>, marker: &str) -> Edit {
    let Range { start, end } = selection;
    let size = marker.len();
    if text[..start].ends_with(marker) && text[end..].starts_with(marker) {
        return Edit {
            range: start - size..end + size,
            insert: text[start..end].to_owned(),
            select: start - size..end - size,
        };
    }
    Edit {
        range: start..end,
        insert: format!("{marker}{}{marker}", &text[start..end]),
        select: start + size..end + size,
    }
}

/// The editor context menu's Markdown commands.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Bold,
    Italic,
    Strike,
    Code,
    Link,
    Paragraph,
    H1,
    H2,
    H3,
    Bullet,
    Numbered,
    Task,
    Quote,
    Table,
    Rule,
    CodeBlock,
}

pub fn apply(text: &str, selection: Range<usize>, action: Action) -> Edit {
    let Range { start, end } = selection;
    let selected = &text[start..end];
    match action {
        Action::Bold => toggle_mark(text, selection, "**"),
        Action::Italic => toggle_mark(text, selection, "*"),
        Action::Strike => toggle_mark(text, selection, "~~"),
        Action::Code => toggle_mark(text, selection, "`"),
        Action::Link => {
            let url = start + selected.len() + 3;
            Edit {
                insert: format!("[{selected}](https://)"),
                select: url..url + 8,
                range: selection,
            }
        }
        Action::Table | Action::Rule | Action::CodeBlock => {
            let longest = selected
                .split(|c| c != '`')
                .map(str::len)
                .max()
                .unwrap_or(0);
            let fence = "`".repeat((longest + 1).max(3));
            let block = match action {
                Action::Table => "|  |  |\n| --- | --- |\n|  |  |".to_owned(),
                Action::Rule => "---".to_owned(),
                _ => format!("{fence}\n{selected}\n{fence}"),
            };
            let before = if start == 0 || text[..start].ends_with("\n\n") {
                ""
            } else if line_start(text, start) == start {
                "\n"
            } else {
                "\n\n"
            };
            let after = if end >= text.len() {
                "\n\n"
            } else if text[end..].starts_with("\n\n") {
                ""
            } else if line_end(text, end) == end {
                "\n"
            } else {
                "\n\n"
            };
            let cursor = start
                + before.len()
                + match action {
                    Action::CodeBlock => fence.len() + 1,
                    Action::Table => 2,
                    _ => block.len() + after.len(),
                };
            Edit {
                insert: format!("{before}{block}{after}"),
                select: cursor..cursor,
                range: selection,
            }
        }
        _ => {
            let first = line_start(text, start);
            let last = if end > start && line_start(text, end) == end {
                end - 1
            } else {
                end
            };
            let range = first..line_end(text, last);
            let prefix = match action {
                Action::H1 => "# ",
                Action::H2 => "## ",
                Action::H3 => "### ",
                Action::Bullet => "- ",
                Action::Task => "- [ ] ",
                Action::Quote => "> ",
                _ => "",
            };
            let insert = text[range.clone()]
                .split('\n')
                .enumerate()
                .map(|(index, line)| {
                    let body = &line[marker_length(line)..];
                    if action == Action::Numbered {
                        format!("{}. {body}", index + 1)
                    } else {
                        format!("{prefix}{body}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            Edit {
                select: first..first + insert.len(),
                insert,
                range,
            }
        }
    }
}
