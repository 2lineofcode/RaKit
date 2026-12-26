use std::collections::{HashMap, HashSet};

#[derive(Clone)]
struct Word {
    value: String,
    alias: bool,
    assignment: bool,
}

// Presentation parsing only. No substitutions, callbacks or shell evaluation.
// shortcut: shell grammar is partial; extend with fixtures for unsupported alias definitions.
fn segments(text: &str, truncated: bool) -> Option<Vec<Vec<Word>>> {
    let mut result = vec![];
    let mut words = vec![];
    let mut word = String::new();
    let (mut quote, mut escaped, mut started, mut alias) = ('\0', false, false, true);
    let mut assignment_name = true;
    let push = |words: &mut Vec<Word>,
                word: &mut String,
                started: &mut bool,
                alias: &mut bool,
                assignment_name: &mut bool| {
        if *started {
            words.push(Word {
                assignment: *assignment_name && assignment(word),
                value: std::mem::take(word),
                alias: *alias,
            });
        }
        *started = false;
        *alias = true;
        *assignment_name = true;
    };
    for c in text.chars() {
        if escaped {
            if quote == '"' && !matches!(c, '$' | '`' | '\\' | '"' | '\n') {
                word.push('\\');
            }
            if c != '\n' {
                if !word.contains('=') {
                    assignment_name = false;
                }
                word.push(c);
                started = true;
                alias = false;
            }
            escaped = false;
            continue;
        }
        if c == '\\' && quote != '\'' {
            escaped = true;
            continue;
        }
        if quote != '\0' {
            if c == quote {
                quote = '\0';
            } else {
                word.push(c);
            }
            continue;
        }
        match c {
            '\'' | '"' => {
                if !word.contains('=') {
                    assignment_name = false;
                }
                quote = c;
                started = true;
                alias = false;
            }
            ' ' | '\t' | '\r' => push(
                &mut words,
                &mut word,
                &mut started,
                &mut alias,
                &mut assignment_name,
            ),
            '\n' | ';' | '|' | '&' => {
                push(
                    &mut words,
                    &mut word,
                    &mut started,
                    &mut alias,
                    &mut assignment_name,
                );
                result.push(std::mem::take(&mut words));
            }
            '(' | ')' | '<' | '>' | '`' => return None,
            _ => {
                if c == '$' {
                    alias = false;
                }
                started = true;
                word.push(c);
            }
        }
    }
    if quote != '\0' || escaped {
        return truncated.then_some(result);
    }
    push(
        &mut words,
        &mut word,
        &mut started,
        &mut alias,
        &mut assignment_name,
    );
    result.push(words);
    Some(result)
}

fn assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    !name.is_empty()
        && name.bytes().enumerate().all(|(index, c)| {
            c == b'_' || c.is_ascii_alphabetic() || index > 0 && c.is_ascii_digit()
        })
}

pub(super) fn resolve(
    words: &[String],
    raw: Option<&str>,
    aliases: &HashMap<String, String>,
) -> (Vec<String>, bool) {
    let mut overrides_cdpath = false;
    let mut strip_assignments = |tokens: &mut Vec<Word>| {
        let count = tokens.iter().take_while(|word| word.assignment).count();
        overrides_cdpath |= tokens
            .drain(..count)
            .any(|word| word.value.starts_with("CDPATH=") || word.value.starts_with("HOME="));
    };
    let mut tokens = if let Some(raw) = raw {
        let Some(mut parsed) = segments(raw, false) else {
            return (words.to_vec(), false);
        };
        let tokens = parsed.pop().unwrap_or_default();
        if !tokens.iter().map(|word| &word.value).eq(words.iter()) {
            return (words.to_vec(), false);
        }
        tokens
    } else {
        words
            .iter()
            .map(|value| Word {
                value: value.clone(),
                alias: true,
                assignment: assignment(value),
            })
            .collect()
    };
    let mut seen = HashSet::new();
    for _ in 0..5 {
        strip_assignments(&mut tokens);
        let Some(first) = tokens.first().filter(|word| word.alias) else {
            break;
        };
        let Some(value) = aliases
            .get(&first.value)
            .filter(|_| seen.insert(first.value.clone()))
        else {
            break;
        };
        let Some(mut expanded) = segments(value, false) else {
            break;
        };
        let mut last = expanded.pop().unwrap_or_default();
        last.extend(tokens.into_iter().skip(1));
        tokens = last;
        if tokens.len() > 128 || tokens.iter().map(|word| word.value.len()).sum::<usize>() > 16384 {
            return (words.to_vec(), false);
        }
    }
    strip_assignments(&mut tokens);
    (
        tokens.into_iter().map(|word| word.value).collect(),
        overrides_cdpath,
    )
}

/// Whether `fragment` stands where `ssh` expects its destination.
pub(super) fn ssh_target(words: &[String], fragment: &str) -> bool {
    if words.first().and_then(|word| word.rsplit('/').next()) != Some("ssh") {
        return false;
    }
    let (mut options, mut expects_value) = (true, false);
    for word in words.iter().skip(1) {
        if expects_value {
            expects_value = false;
            continue;
        }
        if options && word == "--" {
            options = false;
            continue;
        }
        if options && word.starts_with('-') {
            if let Some((offset, flag)) = word
                .char_indices()
                .skip(1)
                .find(|(_, flag)| "BbcDEeFIiJLlmOoPpQRSWw".contains(*flag))
            {
                expects_value = offset + flag.len_utf8() == word.len();
            }
        } else {
            return false;
        }
    }
    !expects_value && (!options || !fragment.starts_with('-'))
}

#[cfg(test)]
#[path = "tests/aliases.rs"]
mod ported_tests;
