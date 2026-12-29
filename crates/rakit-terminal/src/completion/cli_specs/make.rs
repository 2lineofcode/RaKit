use super::{Candidate, completion_matches};
use std::{
    borrow::Cow,
    collections::HashSet,
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
};

const MAX_BYTES: usize = 64 * 1024;

const DEFAULT_FILES: [&str; 3] = ["GNUmakefile", "makefile", "Makefile"];

#[derive(Default, Debug)]
pub(in crate::completion) struct Source {
    directory: PathBuf,
    file: Option<PathBuf>,
}

pub(super) fn record(source: &mut Option<Source>, names: &[String], value: &str) {
    let Some(selected) = source.as_mut() else {
        return;
    };
    let is_file = names.iter().any(|name| name == "-f");
    if !is_file && !names.iter().any(|name| name == "-C") {
        return;
    }
    let path = Path::new(value);
    if value.is_empty()
        || value.starts_with('~')
        || value.contains(['$', '`', '*', '?', '[', ']', '{', '}', '\\'])
        || path
            .components()
            .any(|part| !matches!(part, Component::CurDir | Component::Normal(_)))
        || is_file && (value == "-" || value.ends_with('/') || selected.file.is_some())
    {
        *source = None;
    } else if is_file {
        selected.file = Some(path.to_owned());
    } else {
        selected.directory.push(path);
    }
}

/// The files `make` would read, relative to the working folder, best first.
pub(in crate::completion) fn paths(source: &Source) -> Vec<String> {
    let names: Vec<PathBuf> = match &source.file {
        Some(file) => vec![file.clone()],
        None => DEFAULT_FILES.iter().map(PathBuf::from).collect(),
    };
    names
        .into_iter()
        .map(|name| source.directory.join(name).to_string_lossy().into_owned())
        .collect()
}

pub(in crate::completion) fn local(cwd: &str, source: &Source) -> Vec<u8> {
    let Ok(root) = Path::new(cwd).canonicalize() else {
        return Vec::new();
    };
    let directory = root.join(&source.directory);
    let paths = source.file.as_ref().map_or_else(
        || {
            DEFAULT_FILES
                .iter()
                .map(|name| directory.join(name))
                .collect()
        },
        |file| vec![directory.join(file)],
    );
    for path in paths {
        let Some(parent) = path.parent().and_then(|parent| parent.canonicalize().ok()) else {
            continue;
        };
        let Some(file) = path.file_name() else {
            continue;
        };
        if !parent.starts_with(&root) {
            continue;
        }
        let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(parent.join(file))
        else {
            continue;
        };
        if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
            continue;
        }
        let mut bytes = Vec::new();
        return if file
            .take(MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .is_ok()
        {
            bytes
        } else {
            Vec::new()
        };
    }
    Vec::new()
}

fn logical_lines(text: &str) -> impl Iterator<Item = Cow<'_, str>> {
    let mut physical = text.lines();
    std::iter::from_fn(move || {
        let mut line = Cow::Borrowed(physical.next()?);
        while line.bytes().rev().take_while(|byte| *byte == b'\\').count() % 2 == 1 {
            let Some(next) = physical.next() else {
                break;
            };
            let joined = line.to_mut();
            joined.pop();
            joined.push(' ');
            joined.push_str(next);
        }
        Some(line)
    })
}

pub(in crate::completion) fn targets(bytes: &[u8], prefix: &str) -> Vec<Candidate> {
    // shortcut: scan one literal Makefile; follow includes only with a bounded, read-only resolver.
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    if bytes.len() > MAX_BYTES {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut define_depth: usize = 0;
    let mut candidates = Vec::new();
    for line in logical_lines(text) {
        if line.starts_with('\t') {
            continue;
        }
        let line = line.split('#').next().unwrap_or("").trim();
        let directive = line
            .split_ascii_whitespace()
            .find(|word| !matches!(*word, "override" | "export" | "private"));
        match directive {
            Some("define") => {
                define_depth += 1;
                continue;
            }
            Some("endef") => {
                define_depth = define_depth.saturating_sub(1);
                continue;
            }
            _ => {}
        }
        if define_depth != 0 {
            continue;
        }
        let Some((names, rest)) = line.split_once(':') else {
            continue;
        };
        if rest.trim_start_matches(':').starts_with('=')
            || matches!(
                directive,
                Some(
                    "include"
                        | "-include"
                        | "sinclude"
                        | "ifeq"
                        | "ifneq"
                        | "ifdef"
                        | "ifndef"
                        | "vpath"
                )
            )
            || names.contains(['=', '$', '%', '\\'])
        {
            continue;
        }
        for name in names.split_ascii_whitespace() {
            if name.starts_with('.')
                || !name
                    .chars()
                    .all(|character| character.is_alphanumeric() || "_./-".contains(character))
                || !completion_matches(name, prefix)
                || !seen.insert(name.to_owned())
            {
                continue;
            }
            candidates.push(Candidate {
                value: name.into(),
                label: "Make target".into(),
                kind: "argument".into(),
                is_dir: false,
                matches: vec![],
                prefix_match: None,
                source_order: 0,
            });
        }
    }
    candidates
}

/// Discover literal task names without running project code.
pub fn project_tasks(cwd: &str) -> Vec<String> {
    let bytes = local(
        cwd,
        &Source {
            file: Some("package.json".into()),
            ..Default::default()
        },
    );
    let mut commands = Vec::new();
    if bytes.len() <= MAX_BYTES
        && let Ok(package) = serde_json::from_slice::<serde_json::Value>(&bytes)
        && let Some(scripts) = package.get("scripts").and_then(|v| v.as_object())
    {
        for (name, script) in scripts {
            if script.is_string()
                && !name.is_empty()
                && name.len() <= 128
                && !name.starts_with('-')
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_./:-".contains(&c))
            {
                commands.push(format!("npm run {name}"));
            }
            if commands.len() == 128 {
                break;
            }
        }
    }
    commands.extend(
        targets(&local(cwd, &Source::default()), "")
            .into_iter()
            .filter(|target| target.value.len() <= 128 && !target.value.starts_with('-'))
            .take(128)
            .map(|target| format!("make {}", target.value)),
    );
    commands
}

#[test]
fn project_tasks_only_offer_literal_names() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("package.json"),
        r#"{"scripts":{"test:ui":"anything","bad;exit":"x","--help":"x","bad":false}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("Makefile"),
        "build: dep\n\t@echo hi\n--bad:\n",
    )
    .unwrap();
    assert_eq!(
        project_tasks(dir.path().to_str().unwrap()),
        ["npm run test:ui", "make build"]
    );
}
