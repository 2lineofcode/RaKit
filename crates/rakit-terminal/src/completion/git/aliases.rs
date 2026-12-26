use super::{CommandAlias, directory, run};
use crate::completion::{
    Candidate, {cli_specs, matching},
};
use std::{collections::HashSet, sync::atomic::AtomicBool};

fn entry(key: &str, definition: &str) -> Option<CommandAlias> {
    let key = key.strip_prefix("alias.")?;
    let (name, case_sensitive) = key
        .strip_suffix(".command")
        .map_or((key, false), |name| (name, true));
    if name.is_empty()
        || name.len() > 256
        || definition.len() > 4096
        || name.chars().chain(definition.chars()).any(char::is_control)
    {
        return None;
    }
    Some(CommandAlias {
        name: name.into(),
        definition: definition.into(),
        case_sensitive,
    })
}

pub(in crate::completion) fn decode(text: &str, delimiter: char) -> Vec<CommandAlias> {
    let mut aliases = vec![];
    let mut size = 0;
    let complete = text.rfind(delimiter).map_or("", |end| &text[..=end]);
    for record in complete.split_terminator(delimiter) {
        let Some((key, value)) = record.split_once(if delimiter == '\0' { '\n' } else { '\x1f' })
        else {
            continue;
        };
        if let Some(alias) = entry(key, value) {
            size += key.len() + value.len() + 2;
            if aliases.len() == 80 || size > 8192 {
                break;
            }
            aliases.push(alias);
        }
    }
    aliases
}

pub(in crate::completion) fn local(
    cwd: &str,
    stopped: &AtomicBool,
) -> Result<Vec<CommandAlias>, String> {
    directory(cwd)?;
    let output = run(
        cwd,
        &["config", "--null", "--get-regexp", "^alias\\."],
        stopped,
    )?;
    Ok(decode(&output, '\0'))
}

pub(in crate::completion) fn needed(words: &[String]) -> bool {
    cli_specs::git_position(words).is_some_and(|position| {
        words
            .get(position)
            .is_none_or(|word| !cli_specs::git_builtin(word))
    })
}

pub(in crate::completion) fn candidates(aliases: &[CommandAlias], prefix: &str) -> Vec<Candidate> {
    let mut seen = HashSet::new();
    let mut candidates: Vec<_> = aliases
        .iter()
        .rev()
        .filter(|alias| {
            !cli_specs::git_builtin(&alias.name)
                && matching::matches(&alias.name, prefix)
                && seen.insert(alias.name.clone())
        })
        .map(|alias| Candidate {
            value: alias.name.clone(),
            label: alias.definition.clone(),
            kind: "git_alias".into(),
            is_dir: false,
            prefix_match: None,
            source_order: 0,
            matches: vec![],
        })
        .collect();
    candidates.sort_by_cached_key(matching::display_order);
    matching::rank_menu(&mut candidates, prefix);
    candidates
}

// Git aliases split quoted argv, rather than interpret shell operators or expansions.
pub(super) fn split(definition: &str) -> Option<Vec<String>> {
    let (mut quote, mut escaped, mut started) = ('\0', false, true);
    let mut words = vec![];
    let mut word = String::new();
    for c in definition.chars() {
        if escaped {
            word.push(c);
            escaped = false;
            started = true;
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
        } else if c == '\'' || c == '"' {
            quote = c;
            started = true;
        } else if c.is_ascii_whitespace() {
            if started {
                words.push(std::mem::take(&mut word));
                started = false;
            }
        } else {
            word.push(c);
            started = true;
        }
    }
    if escaped || quote != '\0' {
        return None;
    }
    if started {
        words.push(word);
    }
    Some(words)
}

pub(in crate::completion) fn resolve(words: &[String], aliases: &[CommandAlias]) -> Vec<String> {
    let mut output = words.to_vec();
    let mut seen = HashSet::new();
    for _ in 0..5 {
        let Some(position) = cli_specs::git_position(&output) else {
            break;
        };
        let Some(name) = output.get(position) else {
            break;
        };
        if cli_specs::git_builtin(name) {
            break;
        }
        let Some((index, alias)) = aliases.iter().enumerate().rev().find(|(_, alias)| {
            if alias.case_sensitive {
                alias.name == *name
            } else {
                alias.name.eq_ignore_ascii_case(name)
            }
        }) else {
            break;
        };
        if !seen.insert(index) || alias.definition.starts_with('!') {
            return words.to_vec();
        }
        let Some(mut replacement) = split(&alias.definition) else {
            return words.to_vec();
        };
        if replacement.first().is_none_or(String::is_empty) {
            return words.to_vec();
        }
        replacement.extend_from_slice(&output[position + 1..]);
        output.truncate(position);
        output.extend(replacement);
        if output.len() > 128 || output.iter().map(String::len).sum::<usize>() > 16384 {
            return words.to_vec();
        }
    }
    output
}
