//! Composer lexer and command lookup, ported from RaKit's `inputTokens` and
//! `command_statuses`.

use super::ShellCatalog;
use std::{ops::Range, os::unix::fs::PermissionsExt, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Text,
    Command,
    String,
    Variable,
    Operator,
    Flag,
    Number,
    Comment,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub range: Range<usize>,
    pub kind: TokenKind,
    /// The name to look up, for commands that can be checked.
    pub command: Option<std::string::String>,
}

const PREFIXES: [&str; 7] = [
    "sudo", "command", "builtin", "exec", "env", "noglob", "time",
];
const KEYWORDS: [&str; 8] = ["if", "then", "else", "elif", "while", "until", "do", "!"];
const RESERVED: [&str; 15] = [
    "if", "then", "else", "elif", "while", "until", "do", "done", "for", "select", "case", "esac",
    "fi", "function", "!",
];
const OPERATORS: &str = "|&;()<>";

pub fn tokens(draft: &str) -> Vec<Token> {
    let mut found = Vec::new();
    let mut at = 0;
    let (mut command, mut redirect) = (true, false);
    let next = |at: usize| draft[at..].chars().next();
    while let Some(first) = next(at) {
        let start = at;
        let mut push = |range: Range<usize>, kind, name| {
            found.push(Token {
                range,
                kind,
                command: name,
            });
        };
        if first.is_whitespace() {
            while let Some(c) = next(at).filter(|c| c.is_whitespace()) {
                at += c.len_utf8();
                command |= c == '\n';
            }
            continue;
        }
        if first == '#' {
            at = draft[at..].find('\n').map_or(draft.len(), |end| at + end);
            push(start..at, TokenKind::Comment, None);
            continue;
        }
        if OPERATORS.contains(first) {
            at += 1;
            if next(at) == Some(first) {
                at += 1;
            }
            push(start..at, TokenKind::Operator, None);
            if matches!(first, '<' | '>') {
                redirect = true;
            } else {
                command = first != ')';
                redirect = false;
            }
            continue;
        }
        let mut quote = None;
        while let Some(c) = next(at) {
            if c == '\\' && quote != Some('\'') {
                at += 1;
                at += next(at).map_or(0, char::len_utf8);
                continue;
            }
            if let Some(open) = quote {
                if c == open {
                    quote = None;
                }
            } else if c == '\'' || c == '"' {
                quote = Some(c);
            } else if c.is_whitespace() || OPERATORS.contains(c) {
                break;
            }
            at += c.len_utf8();
        }
        let word = &draft[start..at];
        let name = unescaped(word);
        let mut kind = TokenKind::Text;
        if redirect {
            redirect = false;
        } else if command && assignment(word) {
            kind = TokenKind::Variable;
        } else if command && !word.starts_with('-') {
            command = PREFIXES.contains(&name.as_str()) || KEYWORDS.contains(&name.as_str());
            let checked = !word.contains(['$', '`']) && !RESERVED.contains(&name.as_str());
            push(start..at, TokenKind::Command, checked.then_some(name));
            continue;
        } else if word.starts_with('-') {
            kind = TokenKind::Flag;
        } else if number(word) {
            kind = TokenKind::Number;
        }
        parts(word, start, kind, &mut push);
    }
    found
}

/// `\x` becomes `x`, then quotes are dropped.
fn unescaped(word: &str) -> std::string::String {
    let mut name = std::string::String::new();
    let mut characters = word.chars();
    while let Some(c) = characters.next() {
        let c = if c == '\\' {
            characters.next().unwrap_or(c)
        } else {
            c
        };
        if c != '\'' && c != '"' {
            name.push(c);
        }
    }
    name
}

fn assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn number(word: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    match word.split_once('.') {
        Some((whole, rest)) => digits(whole) && digits(rest),
        None => digits(word),
    }
}

/// Split quoted strings and variables out of an argument.
fn parts(
    word: &str,
    offset: usize,
    kind: TokenKind,
    push: &mut impl FnMut(Range<usize>, TokenKind, Option<std::string::String>),
) {
    let bytes = word.as_bytes();
    let (mut plain, mut at) = (0, 0);
    while at < bytes.len() {
        let part = match bytes[at] {
            quote @ (b'\'' | b'"') => {
                let mut end = at + 1;
                while end < bytes.len() && bytes[end] != quote {
                    end += if quote == b'"' && bytes[end] == b'\\' {
                        2
                    } else {
                        1
                    };
                }
                Some(((end + 1).min(bytes.len()), TokenKind::String))
            }
            b'$' => match bytes.get(at + 1) {
                Some(b'{') => Some((
                    word[at..].find('}').map_or(bytes.len(), |end| at + end + 1),
                    TokenKind::Variable,
                )),
                Some(c) if c.is_ascii_alphabetic() || *c == b'_' => {
                    let end = bytes[at + 1..]
                        .iter()
                        .position(|c| !c.is_ascii_alphanumeric() && *c != b'_')
                        .map_or(bytes.len(), |end| at + 1 + end);
                    Some((end, TokenKind::Variable))
                }
                Some(c) if c.is_ascii_digit() || b"?#!".contains(c) => {
                    Some((at + 2, TokenKind::Variable))
                }
                _ => None,
            },
            _ => None,
        };
        let Some((end, found)) = part else {
            at += 1;
            continue;
        };
        if plain < at {
            push(offset + plain..offset + at, kind, None);
        }
        push(offset + at..offset + end, found, None);
        (plain, at) = (end, end);
    }
    if plain < bytes.len() {
        push(offset + plain..offset + bytes.len(), kind, None);
    }
}

/// Whether the shell can run `name`; `None` when that cannot be told. Reads
/// folders, so call it off the main thread.
pub fn command_status(context: &ShellCatalog, name: &str) -> Option<bool> {
    if name.is_empty() || name.len() > 512 {
        return None;
    }
    if context.commands.iter().any(|known| known == name)
        || context.private_functions.iter().any(|known| known == name)
        || context.aliases.contains_key(name)
    {
        return Some(true);
    }
    let executable = |path: &Path| {
        path.metadata()
            .is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
    };
    let cwd = Path::new(&context.cwd);
    if name.contains('/') {
        let path = match name.strip_prefix("~/") {
            Some(rest) => Path::new(&context.home).join(rest),
            None => cwd.join(name),
        };
        return Some(executable(&path));
    }
    if context
        .paths
        .iter()
        .take(64)
        .any(|folder| executable(&cwd.join(folder).join(name)))
    {
        return Some(true);
    }
    (!context.commands.is_empty() && context.paths.len() <= 64 && !context.cwd.is_empty())
        .then_some(false)
}

/// `command_status` for a shell on another machine: only its catalog is
/// consulted, never this Mac's filesystem.
pub fn remote_command_status(context: &ShellCatalog, name: &str) -> Option<bool> {
    if name.is_empty() || name.len() > 512 {
        return None;
    }
    if context.commands.iter().any(|known| known == name)
        || context.private_functions.iter().any(|known| known == name)
        || context.aliases.contains_key(name)
    {
        return Some(true);
    }
    // The catalog leaves out paths and names such as `[` or `:`.
    let listed = !name.contains('/')
        && name.starts_with(|c: char| c.is_ascii_alphanumeric() || "_.+-".contains(c));
    (listed && !context.truncated && !context.commands.is_empty()).then_some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_commands_are_unknown_only_against_a_complete_catalog() {
        let mut catalog = ShellCatalog {
            commands: vec!["ls".into()],
            cwd: "/".into(),
            ..ShellCatalog::default()
        };
        assert_eq!(remote_command_status(&catalog, "ls"), Some(true));
        assert_eq!(remote_command_status(&catalog, "nope"), Some(false));
        assert_eq!(remote_command_status(&catalog, "/bin/ls"), None);
        assert_eq!(remote_command_status(&catalog, "["), None);
        catalog.truncated = true;
        assert_eq!(remote_command_status(&catalog, "nope"), None);
    }

    #[test]
    fn splits_commands_flags_strings_and_variables() {
        use TokenKind::*;
        let draft = "env A=1 git -C \"a $b\" > out; ls ${HOME}/x 12 # done";
        let found: Vec<_> = tokens(draft)
            .iter()
            .map(|token| (&draft[token.range.clone()], token.kind))
            .collect();
        assert_eq!(
            found,
            [
                ("env", Command),
                ("A=1", Variable),
                ("git", Command),
                ("-C", Flag),
                ("\"a $b\"", String),
                (">", Operator),
                ("out", Text),
                (";", Operator),
                ("ls", Command),
                ("${HOME}", Variable),
                ("/x", Text),
                ("12", Number),
                ("# done", Comment),
            ]
        );
    }
}
