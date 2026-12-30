use super::{AtomicBool, Document, TEXT_LIMIT, UNREADABLE, exec};
use crate::git::conflict_text::{Block, Region};
use std::sync::Arc;

/// `git merge-file` over the three versions, with markers of `size` characters.
pub(super) fn merge_file(
    texts: [&str; 3],
    size: usize,
    base_section: bool,
    stop: &AtomicBool,
) -> Result<String, String> {
    let directory = tempfile::tempdir().map_err(|_| UNREADABLE)?;
    let [base, ours, theirs] = texts;
    for (name, text) in [("base", base), ("ours", ours), ("theirs", theirs)] {
        std::fs::write(directory.path().join(name), text).map_err(|_| UNREADABLE)?;
    }
    let cwd = directory.path().to_str().ok_or(UNREADABLE)?;
    let mut command = crate::git::command(cwd);
    let size = format!("--marker-size={size}");
    command.args(["merge-file", "-p", &size]);
    if base_section {
        command.arg("--diff3");
    }
    command.args(["-L", "ours", "-L", "base", "-L", "theirs"]);
    command.args(["ours", "base", "theirs"]);
    // The exit status counts the conflicts, up to 127.
    match exec(command, 4 * TEXT_LIMIT, stop)? {
        (Some(0..=127), output) => String::from_utf8(output).map_err(|_| UNREADABLE.into()),
        _ => Err(UNREADABLE.into()),
    }
}

/// Longer than any run of marker characters the versions hold themselves.
fn marker_size(texts: [&str; 3]) -> usize {
    let longest = texts
        .iter()
        .flat_map(|text| text.split('\n'))
        .filter_map(|line| {
            let mark = line.chars().next().filter(|c| "<=>|".contains(*c))?;
            Some(line.chars().take_while(|c| *c == mark).count())
        })
        .max()
        .unwrap_or(0);
    (longest + 1).max(16)
}

/// The result of merging the versions, every conflict marked in Git's usual way.
pub(super) fn rebuild(texts: [&str; 3], stop: &AtomicBool) -> Result<Document, String> {
    let size = marker_size(texts);
    let merged = merge_file(texts, size, true, stop)?;
    let eol = if texts[1].contains("\r\n") || texts[2].contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let opens = |line: &str, mark: &str| {
        line.strip_prefix(&mark.repeat(size))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\r', '\n']))
    };
    let mut text = String::new();
    let mut regions = Vec::new();
    // The section being read: current, base, incoming.
    let mut block: Option<(usize, [String; 3])> = None;
    let mut lines = merged.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        match &mut block {
            None if opens(line, "<") => block = Some((0, Default::default())),
            None => text.push_str(line),
            Some((section, _)) if opens(line, "|") => *section = 1,
            Some((section, _)) if opens(line, "=") => *section = 2,
            Some((section, parts)) if !opens(line, ">") => parts[*section].push_str(line),
            Some(_) => {
                let (_, mut parts) = block.take().ok_or(UNREADABLE)?;
                // merge-file ends a side that lacks its newline; undo that.
                if lines.peek().is_none() {
                    for (part, source) in parts.iter_mut().zip([texts[1], texts[0], texts[2]]) {
                        if !source.ends_with('\n') && !part.is_empty() {
                            part.pop();
                            if part.ends_with('\r') {
                                part.pop();
                            }
                        }
                    }
                }
                let [ours, base, theirs] = parts;
                let section = |body: &str| {
                    if body.is_empty() || body.ends_with('\n') {
                        body.to_owned()
                    } else {
                        format!("{body}{eol}")
                    }
                };
                let marked = format!(
                    "<<<<<<< Current{eol}{}||||||| Base{eol}{}======={eol}{}>>>>>>> Incoming{eol}",
                    section(&ours),
                    section(&base),
                    section(&theirs),
                );
                let start = text.len();
                text.push_str(&marked);
                regions.push(Region {
                    range: start..text.len(),
                    block: Arc::new(Block {
                        text: marked,
                        ours,
                        base: Some(base),
                        theirs,
                    }),
                    detached: false,
                });
            }
        }
    }
    if block.is_some() {
        return Err(UNREADABLE.into());
    }
    Ok(Document::new(text, regions))
}

/// Marker lines without their labels, to compare two ways of writing one merge.
pub(super) fn unlabeled(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            ["<<<<<<<", "|||||||", ">>>>>>>"]
                .into_iter()
                .find(|mark| {
                    line.strip_prefix(mark)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
                })
                .unwrap_or(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
}
