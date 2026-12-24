//! Local Tab completion for the composer: Fig specs, paths, shell names, Git, and Make.

mod aliases;
mod cli_specs;
mod git;
mod line;
mod local;
mod matching;
mod tokens;

pub use tokens::{Token, TokenKind, command_status, tokens};

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

/// Names the interactive shell knows, reported at each prompt.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellCatalog {
    pub cwd: String,
    pub home: String,
    pub cdpath: String,
    pub paths: Vec<String>,
    pub commands: Vec<String>,
    pub private_functions: Vec<String>,
    pub environment_names: Vec<String>,
    pub aliases: HashMap<String, String>,
}

// The match ranges are kept by the ranking code for highlighting, not ported yet.
#[allow(dead_code)]
#[derive(Clone, Debug)]
struct Candidate {
    value: String,
    label: String,
    is_dir: bool,
    kind: String,
    matches: Vec<MatchRange>,
    // Some(true/false): case-sensitive/ASCII-insensitive prefix or exact; None: no prefix match.
    prefix_match: Option<bool>,
    source_order: usize,
}

#[allow(dead_code)]
#[derive(Clone, Debug)]
struct MatchRange {
    start: usize,
    end: usize,
}

pub struct Suggestion {
    /// Text that replaces `Completions::range`, already quoted for the shell.
    pub insert: String,
    pub value: String,
    /// The provider's description, such as a subcommand's help.
    pub detail: String,
    pub is_dir: bool,
    pub kind: String,
    /// Byte ranges of `value` matched by the typed word.
    pub matches: Vec<std::ops::Range<usize>>,
    /// The typed word starts this candidate: `true` with the same case.
    pub prefix: Option<bool>,
}

pub struct Completions {
    pub range: std::ops::Range<usize>,
    pub items: Vec<Suggestion>,
}

fn text(input: &str, max: usize) -> Result<(), String> {
    if input.len() > max || input.chars().any(char::is_control) {
        Err("Invalid terminal path or completion input.".into())
    } else {
        Ok(())
    }
}

fn resolve(context: &ShellCatalog, cwd: &str, input: &str) -> Result<PathBuf, String> {
    text(cwd, 8192)?;
    text(input, 8192)?;
    if !Path::new(cwd).is_absolute() {
        return Err("Working directory is unavailable.".into());
    }
    let path = if input == "~" {
        PathBuf::from(&context.home)
    } else if let Some(rest) = input.strip_prefix("~/") {
        PathBuf::from(&context.home).join(rest)
    } else {
        PathBuf::from(input)
    };
    Ok(if path.is_absolute() {
        path
    } else {
        Path::new(cwd).join(path)
    })
}

fn variables(names: &[String], fragment: &str) -> Vec<Candidate> {
    let mut candidates: Vec<_> = names
        .iter()
        .map(|name| Candidate {
            value: format!("${name}"),
            label: String::new(),
            is_dir: false,
            kind: "variable".into(),
            matches: Vec::new(),
            prefix_match: None,
            source_order: 0,
        })
        .filter(|candidate| matching::candidate_rank(candidate, fragment).0 < 4)
        .collect();
    candidates.sort_by_cached_key(matching::display_order);
    candidates.dedup_by(|left, right| left.value == right.value);
    matching::rank_menu(&mut candidates, fragment);
    candidates
}

fn candidates(
    context: &ShellCatalog,
    words: &[String],
    raw: &str,
    fragment: &str,
    redirect: bool,
    stopped: &AtomicBool,
) -> Result<(usize, Vec<Candidate>), String> {
    text(fragment, 4096)?;
    if fragment.starts_with('$') && !fragment.contains('/') {
        return Ok((0, variables(&context.environment_names, fragment)));
    }
    if redirect {
        return Ok((0, local::complete(context, fragment, false, false)?));
    }
    let (words, overrides_cdpath) = aliases::resolve(words, Some(raw), &context.aliases);
    let mut plan = cli_specs::query(&words, fragment, false)?;
    let mut git_aliases = Vec::new();
    if let Some(start) = plan.as_ref().and_then(|plan| plan.git_start) {
        let git_words = &words[start..];
        let root = cli_specs::git_position(git_words) == Some(git_words.len());
        if git::aliases::needed(git_words) && (!root || !fragment.starts_with('-')) {
            let aliases = git::aliases::local(&context.cwd, stopped).unwrap_or_default();
            if root {
                git_aliases = git::aliases::candidates(&aliases, fragment);
            } else {
                let resolved = git::aliases::resolve(git_words, &aliases);
                let expanded = [words[..start].to_vec(), resolved].concat();
                plan = cli_specs::query(&expanded, fragment, false)?;
            }
        }
    }
    let command = words.is_empty();
    let directories = words.first().and_then(|word| word.rsplit('/').next()) == Some("cd");
    let prefix = plan.as_ref().map_or(0, |plan| plan.short_prefix);
    let value = &fragment[prefix..];
    let source = |command, directories, cdpath| {
        if cdpath && !overrides_cdpath && local::cdpath_eligible(value) {
            local::complete_cdpath(context, value)
        } else {
            local::complete(context, value, command, directories)
        }
    };
    let Some(mut plan) = plan.filter(|_| !command) else {
        return Ok((prefix, source(command, directories, false)?));
    };
    plan.candidates.extend(git_aliases);
    if let Some(make) = &plan.makefile {
        let makefile = cli_specs::make::local(&context.cwd, make);
        plan.candidates
            .extend(cli_specs::make::targets(&makefile, fragment));
    }
    if let Some(scope) = plan.refs {
        let references = git::refs::references(&context.cwd, value, scope, stopped);
        plan.candidates
            .extend(references.unwrap_or_default().into_iter().map(|mut entry| {
                if entry.kind == "tag" && plan.tag_labels {
                    entry.label = "tag".into();
                }
                entry
            }));
        if plan.range_starts {
            git::refs::range_starts(&mut plan.candidates, value);
        }
    }
    if plan.files || plan.directories || plan.commands {
        match source(plan.commands, !plan.files && plan.directories, plan.cdpath) {
            Ok(entries) => plan.candidates.extend(entries),
            // A branch slash need not identify a filesystem directory.
            Err(_) if plan.refs.is_some() => {}
            Err(error) => return Err(error),
        }
    }
    plan.candidates.sort_by_cached_key(|candidate| {
        (
            plan.makefile.is_some() && candidate.kind == "option",
            plan.range_starts && !candidate.value.ends_with(".."),
            match candidate.kind.as_str() {
                "command" => 0,
                "subcommand" | "git_alias" => 2,
                "option" => 3,
                _ => 1,
            },
            candidate.source_order,
        )
    });
    let mut seen = HashSet::new();
    plan.candidates
        .retain(|candidate| seen.insert(candidate.value.clone()));
    matching::rank_menu(&mut plan.candidates, value);
    Ok((prefix, plan.candidates))
}

/// Candidates for the word that ends at byte `cursor`. Runs Git and reads folders,
/// so call it off the main thread.
pub fn complete(
    draft: &str,
    cursor: usize,
    context: &ShellCatalog,
    stopped: &AtomicBool,
) -> Result<Completions, String> {
    let Some(word) = draft
        .get(..cursor)
        .filter(|_| cursor <= 65536)
        .and_then(line::word)
    else {
        return Ok(Completions {
            range: cursor..cursor,
            items: Vec::new(),
        });
    };
    let (prefix, found) = candidates(
        context,
        &word.words,
        &draft[word.segment..cursor],
        &word.fragment,
        word.redirect,
        stopped,
    )?;
    let items = found
        .into_iter()
        .take(200)
        .map(|candidate| {
            let value = format!("{}{}", &word.fragment[..prefix], candidate.value);
            let mut insert = line::quote(&value, word.quote, candidate.kind == "variable");
            if !candidate.is_dir && !value.ends_with(['=', '/']) && !value.ends_with("..") {
                if let Some(quote) = word.quote {
                    insert.push(quote);
                }
                insert.push(' ');
            }
            Suggestion {
                insert,
                matches: matching::highlight(&candidate, &word.fragment[prefix..]),
                prefix: candidate.prefix_match,
                value: candidate.value,
                detail: candidate.label,
                is_dir: candidate.is_dir,
                kind: candidate.kind,
            }
        })
        .collect();
    Ok(Completions {
        range: word.start..cursor,
        items,
    })
}
