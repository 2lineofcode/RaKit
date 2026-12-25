//! Text handed from the file preview and Git Changes to a running CLI agent's input.
//!
//! The prompt formats are adapted from Warp `app/src/terminal/cli_agent.rs`
//! (`build_*_prompt`). Copyright (C) 2020-2026 Denver Technologies, Inc.
//! License: AGPL-3.0.

use rakit_terminal::RemoteTarget;

/// The largest paste, matching `Terminal::paste`.
const LIMIT: usize = 64 * 1024;

/// The machine a path belongs to: this Mac (`None`) or one SSH session.
pub type Host = Option<RemoteTarget>;

/// Whether an agent on `agent` can read the paths of `source`.
pub fn reaches(source: &Host, agent: &Host) -> bool {
    match (source, agent) {
        (None, None) => true,
        (Some(source), Some(agent)) => source.same_connection(agent),
        _ => false,
    }
}

/// A selection: one line with its text, or a range of lines (1-indexed, inclusive).
pub fn selection(path: &str, start: usize, end: usize, text: &str) -> String {
    if start == end {
        format!("{path} L{start}: {text}")
    } else {
        format!("{path} L{start}-L{end}")
    }
}

/// One diff hunk. A staged hunk is only shown by `git diff --cached`.
pub fn hunk(
    path: &str,
    start: u32,
    end: u32,
    added: usize,
    removed: usize,
    staged: bool,
) -> String {
    let diff = if staged {
        "git diff --cached"
    } else {
        "git diff"
    };
    format!("{path} L{start}-L{end} (+{added} -{removed}) -- run `{diff}` to see the full context.")
}

/// Review comments as one prompt, from `(location, body)` pairs.
pub fn review<'a>(comments: impl IntoIterator<Item = (String, &'a str)>) -> String {
    let mut text = String::from(
        "Please address the following code review comments. \
         Run `git diff` (or `git diff HEAD`) to see the full context of any changes, \
         especially for deleted lines.\n",
    );
    for (location, body) in comments {
        text.push_str(&format!("\n- {location}: {}", body.trim_end()));
    }
    text
}

/// A path that survives `frame` unchanged.
pub fn plain_path(path: &str) -> bool {
    !path.is_empty() && !path.chars().any(char::is_control)
}

/// The bytes that insert `text` into an agent's input as one bracketed paste, which never
/// submits it. Control characters, ESC included, are dropped.
pub fn frame(text: &str) -> Result<Vec<u8>, &'static str> {
    let clean: String = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let clean = clean.trim_end_matches('\n');
    if clean.is_empty() {
        return Err("Nothing to send to the agent.");
    }
    let frame = format!("\x1b[200~{clean}\x1b[201~").into_bytes();
    if frame.len() > LIMIT {
        return Err("This text is too large to send to the agent.");
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_match_warp() {
        assert_eq!(selection("/r/a.rs", 3, 3, "let x;"), "/r/a.rs L3: let x;");
        assert_eq!(selection("/r/a.rs", 3, 9, "ignored"), "/r/a.rs L3-L9");
        assert_eq!(
            hunk("/r/a.rs", 10, 20, 3, 2, false),
            "/r/a.rs L10-L20 (+3 -2) -- run `git diff` to see the full context."
        );
        assert!(hunk("/r/a.rs", 1, 1, 1, 0, true).contains("`git diff --cached`"));
        assert!(
            review([("/r/a.rs L1-L2".to_owned(), "rename this ")])
                .ends_with("\n\n- /r/a.rs L1-L2: rename this")
        );
    }

    #[test]
    fn frames_never_carry_escapes_or_submit() {
        let frame = frame("a\x1b[201~\r\nrm -rf\u{9b}\x07\tb\r").unwrap();
        assert_eq!(frame, b"\x1b[200~a[201~\nrm -rf\tb\x1b[201~");
        assert!(super::frame("\x1b\n").is_err());
        assert!(super::frame(&"a".repeat(LIMIT)).is_err());
        assert!(!plain_path("a\nb"));
    }

    #[test]
    fn local_and_ssh_paths_do_not_mix() {
        assert!(reaches(&None, &None));
    }
}
