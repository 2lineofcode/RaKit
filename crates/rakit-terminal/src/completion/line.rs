//! Find the word being completed without evaluating shell syntax.

pub(super) struct Word {
    pub words: Vec<String>,
    /// Completed words, preserving the spelling needed for alias resolution.
    pub raw: String,
    pub fragment: String,
    pub start: usize,
    pub quote: Option<char>,
    pub closed_quote: bool,
    pub redirect: bool,
    pub backticks: Vec<bool>,
}

#[derive(Clone, Copy)]
enum Redirect {
    Path,
    Other,
    Here { strip_tabs: bool },
}

struct Heredoc {
    delimiter: String,
    strip_tabs: bool,
    quoted: bool,
}

impl Heredoc {
    fn body_end(&self, text: &str) -> Option<usize> {
        let mut logical = String::new();
        let mut end = 0;
        for line in text.split_inclusive('\n') {
            end += line.len();
            let line = line.strip_suffix('\n')?;
            if !self.quoted && line.bytes().rev().take_while(|&c| c == b'\\').count() % 2 == 1 {
                logical.push_str(&line[..line.len() - 1]);
                continue;
            }
            logical.push_str(line);
            let delimiter = if self.strip_tabs {
                logical.trim_start_matches('\t')
            } else {
                &logical
            };
            if delimiter == self.delimiter {
                return Some(end);
            }
            logical.clear();
        }
        None
    }
}

#[derive(Default)]
enum Scope {
    #[default]
    Root,
    Command,
    Parameter,
    Arithmetic(usize),
}

#[derive(Default)]
struct Frame {
    scope: Scope,
    words: Vec<String>,
    raw: String,
    fragment: String,
    spelling: String,
    start: Option<usize>,
    quote: Option<char>,
    leading_quote: Option<char>,
    redirect: Option<Redirect>,
    heredocs: Vec<Heredoc>,
    dynamic: bool,
    comment: bool,
}

impl Frame {
    fn finish(&mut self, descriptor: bool) {
        if self.start.take().is_none() {
            return;
        }
        let fragment = std::mem::take(&mut self.fragment);
        let spelling = std::mem::take(&mut self.spelling);
        self.dynamic = false;
        self.leading_quote = None;
        match self.redirect.take() {
            Some(Redirect::Here { strip_tabs }) => self.heredocs.push(Heredoc {
                delimiter: fragment,
                strip_tabs,
                quoted: spelling.contains(['\'', '"', '\\']),
            }),
            None if !descriptor => {
                let keyword = self.words.is_empty()
                    && matches!(
                        spelling.as_str(),
                        "if" | "then" | "elif" | "else" | "while" | "until" | "do" | "!" | "{"
                    );
                if !keyword {
                    self.words.push(fragment);
                    self.raw.push_str(&spelling);
                    self.raw.push(' ');
                }
            }
            _ => {}
        }
    }

    fn placeholder(&mut self, at: usize) {
        self.start.get_or_insert(at);
        self.fragment.push('$');
        self.spelling.push('$');
        self.dynamic = true;
    }

    fn reset_command(&mut self) {
        self.words.clear();
        self.raw.clear();
        self.redirect = None;
    }
}

// shortcut: common shell scopes and redirections only, extend when compound grammar needs completion.
pub(super) fn word(text: &str) -> Option<Word> {
    parse(text, 0)
}

fn parse(text: &str, depth: usize) -> Option<Word> {
    let mut parents = Vec::new();
    let mut frame = Frame::default();
    let mut at = 0;
    while at < text.len() {
        let tail = &text[at..];
        let c = tail.chars().next()?;
        let offset = at;
        at += c.len_utf8();
        if frame.comment && c != '\n' {
            continue;
        }
        frame.comment = false;
        let single = frame.quote == Some('\'');
        if c == '\\' && !single {
            let next = text[at..].chars().next()?;
            at += next.len_utf8();
            if next != '\n' {
                frame.start.get_or_insert(offset);
                frame.spelling.push_str(&text[offset..at]);
                if frame.quote == Some('"') && !matches!(next, '$' | '`' | '"' | '\\') {
                    frame.fragment.push('\\');
                }
                frame.fragment.push(next);
            }
            continue;
        }
        let here = matches!(frame.redirect, Some(Redirect::Here { .. }));
        if !single && !here && c == '`' {
            let double = frame.quote == Some('"');
            let (inner, offsets, close) = backtick_contents(text, at, double);
            if close == text.len() {
                // Each legacy backtick scope adds an escape layer to the replacement.
                if depth == 8 {
                    return None;
                }
                let mut word = parse(&inner, depth + 1)?;
                word.start = offsets[word.start];
                word.backticks.push(double);
                return Some(word);
            }
            frame.placeholder(offset);
            at = close + 1;
            continue;
        }
        let expression = matches!(frame.scope, Scope::Parameter | Scope::Arithmetic(_));
        let expansion = if !single && !here && tail.starts_with("$((") {
            Some((Scope::Arithmetic(0), 3))
        } else if !single && !here && tail.starts_with("${") {
            Some((Scope::Parameter, 2))
        } else if !single
            && !here
            && (tail.starts_with("$(")
                || !expression
                    && frame.quote.is_none()
                    && (tail.starts_with("<(") || tail.starts_with(">(")))
        {
            Some((Scope::Command, 2))
        } else {
            None
        };
        if let Some((scope, len)) = expansion {
            frame.placeholder(offset);
            parents.push(frame);
            frame = Frame {
                scope,
                ..Frame::default()
            };
            at = offset + len;
            continue;
        }
        if let Some(open) = frame.quote {
            frame.spelling.push(c);
            if c == open {
                frame.quote = None;
            } else {
                frame.fragment.push(c);
            }
            continue;
        }
        if matches!(c, '\'' | '"') {
            if frame.start.is_none() {
                frame.start = Some(at);
                frame.leading_quote = Some(c);
            }
            frame.spelling.push(c);
            frame.quote = Some(c);
            continue;
        }
        let close = match &mut frame.scope {
            Scope::Root => false,
            Scope::Command => c == ')',
            Scope::Parameter => c == '}',
            Scope::Arithmetic(nesting) => match c {
                '(' => {
                    *nesting += 1;
                    false
                }
                ')' if *nesting > 0 => {
                    *nesting -= 1;
                    false
                }
                ')' if tail.starts_with("))") => {
                    at += 1;
                    true
                }
                _ => false,
            },
        };
        if close && let Some(parent) = parents.pop() {
            frame = parent;
            continue;
        }
        if expression {
            continue;
        }
        match c {
            '#' if frame.start.is_none() => frame.comment = true,
            '\n' => {
                frame.finish(false);
                for heredoc in frame.heredocs.drain(..) {
                    at += heredoc.body_end(&text[at..])?;
                }
                frame.reset_command();
            }
            ' ' | '\t' => frame.finish(false),
            ';' | '|' | '&' if !tail.starts_with("&>") => {
                frame.finish(false);
                frame.reset_command();
            }
            '(' => {
                frame.finish(false);
                frame.reset_command();
                parents.push(frame);
                frame = Frame {
                    scope: Scope::Command,
                    ..Frame::default()
                };
            }
            ')' => {
                frame.finish(false);
                frame.reset_command();
            }
            '<' | '>' | '&' => {
                let descriptor = c != '&'
                    && !frame.spelling.is_empty()
                    && frame.spelling.bytes().all(|byte| byte.is_ascii_digit());
                frame.finish(descriptor);
                let operator = [
                    "<<<", "<<-", "<<", "&>>", "&>", ">>", "<>", ">|", ">&", "<&", "<", ">",
                ]
                .into_iter()
                .find(|op| tail.starts_with(op))?;
                frame.redirect = Some(match operator {
                    "<<" | "<<-" => Redirect::Here {
                        strip_tabs: operator == "<<-",
                    },
                    "<<<" | ">&" | "<&" => Redirect::Other,
                    _ => Redirect::Path,
                });
                at = offset + operator.len();
            }
            _ => {
                frame.start.get_or_insert(offset);
                frame.fragment.push(c);
                frame.spelling.push(c);
            }
        }
    }
    if frame.comment
        || frame.dynamic
        || matches!(frame.scope, Scope::Arithmetic(_) | Scope::Parameter)
        || matches!(
            frame.redirect,
            Some(Redirect::Here { .. } | Redirect::Other)
        )
    {
        return None;
    }
    let closed_quote = frame.quote.is_none()
        && frame
            .leading_quote
            .is_some_and(|quote| frame.spelling.ends_with(quote));
    let (start, quote) = match frame.leading_quote {
        Some(quote) if closed_quote => (frame.start?, Some(quote)),
        Some(_) if frame.quote.is_none() => (frame.start? - 1, None),
        _ => (frame.start.unwrap_or(text.len()), frame.quote),
    };
    Some(Word {
        words: frame.words,
        raw: frame.raw,
        fragment: frame.fragment,
        start,
        quote,
        closed_quote,
        redirect: matches!(frame.redirect, Some(Redirect::Path)),
        backticks: Vec::new(),
    })
}

fn backtick_contents(text: &str, mut close: usize, double: bool) -> (String, Vec<usize>, usize) {
    let mut inner = String::new();
    let mut offsets = vec![close];
    while let Some(mut c) = text[close..].chars().next() {
        if c == '`' {
            break;
        }
        if c == '\\'
            && let Some(next) = text[close + 1..].chars().next()
        {
            if next == '\n' {
                close += 2;
                if let Some(last) = offsets.last_mut() {
                    *last = close;
                }
                continue;
            }
            if matches!(next, '$' | '\\' | '`') || double && next == '"' {
                close += 1;
                c = next;
            }
        }
        close += c.len_utf8();
        inner.push(c);
        offsets.extend(std::iter::repeat_n(close, c.len_utf8()));
    }
    (inner, offsets, close)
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

#[cfg(test)]
mod tests {
    use super::word;

    #[test]
    fn skips_heredoc_delimiters_and_bodies_in_order() {
        for draft in [
            "cat <<EO",
            "cat <<'EOF'\n$(git che",
            "cat <<A <<-B\nA\n\t$(git che",
            "cat <<A\ncontinued\\\nA\ngit che",
        ] {
            assert!(word(draft).is_none(), "{draft:?}");
        }
        let draft = "cat <<'A' <<-B # comment\nquoted\\\nA\n\\\n\tB\ngit che";
        let token = word(draft).unwrap();
        assert_eq!(token.words, ["git"]);
        assert_eq!(&draft[token.start..], "che");
        let token = word("echo $(cat <<EOF\n)\nEOF\ngit che").unwrap();
        assert_eq!(token.words, ["git"]);
    }

    #[test]
    fn chooses_innermost_command_and_projects_completed_expansions() {
        for draft in [
            r#"echo "$(git che"#,
            "echo `git che",
            "echo <(git che",
            "echo >(git che",
            "echo ${fallback:-$(git che",
            "echo $((1 + $(git che",
        ] {
            let token = word(draft).unwrap();
            assert_eq!(token.words, ["git"], "{draft:?}");
            assert_eq!(&draft[token.start..], "che");
        }
        let token = word(r#"if g 2>/dev/null "$(echo '>')" <(cat x) che"#).unwrap();
        assert_eq!(token.words, ["g", "$", "$"]);
        assert_eq!(token.raw, r#"g "$" $ "#);
        let token = word(r#"echo '$(literal' \$(git che"#).unwrap();
        assert_eq!(token.words, ["git"]); // The unescaped parenthesis starts a group.
        let token = word(r#"echo '$(literal' "\$(literal" che"#).unwrap();
        assert_eq!(token.words, ["echo", "$(literal", "$(literal"]);
        assert!(word("echo $((1 + 2").is_none());
        assert!(word("echo ${fallback:-literal").is_none());
    }

    #[test]
    fn maps_legacy_backtick_offsets_through_escape_layers() {
        let draft = r#"écho "`echo \`git ch"#;
        let token = word(draft).unwrap();
        assert_eq!(token.words, ["git"]);
        assert_eq!(token.backticks, [false, true]);
        assert_eq!(&draft[token.start..], "ch");
    }
}
