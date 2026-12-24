use super::matching::{display_order, matches as completion_matches, rank_menu};
use super::{Candidate, ShellCatalog as ShellContext, resolve, text};
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    time::{Duration, Instant},
};

pub(super) fn cdpath_eligible(fragment: &str) -> bool {
    !fragment.starts_with(['/', '~'])
        && !fragment.starts_with("./")
        && !fragment.starts_with("../")
        && !matches!(fragment, "." | "..")
}

pub(super) fn complete_cdpath(
    context: &ShellContext,
    fragment: &str,
) -> Result<Vec<Candidate>, String> {
    text(fragment, 4096)?;
    if context.cdpath.is_empty() {
        return complete(context, fragment, false, true);
    }
    let (base, prefix) = split_path(fragment);
    resolve(context, &context.cwd, ".")?;
    let mut searched = HashSet::new();
    let mut seen = HashSet::new();
    let mut output = Vec::new();
    let mut remaining = 3000;
    let deadline = Instant::now() + Duration::from_millis(150);
    // shortcut: scan the first 16 CDPATH roots and cwd with the shared listing budget, add paging if large roots hide useful candidates.
    for root in context.cdpath.split(':').take(16).chain(["."]) {
        if (root == "~" || root.starts_with("~/")) && !Path::new(&context.home).is_absolute() {
            continue;
        }
        let Ok(root) = resolve(context, &context.cwd, root) else {
            continue;
        };
        let directory = root.join(&base);
        if !searched.insert(directory.clone()) {
            continue;
        }
        let Ok(mut entries) = list_paths(&directory, &base, prefix, true, deadline, &mut remaining)
        else {
            continue;
        };
        entries.sort_by_cached_key(display_order);
        for candidate in entries {
            if seen.insert(candidate.value.clone()) {
                output.push(candidate);
            }
        }
        if remaining == 0 || Instant::now() >= deadline {
            break;
        }
    }
    rank_menu(&mut output, fragment);
    Ok(output)
}

pub(in crate::completion) fn complete(
    context: &ShellContext,
    fragment: &str,
    command: bool,
    directories: bool,
) -> Result<Vec<Candidate>, String> {
    text(fragment, 4096)?;
    let mut output = vec![];
    let mut seen = HashSet::new();
    let deadline = Instant::now() + Duration::from_millis(150);
    if command && !fragment.contains('/') && !fragment.starts_with('~') {
        let private_functions = if fragment.starts_with('_') {
            context.private_functions.as_slice()
        } else {
            &[]
        };
        for name in context.commands.iter().chain(private_functions) {
            if completion_matches(name, fragment) && seen.insert(name.clone()) {
                output.push(Candidate {
                    matches: vec![],
                    prefix_match: None,
                    source_order: 0,
                    value: name.clone(),
                    label: name.clone(),
                    is_dir: false,
                    kind: "command".into(),
                });
            }
        }
        for directory in context.paths.iter().take(32) {
            if Instant::now() >= deadline || (fragment.is_empty() && output.len() >= 80) {
                break;
            }
            let Ok(directory) = resolve(context, &context.cwd, directory) else {
                continue;
            };
            let Ok(files) = fs::read_dir(directory) else {
                continue;
            };
            for file in files.take(2000).flatten() {
                if Instant::now() >= deadline || (fragment.is_empty() && output.len() >= 80) {
                    break;
                }
                let name = file.file_name().to_string_lossy().into_owned();
                if !completion_matches(&name, fragment)
                    || seen.contains(&name)
                    || text(&name, 1024).is_err()
                {
                    continue;
                }
                if fs::metadata(file.path())
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                {
                    seen.insert(name.clone());
                    output.push(Candidate {
                        matches: vec![],
                        prefix_match: None,
                        source_order: 0,
                        value: name.clone(),
                        label: name,
                        is_dir: false,
                        kind: "command".into(),
                    });
                }
            }
        }
    } else {
        let (base, prefix) = split_path(fragment);
        let directory = resolve(
            context,
            &context.cwd,
            if base.is_empty() { "." } else { &base },
        )?;
        let mut remaining = 3000;
        output = list_paths(
            &directory,
            &base,
            prefix,
            directories,
            deadline,
            &mut remaining,
        )?;
    }
    output.sort_by_cached_key(display_order);
    rank_menu(&mut output, fragment);
    Ok(output)
}

fn split_path(fragment: &str) -> (String, &str) {
    fragment
        .rsplit_once('/')
        .map(|(base, prefix)| (format!("{base}/"), prefix))
        .unwrap_or((String::new(), fragment))
}

fn list_paths(
    directory: &Path,
    base: &str,
    prefix: &str,
    directories: bool,
    deadline: Instant,
    remaining: &mut usize,
) -> Result<Vec<Candidate>, String> {
    let mut output = Vec::new();
    let files = fs::read_dir(directory).map_err(|_| "Unable to read completion directory.")?;
    for file in files.take(*remaining) {
        if (base.is_empty() && prefix.is_empty() && output.len() >= 80)
            || Instant::now() >= deadline
        {
            break;
        }
        *remaining -= 1;
        let Ok(file) = file else { continue };
        let name = file.file_name().to_string_lossy().into_owned();
        if !completion_matches(&name, prefix)
            || (name.starts_with('.') && !prefix.starts_with('.'))
            || text(&name, 1024).is_err()
        {
            continue;
        }
        let Ok(kind) = file.file_type() else { continue };
        let is_dir = kind.is_dir()
            || kind.is_symlink() && file.path().metadata().is_ok_and(|target| target.is_dir());
        if directories && !is_dir {
            continue;
        }
        let value = format!("{base}{name}{}", if is_dir { "/" } else { "" });
        output.push(Candidate {
            matches: vec![],
            prefix_match: None,
            source_order: 0,
            value,
            label: name,
            is_dir,
            kind: "path".into(),
        });
    }
    Ok(output)
}
