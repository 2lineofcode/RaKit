pub(in crate::completion) mod make;
mod model;
use super::matching::{display_order, matches as completion_matches, rank_menu};
use crate::completion::{Candidate, git::RefScope};
use flate2::read::GzDecoder;
use model::{Arg, OptionSpec, Spec};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, OnceLock},
};

static INDEX: OnceLock<Result<HashMap<String, [usize; 2]>, String>> = OnceLock::new();
static CACHE: OnceLock<Mutex<HashMap<String, Arc<Spec>>>> = OnceLock::new();
const ERROR: &str = "Unable to load bundled CLI completion metadata.";
fn catalog() -> Result<&'static HashMap<String, [usize; 2]>, String> {
    INDEX
        .get_or_init(|| {
            serde_json::from_slice(include_bytes!("../../../../../vendor/cli-specs/index.json"))
                .map_err(|_| ERROR.into())
        })
        .as_ref()
        .map_err(Clone::clone)
}
fn load(name: &str) -> Result<Option<Arc<Spec>>, String> {
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(spec) = cache.lock().map_err(|_| ERROR)?.get(name) {
        return Ok(Some(spec.clone()));
    }
    let Some([offset, length]) = catalog()?.get(name) else {
        return Ok(None);
    };
    let end = offset.checked_add(*length).ok_or(ERROR)?;
    let bytes = include_bytes!("../../../../../vendor/cli-specs/specs.bin")
        .get(*offset..end)
        .ok_or(ERROR)?;
    let mut spec: Spec = serde_json::from_reader(GzDecoder::new(bytes)).map_err(|_| ERROR)?;
    if name == "make"
        && let Some(jobs) = spec
            .options
            .iter_mut()
            .find(|option| option.names.iter().any(|name| name == "-j"))
    {
        // GNU Make accepts one optional job count; subsequent words are targets.
        jobs.names.push("--jobs".into());
        jobs.args.truncate(1);
        if let Some(count) = jobs.args.first_mut() {
            count.optional = true;
        }
    }
    let spec = Arc::new(spec);
    cache
        .lock()
        .map_err(|_| ERROR)?
        .insert(name.into(), spec.clone());
    Ok(Some(spec))
}
/// Stop at the first unknown subcommand. Never search positional arguments for typos.
pub(super) fn subcommand_candidates(command: &str) -> Option<(usize, &str, Vec<String>)> {
    let mut words = command.split_ascii_whitespace();
    let root = load(words.next()?).ok()??;
    let mut node = root.as_ref();
    let mut available: Vec<_> = node.options.iter().collect();
    while let Some(word) = words.next() {
        if node.subcommands.is_empty() || word == "--" {
            return None;
        }
        if word.starts_with('-') {
            let (flag, attached) = word
                .split_once('=')
                .map_or((word, false), |(flag, _)| (flag, true));
            let flag = option(&available, flag)?;
            for arg in flag.args.iter().skip(usize::from(attached)) {
                if arg.optional || arg.variadic {
                    return None;
                }
                words.next()?;
            }
            continue;
        }
        if let Some(child) = node
            .subcommands
            .iter()
            .find(|child| child.names.iter().any(|name| name == word))
        {
            node = child;
            available.extend(node.options.iter());
            continue;
        }
        let start = word.as_ptr() as usize - command.as_ptr() as usize;
        let names = node
            .subcommands
            .iter()
            .flat_map(|child| child.names.iter().cloned())
            .collect();
        return Some((start, word, names));
    }
    None
}

pub(in crate::completion) fn git_position(words: &[String]) -> Option<usize> {
    if words.first().and_then(|word| word.rsplit('/').next()) != Some("git") {
        return None;
    }
    for (index, word) in words.iter().enumerate().skip(1) {
        if !word.starts_with('-') {
            return Some(index);
        }
        // shortcut: routing/config overrides need a validated repository context before lookup.
        if !matches!(
            word.as_str(),
            "-p" | "-P"
                | "--no-pager"
                | "--paginate"
                | "--no-optional-locks"
                | "--literal-pathspecs"
        ) {
            return None;
        }
    }
    Some(words.len())
}
pub(in crate::completion) fn git_builtin(name: &str) -> bool {
    load("git").ok().flatten().is_some_and(|spec| {
        spec.subcommands
            .iter()
            .any(|command| command.names.iter().any(|value| value == name))
    })
}
#[derive(Default)]
pub(in crate::completion) struct Plan {
    pub candidates: Vec<Candidate>,
    pub files: bool,
    pub directories: bool,
    pub cdpath: bool,
    pub commands: bool,
    pub makefile: Option<make::Source>,
    pub refs: Option<RefScope>,
    pub range_starts: bool,
    pub tag_labels: bool,
    pub git_start: Option<usize>,
    pub short_prefix: usize,
}
fn branch_argument(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !name.contains("new branch")
        && (name.contains("branch")
            || name.contains("commit")
            || matches!(
                name.as_str(),
                "base" | "new base" | "newbase" | "start point" | "since" | "until" | "upstream"
            ))
}
fn argument(args: &[Arg], index: usize) -> Option<&Arg> {
    args.get(index)
        .or_else(|| args.last().filter(|arg| arg.variadic))
}
fn option<'a>(available: &[&'a OptionSpec], name: &str) -> Option<&'a OptionSpec> {
    available
        .iter()
        .rev()
        .copied()
        .find(|option| option.names.iter().any(|alias| alias == name))
}

fn attached_short_argument<'a>(
    available: &[&'a OptionSpec],
    word: &str,
) -> Option<(usize, &'a Arg)> {
    if !word.starts_with('-') || word.starts_with("--") || option(available, word).is_some() {
        return None;
    }
    for (offset, flag) in word.char_indices().skip(1) {
        let option = option(available, &format!("-{flag}"))?;
        if let Some(arg) = option.args.first() {
            let end = offset + flag.len_utf8();
            return (end < word.len()).then_some((end, arg));
        }
    }
    None
}

fn accepts_separate_option_value(
    executable: &str,
    option: &OptionSpec,
    at: usize,
    word: &str,
) -> bool {
    if executable == "make" && at == 0 {
        if option.names.iter().any(|name| name == "-j") {
            return !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
        }
        if option.names.iter().any(|name| name == "-l") {
            return word
                .as_bytes()
                .first()
                .is_some_and(|byte| byte.is_ascii_digit() || *byte == b'.');
        }
    }
    !option.args[at].optional || !word.starts_with('-')
}

fn argument_plan(arg: &Arg, prefix: &str) -> Plan {
    let name = arg.name.to_ascii_lowercase();
    let directories = arg.templates.iter().any(|value| value == "folders")
        || name.contains("directory")
        || name == "dir"
        || name == "folder";
    let files = arg.templates.iter().any(|value| value == "filepaths")
        || (!directories && (name.contains("file") || name.contains("path")));
    let mut plan = Plan {
        candidates: arg
            .suggestions
            .iter()
            .flat_map(|item| {
                item.names
                    .iter()
                    .filter(|name| completion_matches(name, prefix))
                    .map(|name| Candidate {
                        matches: vec![],
                        prefix_match: None,
                        source_order: 0,
                        value: name.clone(),
                        label: item.description.clone(),
                        is_dir: false,
                        kind: "argument".into(),
                    })
            })
            .collect(),
        files,
        directories,
        commands: arg.command,
        ..Plan::default()
    };
    rank_menu(&mut plan.candidates, prefix);
    plan
}
pub(in crate::completion) fn query(
    words: &[String],
    prefix: &str,
    option_value: bool,
) -> Result<Option<Plan>, String> {
    if words.len() > 128
        || words.iter().map(String::len).sum::<usize>() > 16384
        || words.iter().any(|word| word.chars().any(char::is_control))
    {
        return Err("CLI completion context is too large or invalid.".into());
    }
    let Some(executable) = words.first().and_then(|word| word.rsplit('/').next()) else {
        return Ok(None);
    };
    let Some(root) = load(executable)? else {
        return Ok(None);
    };
    let git = git_position(words).is_some();
    let mut node = root.as_ref();
    let mut available: Vec<_> = node.options.iter().collect();
    let mut pending: Option<(&OptionSpec, usize)> = None;
    let mut makefile = (executable == "make").then(make::Source::default);
    let env = executable == "env";
    let mut position = usize::from(env);
    let mut options = true;
    let mut inspect_nested_context = true;
    let uses_owned_context = |inspect: bool, used: &HashSet<String>| {
        inspect
            && !(env
                && ["-i", "-u", "-P", "-S"]
                    .iter()
                    .any(|flag| used.contains(*flag)))
    };
    let mut used = HashSet::new();
    for (index, word) in words.iter().enumerate().skip(1) {
        if let Some((option, at)) = pending.take()
            && accepts_separate_option_value(executable, option, at, word)
        {
            if at == 0 {
                make::record(&mut makefile, &option.names, word);
            }
            if at + 1 < option.args.len() {
                pending = Some((option, at + 1));
            }
            continue;
        }
        if options && word == "--" {
            options = false;
            continue;
        }
        if options && word.starts_with('-') {
            let option_name = word.split('=').next().unwrap_or(word);
            if let Some(option) = option(&available, option_name) {
                used.extend(option.names.iter().cloned());
                let at = usize::from(word.contains('='));
                if at == 1 {
                    let value_start =
                        option_name.len() + usize::from(option_name.starts_with("--"));
                    make::record(&mut makefile, &option.names, &word[value_start..]);
                }
                if at < option.args.len() {
                    pending = Some((option, at));
                }
            } else if !word.starts_with("--") {
                for (offset, character) in word.char_indices().skip(1) {
                    let name = format!("-{character}");
                    if let Some(option) = option(&available, &name) {
                        used.extend(option.names.iter().cloned());
                        if !option.args.is_empty() {
                            let end = offset + character.len_utf8();
                            let at = usize::from(end < word.len());
                            if at == 1 {
                                make::record(&mut makefile, &option.names, &word[end..]);
                            }
                            if at < option.args.len() {
                                pending = Some((option, at));
                            }
                            break;
                        }
                    } else {
                        inspect_nested_context = false;
                    }
                }
            } else {
                inspect_nested_context = false;
            }
            continue;
        }
        if let Some((name, _)) = word.split_once('=').filter(|_| env) {
            inspect_nested_context &= !matches!(name, "HOME" | "PATH" | "PWD" | "CDPATH")
                && !name.starts_with("GIT_")
                && !name.starts_with("MAKE");
            options = false;
            continue;
        }
        if executable == "command" && used.contains("-v") {
            continue;
        }
        if let Some(subcommand) = node
            .subcommands
            .iter()
            .find(|spec| spec.names.contains(word))
        {
            node = subcommand;
            available.extend(node.options.iter());
            position = 0;
            continue;
        }
        if argument(&node.args, position).is_some_and(|arg| arg.command) {
            let plan = query(&words[index..], prefix, option_value)?;
            // Only the original shell context is owned. Wrapper overrides may change it.
            if !uses_owned_context(inspect_nested_context, &used) {
                return Ok(Some(
                    plan.map(|plan| Plan {
                        candidates: plan.candidates,
                        short_prefix: plan.short_prefix,
                        ..Plan::default()
                    })
                    .unwrap_or_default(),
                ));
            }
            return Ok(plan.map(|mut plan| {
                plan.git_start = plan.git_start.map(|offset| offset + index);
                plan
            }));
        }
        position += 1;
    }
    let refs = |arg: &Arg, value: &str| {
        if !git || value.starts_with('-') || !branch_argument(&arg.name) {
            return None;
        }
        Some(
            if node.names.iter().any(|name| name == "switch")
                && !used.contains("--detach")
                && !used.contains("-d")
                && !used.contains("--create")
                && !used.contains("--force-create")
                && !arg.name.eq_ignore_ascii_case("start point")
            {
                RefScope::LocalBranches
            } else {
                RefScope::Revisions
            },
        )
    };
    if let Some((option, at)) = pending.filter(|(option, at)| {
        option_value || accepts_separate_option_value(executable, option, *at, prefix)
    }) {
        let arg = &option.args[at];
        let mut plan = argument_plan(arg, prefix);
        plan.git_start = git.then_some(0);
        plan.refs = refs(arg, prefix);
        plan.tag_labels = node
            .names
            .iter()
            .any(|name| matches!(name.as_str(), "checkout" | "log"));
        return Ok(Some(plan));
    }
    if option_value {
        return Ok(Some(Plan {
            git_start: git.then_some(0),
            ..Plan::default()
        }));
    }
    if options && let Some((end, arg)) = attached_short_argument(&available, prefix) {
        let value = &prefix[end..];
        let mut plan = argument_plan(arg, value);
        plan.git_start = git.then_some(0);
        plan.refs = refs(arg, value);
        plan.short_prefix = end;
        return Ok(Some(plan));
    }
    let mut plan = argument(&node.args, position)
        .map(|arg| argument_plan(arg, prefix))
        .unwrap_or_default();
    plan.git_start = git.then_some(0);
    if !uses_owned_context(inspect_nested_context, &used) || env && prefix.contains('=') {
        plan.commands = false;
    }
    plan.directories |= executable == "cd";
    plan.cdpath = executable == "cd" && position == 0 && (!options || !prefix.starts_with('-'));
    if options {
        plan.refs = argument(&node.args, position).and_then(|arg| refs(arg, prefix));
        if git && !prefix.starts_with('-') && node.names.iter().any(|name| name == "show") {
            plan.refs = Some(RefScope::Revisions);
        }
    }
    plan.tag_labels = node
        .names
        .iter()
        .any(|name| matches!(name.as_str(), "checkout" | "log"));
    plan.range_starts = plan.refs.is_some() && node.names.iter().any(|name| name == "diff");
    if git && !options {
        plan.files = true;
    }
    if !prefix.starts_with('-') {
        for spec in &node.subcommands {
            for name in &spec.names {
                if completion_matches(name, prefix) {
                    plan.candidates.push(Candidate {
                        matches: vec![],
                        prefix_match: None,
                        source_order: 0,
                        value: name.clone(),
                        label: spec.description.clone(),
                        is_dir: false,
                        kind: "subcommand".into(),
                    });
                }
            }
        }
    }
    if inspect_nested_context && (!options || !prefix.starts_with('-')) {
        plan.makefile = makefile;
    }
    let suggest_flags =
        prefix.starts_with('-') || node.subcommands.is_empty() && (prefix.is_empty() || git);
    if options && suggest_flags {
        for option in available {
            if !option.repeatable && option.names.iter().any(|name| used.contains(name)) {
                continue;
            }
            for name in &option.names {
                if completion_matches(name, prefix) {
                    plan.candidates.push(Candidate {
                        matches: vec![],
                        prefix_match: None,
                        source_order: 0,
                        value: name.clone(),
                        label: option.description.clone(),
                        is_dir: false,
                        kind: "option".into(),
                    });
                }
            }
        }
    }
    let mut seen = HashSet::new();
    plan.candidates
        .retain(|candidate| seen.insert(candidate.value.clone()));
    // Keep argument choices in catalog order and alphabetize named commands and flags.
    plan.candidates
        .sort_by_cached_key(|candidate| match candidate.kind.as_str() {
            "subcommand" => (1, display_order(candidate)),
            "option" => (2, display_order(candidate)),
            _ => (0, Default::default()),
        });
    rank_menu(&mut plan.candidates, prefix);
    Ok(Some(plan))
}

#[cfg(test)]
#[path = "../tests/cli_specs.rs"]
mod ported_tests;
