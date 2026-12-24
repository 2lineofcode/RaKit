//! Find the word being completed. A bounded lexer, not a shell interpreter.

pub(super) struct Word {
    /// Words of the current command before the one being completed.
    pub words: Vec<String>,
    /// Unquoted text of the word at the cursor.
    pub fragment: String,
    /// Byte offset the replacement starts at, after an opening quote.
    pub start: usize,
    /// Byte offset the current command starts at.
    pub segment: usize,
    pub quote: Option<char>,
    pub redirect: bool,
}

/// `None` inside comments and substitutions, where nothing should be offered.
pub(super) fn word(text: &str) -> Option<Word> {
    let mut words: Vec<String> = Vec::new();
    let mut fragment = String::new();
    let (mut start, mut segment, mut quote) = (None, 0, None);
    let (mut escaped, mut redirect, mut comment) = (false, false, false);
    for (at, c) in text.char_indices() {
        if comment {
            if c == '\n' {
                comment = false;
                words.clear();
                segment = at + 1;
            }
            continue;
        }
        if escaped {
            fragment.push(c);
            escaped = false;
            continue;
        }
        if let Some(open) = quote {
            if c == open {
                quote = None;
            } else if c == '\\' && open == '"' {
                escaped = true;
            } else {
                fragment.push(c);
            }
            continue;
        }
        match c {
            '\\' => {
                start.get_or_insert(at);
                escaped = true;
            }
            '\'' | '"' => {
                // A replacement starts inside a leading quote, or keeps text before it.
                if start.is_none() {
                    start = Some(at + 1);
                }
                quote = Some(c);
            }
            '`' => return None,
            ' ' | '\t' | '\n' | ';' | '|' | '&' | '(' | ')' | '<' | '>' => {
                if start.take().is_some() {
                    let word = std::mem::take(&mut fragment);
                    if !redirect {
                        words.push(word);
                    }
                    redirect = false;
                }
                if matches!(c, '<' | '>') {
                    redirect = true;
                } else if !matches!(c, ' ' | '\t') {
                    words.clear();
                    segment = at + c.len_utf8();
                    redirect = false;
                }
            }
            '#' if start.is_none() => comment = true,
            _ => {
                start.get_or_insert(at);
                fragment.push(c);
            }
        }
    }
    (!comment && !escaped).then(|| Word {
        words,
        start: start.unwrap_or(text.len()),
        fragment,
        segment,
        quote,
        redirect,
    })
}

/// Escape a candidate for the quoting the user already typed.
pub(super) fn quote(value: &str, quote: Option<char>, variable: bool) -> String {
    let mut output = String::with_capacity(value.len());
    for (index, c) in value.chars().enumerate() {
        let escape = match quote {
            Some('\'') => {
                if c == '\'' {
                    output.push_str("'\\''");
                    continue;
                }
                false
            }
            Some(_) => matches!(c, '"' | '\\' | '`') || (c == '$' && !variable),
            None => {
                " \t\\'\"`$&|;<>()[]{}*?!".contains(c) && !(variable && c == '$')
                    || (index == 0 && c == '#')
            }
        };
        if escape {
            output.push('\\');
        }
        output.push(c);
    }
    output
}
