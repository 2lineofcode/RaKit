//! Tab completion for the composer: Fig specs, shell names, and local providers.

mod aliases;
mod cli_specs;
pub use cli_specs::make::project_tasks;
mod git;
mod hints;
mod line;
mod local;
mod matching;
mod ssh;
mod tokens;

pub use hints::{command_hints, valid_ai_hint};
pub use ssh::{SavedHost, ssh_import};
pub use tokens::{Token, TokenKind, command_status, remote_command_status, tokens};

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
    /// `commands` was cut short, so a missing name may still exist.
    pub truncated: bool,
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

fn catalog_commands(context: &ShellCatalog, fragment: &str) -> Vec<Candidate> {
    let private_functions = if fragment.starts_with('_') {
        context.private_functions.as_slice()
    } else {
        &[]
    };
    let mut seen = HashSet::new();
    context
        .commands
        .iter()
        .chain(private_functions)
        .filter(|name| matching::matches(name, fragment) && seen.insert(name.as_str()))
        .map(|name| Candidate {
            value: name.clone(),
            label: name.clone(),
            is_dir: false,
            kind: "command".into(),
            matches: Vec::new(),
            prefix_match: None,
            source_order: 0,
        })
        .collect()
}

fn candidates(
    context: &ShellCatalog,
    words: &[String],
    raw: &str,
    fragment: &str,
    redirect: bool,
    source: CompletionSource<'_>,
) -> Result<(usize, Vec<Candidate>), String> {
    text(fragment, 4096)?;
    if fragment.starts_with('$') && !fragment.contains('/') {
        return Ok((0, variables(&context.environment_names, fragment)));
    }
    if redirect {
        let items = source.files(context, fragment, false, false, false)?;
        return Ok((0, items));
    }
    let (words, overrides_cdpath) = aliases::resolve(words, Some(raw), &context.aliases);
    // Hosts are this Mac's, so a remote shell is not offered them.
    if let CompletionSource::Local(_, hosts) = source
        && aliases::ssh_target(&words, fragment)
    {
        return Ok((0, ssh::complete(&context.home, fragment, hosts())));
    }
    // Over SSH the server's own `~/.ssh/config` names the hosts.
    if let CompletionSource::Remote(Some((target, stopped))) = source
        && aliases::ssh_target(&words, fragment)
    {
        let config = target.completion_ssh_config(stopped).unwrap_or_default();
        return Ok((0, ssh::complete_config(&config, fragment)));
    }
    let mut plan = cli_specs::query(&words, fragment, false)?;
    let mut git_aliases = Vec::new();
    if !matches!(source, CompletionSource::Remote(None))
        && let Some(start) = plan.as_ref().and_then(|plan| plan.git_start)
    {
        let git_words = &words[start..];
        let root = cli_specs::git_position(git_words) == Some(git_words.len());
        if git::aliases::needed(git_words) && (!root || !fragment.starts_with('-')) {
            let aliases = source.git_aliases(context);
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
    let Some(mut plan) = plan.filter(|_| !command) else {
        return Ok((
            prefix,
            source.files(context, value, command, directories, false)?,
        ));
    };
    plan.candidates.extend(git_aliases);
    if let Some(make) = &plan.makefile {
        let makefile = source.makefile(context, make);
        plan.candidates
            .extend(cli_specs::make::targets(&makefile, fragment));
    }
    if let Some(scope) = plan.refs {
        let references = match source {
            CompletionSource::Local(stopped, _) => {
                git::refs::references(&context.cwd, value, scope, stopped)
            }
            CompletionSource::Remote(Some((target, stopped))) => target
                .completion_refs(scope == git::RefScope::Revisions, stopped)
                .map(|output| git::refs::from_output(&output, value)),
            CompletionSource::Remote(None) => Ok(Vec::new()),
        };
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
        match source.files(
            context,
            value,
            plan.commands,
            !plan.files && plan.directories,
            plan.cdpath && !overrides_cdpath,
        ) {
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

#[derive(Clone, Copy)]
enum CompletionSource<'a> {
    /// The saved hosts are read only when one is being typed.
    Local(&'a AtomicBool, &'a dyn Fn() -> Vec<SavedHost>),
    Remote(Option<(&'a crate::RemoteTarget, &'a AtomicBool)>),
}

impl CompletionSource<'_> {
    fn git_aliases(self, catalog: &ShellCatalog) -> Vec<git::CommandAlias> {
        let found = match self {
            Self::Local(stopped, _) => git::aliases::local(&catalog.cwd, stopped),
            Self::Remote(Some((target, stopped))) => target
                .completion_aliases(stopped)
                .map(|output| git::aliases::decode(&output, '\0')),
            Self::Remote(None) => Ok(Vec::new()),
        };
        found.unwrap_or_default()
    }

    fn makefile(self, catalog: &ShellCatalog, source: &cli_specs::make::Source) -> Vec<u8> {
        match self {
            Self::Local(..) => cli_specs::make::local(&catalog.cwd, source),
            Self::Remote(Some((target, stopped))) => target
                .completion_makefile(&cli_specs::make::paths(source), stopped)
                .unwrap_or_default(),
            Self::Remote(None) => Vec::new(),
        }
    }

    fn files(
        self,
        catalog: &ShellCatalog,
        fragment: &str,
        commands: bool,
        directories: bool,
        cdpath: bool,
    ) -> Result<Vec<Candidate>, String> {
        if let Self::Local(..) = self {
            return if cdpath && local::cdpath_eligible(fragment) {
                local::complete_cdpath(catalog, fragment)
            } else {
                local::complete(catalog, fragment, commands, directories)
            };
        }
        let mut entries = if commands && !fragment.contains('/') && !fragment.starts_with('~') {
            catalog_commands(catalog, fragment)
        } else if let Self::Remote(Some((target, stopped))) = self {
            let (base, prefix) = fragment
                .rsplit_once('/')
                .map_or((String::new(), fragment), |(base, prefix)| {
                    (format!("{base}/"), prefix)
                });
            if base.starts_with("~/") && catalog.home.is_empty() {
                return Ok(Vec::new());
            }
            let list = |directory: PathBuf| -> Vec<Candidate> {
                let found = target.completion_files(&directory.to_string_lossy(), stopped);
                let mut found: Vec<_> = found
                    .map(|directory| directory.entries)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|entry| {
                        (!directories || entry.is_dir)
                            && matching::matches(&entry.name, prefix)
                            && (!entry.name.starts_with('.') || prefix.starts_with('.'))
                    })
                    .map(|entry| Candidate {
                        value: format!(
                            "{base}{}{}",
                            entry.name,
                            if entry.is_dir { "/" } else { "" }
                        ),
                        label: entry.name,
                        is_dir: entry.is_dir,
                        kind: if entry.is_dir { "folder" } else { "file" }.into(),
                        matches: Vec::new(),
                        prefix_match: None,
                        source_order: 0,
                    })
                    .collect();
                found.sort_by_cached_key(matching::display_order);
                found
            };
            if cdpath && !catalog.cdpath.is_empty() && local::cdpath_eligible(fragment) {
                // shortcut: each root is one SSH read, so only the first 8 and cwd are listed.
                let mut seen = HashSet::new();
                let mut searched = HashSet::new();
                let mut output = Vec::new();
                for root in catalog.cdpath.split(':').take(8).chain(["."]) {
                    if (root == "~" || root.starts_with("~/")) && catalog.home.is_empty() {
                        continue;
                    }
                    let Ok(root) = resolve(catalog, target.cwd(), root) else {
                        continue;
                    };
                    let directory = root.join(&base);
                    if stopped.load(std::sync::atomic::Ordering::Acquire) {
                        break;
                    }
                    if searched.insert(directory.clone()) {
                        output.extend(
                            list(directory)
                                .into_iter()
                                .filter(|candidate| seen.insert(candidate.value.clone())),
                        );
                    }
                }
                // CDPATH order outranks the alphabet.
                matching::rank_menu(&mut output, fragment);
                return Ok(output);
            }
            list(resolve(catalog, target.cwd(), &base)?)
        } else {
            Vec::new()
        };
        entries.sort_by_cached_key(matching::display_order);
        matching::rank_menu(&mut entries, fragment);
        Ok(entries)
    }
}

/// Candidates for the word that ends at byte `cursor`. Runs Git and reads folders,
/// so call it off the main thread.
pub fn complete(
    draft: &str,
    cursor: usize,
    context: &ShellCatalog,
    stopped: &AtomicBool,
    hosts: &dyn Fn() -> Vec<SavedHost>,
) -> Result<Completions, String> {
    let source = CompletionSource::Local(stopped, hosts);
    complete_with(draft, cursor, context, source)
}

/// Candidates from static CLI specs and the remote shell's catalog.
/// This does not access the filesystem or run subprocesses.
pub fn complete_remote(
    draft: &str,
    cursor: usize,
    context: &ShellCatalog,
) -> Result<Completions, String> {
    complete_with(draft, cursor, context, CompletionSource::Remote(None))
}

pub fn complete_remote_on(
    draft: &str,
    cursor: usize,
    context: &ShellCatalog,
    target: &crate::RemoteTarget,
    stopped: &AtomicBool,
) -> Result<Completions, String> {
    complete_with(
        draft,
        cursor,
        context,
        CompletionSource::Remote(Some((target, stopped))),
    )
}

fn complete_with(
    draft: &str,
    cursor: usize,
    context: &ShellCatalog,
    source: CompletionSource<'_>,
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
        &word.raw,
        &word.fragment,
        word.redirect,
        source,
    )?;
    let items = found
        .into_iter()
        .take(200)
        .map(|candidate| {
            let value = format!("{}{}", &word.fragment[..prefix], candidate.value);
            let mut insert = line::quote(&value, word.quote, candidate.kind == "variable");
            let append_space = cursor == draft.len()
                && !candidate.is_dir
                && !value.ends_with(['=', '/'])
                && !value.ends_with("..");
            if let Some(quote) = word.quote.filter(|_| word.closed_quote || append_space) {
                insert.push(quote);
            }
            if append_space {
                insert.push(' ');
            }
            for &double in &word.backticks {
                insert = insert
                    .chars()
                    .flat_map(|c| {
                        let escape = matches!(c, '$' | '\\' | '`') || double && c == '"';
                        escape.then_some('\\').into_iter().chain(Some(c))
                    })
                    .collect();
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

#[cfg(test)]
mod scope_tests {
    use super::{ShellCatalog, complete_remote};

    #[test]
    fn completion_keeps_substitution_suffix_and_resolves_projected_alias() {
        let catalog = ShellCatalog {
            aliases: [("g".into(), "git".into())].into(),
            ..ShellCatalog::default()
        };
        for (draft, before, after) in [
            (r#"echo "$(g che)" tail"#, r#"echo "$(g "#, r#")" tail"#),
            ("echo <(g che) tail", "echo <(g ", ") tail"),
            ("echo `g che` tail", "echo `g ", "` tail"),
            (r#"echo "$(g "che")" tail"#, r#"echo "$(g ""#, r#"")" tail"#),
            ("g >$(echo ignored) che|cat", "g >$(echo ignored) ", "|cat"),
        ] {
            let cursor = before.len() + "che".len();
            let found = complete_remote(draft, cursor, &catalog).unwrap();
            let item = found
                .items
                .iter()
                .find(|item| item.value == "checkout")
                .unwrap_or_else(|| panic!("checkout missing for {draft:?}"));
            assert_eq!(found.range, before.len()..cursor);
            assert_eq!(draft.get(cursor..), Some(after));
            assert_eq!(item.insert, "checkout");
        }
        let draft = r#"echo "$(g "che")" tail"#;
        let cursor = draft.find(")").unwrap();
        let found = complete_remote(draft, cursor, &catalog).unwrap();
        let item = found
            .items
            .iter()
            .find(|item| item.value == "checkout")
            .unwrap();
        assert_eq!(&draft[found.range], "che\"");
        assert_eq!(item.insert, "checkout\"");
    }
}
