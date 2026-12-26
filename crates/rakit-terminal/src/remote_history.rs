//! Shell history files, read into memory only.
//! Parser ported from RaKit `src-tauri/src/terminal/history/import.rs`.

/// How much of the end of the file is fetched.
pub(crate) const TAIL_BYTES: usize = 200_000;

#[derive(Clone, Copy)]
pub(crate) enum Format {
    Zsh,
    Bash,
}

pub(crate) fn read_local(path: &std::path::Path) -> std::io::Result<Vec<String>> {
    use std::{
        fs::OpenOptions,
        io::{ErrorKind, Read, Seek, SeekFrom},
        os::unix::fs::{MetadataExt, OpenOptionsExt},
    };

    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.uid() != unsafe { libc::geteuid() } {
        return Err(ErrorKind::PermissionDenied.into());
    }
    // shortcut: bound imports to the same recent tail as SSH; add paging for older commands.
    let start = metadata.len().saturating_sub(TAIL_BYTES as u64);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(TAIL_BYTES as u64).read_to_end(&mut bytes)?;
    Ok(parse_tail(bytes, Format::Zsh, start != 0))
}

pub(crate) fn parse_tail(mut bytes: Vec<u8>, format: Format, trimmed: bool) -> Vec<String> {
    if trimmed {
        let Some(end) = bytes
            .split_inclusive(|b| *b == b'\n')
            .scan(0, |size, line| {
                *size += line.len();
                Some((*size, line))
            })
            .find(|(_, line)| {
                let line = line.strip_suffix(b"\n").unwrap_or(line);
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                matches!(format, Format::Bash) || !line.ends_with(b"\\")
            })
            .map(|(size, _)| size)
        else {
            return vec![];
        };
        bytes.drain(..end);
    }
    parse(&bytes, format)
}

fn parse(bytes: &[u8], format: Format) -> Vec<String> {
    let decoded;
    let bytes = match format {
        Format::Bash => bytes,
        Format::Zsh => {
            decoded = unmetafy(bytes);
            &decoded
        }
    };
    let contents = String::from_utf8_lossy(bytes);
    let mut commands = vec![];
    let mut current = String::new();
    for line in contents.lines() {
        match format {
            Format::Bash if line.starts_with('#') || line.is_empty() => continue,
            Format::Bash => current.push_str(line),
            Format::Zsh => {
                current.push_str(if current.is_empty() {
                    strip_prefix(line)
                } else {
                    line
                });
                if line.ends_with('\\') {
                    current.pop();
                    current.push('\n');
                    continue;
                }
            }
        }
        if !current.trim().is_empty()
            && current.len() <= 8192
            && !current
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            commands.push(std::mem::take(&mut current));
        } else {
            current.clear();
        }
    }
    // Keep chronology and the newest occurrence without repeatedly scanning the entire file.
    let mut seen = std::collections::HashSet::new();
    commands.reverse();
    commands.retain(|command| seen.insert(command.clone()));
    commands.reverse();
    commands
}

fn strip_prefix(line: &str) -> &str {
    let Some((header, command)) = line
        .strip_prefix(": ")
        .and_then(|line| line.split_once(';'))
    else {
        return line;
    };
    let Some((time, duration)) = header.split_once(':') else {
        return line;
    };
    if !time.is_empty()
        && !duration.is_empty()
        && time
            .bytes()
            .chain(duration.bytes())
            .all(|b| b.is_ascii_digit())
    {
        command
    } else {
        line
    }
}

fn unmetafy(bytes: &[u8]) -> Vec<u8> {
    let Some((&last, rest)) = bytes.split_last() else {
        return vec![];
    };
    let mut next = last;
    let mut decoded = Vec::with_capacity(bytes.len());
    for &byte in rest.iter().rev() {
        if byte == 0x83 {
            next ^= 32;
        } else {
            decoded.push(next);
            next = byte;
        }
    }
    decoded.push(next);
    decoded.reverse();
    decoded
}

#[cfg(test)]
mod tests {
    use super::*;

    // Cases from RaKit `src-tauri/src/terminal/history/tests.rs`.
    #[test]
    fn plain_extended_unicode_and_multiline_history_is_bounded_and_deduplicated() {
        let bytes = "ls\n: 123:0;ssh user@example.test\n: 124:1;echo 日本\nls\nprintf \\\nignored continuation\n: broken;bad\ninvalid\0text\n";
        assert_eq!(
            parse(bytes.as_bytes(), Format::Zsh),
            [
                "ssh user@example.test",
                "echo 日本",
                "ls",
                "printf \nignored continuation",
                ": broken;bad"
            ]
        );
    }

    #[test]
    fn import_matches_multiline_prefix_timestamp_and_unicode_rules() {
        assert_eq!(parse(b"printf \xc3\x83\xa3\n", Format::Zsh), ["printf Ã"]);
        let mut zsh = b": 42:0;printf first\\\n: 77:1;literal continuation\n: bad;ordinary command\ntrailing\\\n".to_vec();
        zsh.extend_from_slice("echo 日😀\n".as_bytes());
        assert_eq!(
            parse(&zsh, Format::Zsh),
            [
                "printf first\n: 77:1;literal continuation",
                ": bad;ordinary command",
                "trailing\necho 日😀"
            ]
        );
        assert!(parse(b"dangling\\\n", Format::Zsh).is_empty());
        assert_eq!(
            parse(
                b"#1700000000\n# shell comment\nprintf one\\\nprintf two\n\n",
                Format::Bash
            ),
            ["printf one\\", "printf two"]
        );
    }

    #[test]
    fn trimmed_tails_discard_the_partial_command() {
        assert_eq!(
            parse_tail(
                b"partial\\\r\ncontinued\\\r\nend partial\r\n: 42:0;kept fixture\n".to_vec(),
                Format::Zsh,
                true
            ),
            ["kept fixture"]
        );
        assert_eq!(
            parse_tail(
                b"partial\n#1700000000\nkept bash\n".to_vec(),
                Format::Bash,
                true
            ),
            ["kept bash"]
        );
    }
}
