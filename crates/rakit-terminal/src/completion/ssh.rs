//! Hosts for `ssh <Tab>`: saved profiles, `~/.ssh/config` and `known_hosts`. Only read.
//! Ported from RaKit `src-tauri/src/terminal/completion/ssh/`.

use super::{
    Candidate,
    matching::{display_order, matches, rank_menu},
};
use std::{
    collections::HashSet,
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// A host saved in RaKit.
pub struct SavedHost {
    pub label: String,
    pub address: String,
    pub username: String,
}

fn host(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}
fn read(path: &Path) -> String {
    bounded_read(path, 128 * 1024).unwrap_or_default()
}

fn bounded_read(path: &Path, limit: u64) -> Option<String> {
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
    else {
        return None;
    };
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return None;
    }
    let mut bytes = vec![];
    if file.take(limit).read_to_end(&mut bytes).is_err() {
        return None;
    }
    String::from_utf8(bytes).ok()
}
fn words(line: &str) -> Vec<String> {
    let mut output = vec![];
    let mut word = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in line.chars() {
        if escaped {
            word.push(c);
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '#' if !quoted => break,
            c if !quoted
                && (c.is_whitespace()
                    || (c == '='
                        && (output.is_empty() || (output.len() == 1 && word.is_empty())))) =>
            {
                if !word.is_empty() {
                    output.push(std::mem::take(&mut word));
                }
            }
            c => word.push(c),
        }
    }
    if !quoted && !escaped && !word.is_empty() {
        output.push(word);
    }
    output
}
fn config(
    path: PathBuf,
    home: &Path,
    visited: &mut HashSet<PathBuf>,
    names: &mut Vec<(String, String)>,
) {
    if visited.len() >= 16 || names.len() >= 1000 {
        return;
    }
    let Ok(canonical) = path.canonicalize() else {
        return;
    };
    if !visited.insert(canonical) {
        return;
    }
    for line in read(&path).lines() {
        let parts = words(line);
        let Some(key) = parts.first() else {
            continue;
        };
        if key.eq_ignore_ascii_case("host") {
            host_line(&parts, names);
        } else if key.eq_ignore_ascii_case("include") {
            for value in parts.iter().skip(1) {
                // shortcut: literal Includes only, expand globbed Includes when their host aliases are required.
                if value.contains(['*', '?', '[', '$', '%']) {
                    continue;
                }
                let path = if let Some(rest) = value.strip_prefix("~/") {
                    home.join(rest)
                } else if Path::new(value).is_absolute() {
                    PathBuf::from(value)
                } else {
                    home.join(".ssh").join(value)
                };
                config(path, home, visited, names);
            }
        }
    }
}
fn host_line(parts: &[String], names: &mut Vec<(String, String)>) {
    for value in parts.iter().skip(1).filter(|value| host(value)) {
        if names.len() < 1000 {
            names.push((value.clone(), String::new()));
        }
    }
}
/// Hosts from a server's `~/.ssh/config`.
// shortcut: its Includes are not followed, read them when their host aliases are required.
pub(super) fn complete_config(text: &str, fragment: &str) -> Vec<Candidate> {
    let mut names = vec![];
    for line in text.lines() {
        let parts = words(line);
        if parts
            .first()
            .is_some_and(|key| key.eq_ignore_ascii_case("host"))
        {
            host_line(&parts, &mut names);
        }
    }
    ranked(names, fragment)
}
fn known_hosts(text: &str, names: &mut Vec<(String, String)>) {
    for line in text.lines().take(4000) {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.is_empty() || fields[0].starts_with('#') || fields[0] == "@revoked" {
            continue;
        }
        let index = usize::from(fields[0].starts_with('@'));
        if fields.len() < index + 3 {
            continue;
        }
        for name in fields[index].split(',') {
            let name = if let Some(rest) = name.strip_prefix('[') {
                rest.split_once("]:").map(|(host, _)| host).unwrap_or("")
            } else {
                name
            };
            if host(name) && names.len() < 1000 {
                names.push((name.into(), String::new()));
            }
        }
    }
}
pub(super) fn complete(home: &str, fragment: &str, saved: Vec<SavedHost>) -> Vec<Candidate> {
    let home = Path::new(home);
    let mut names = vec![];
    for item in saved {
        if host(&item.address) {
            names.push((
                if item.username.is_empty() {
                    item.address
                } else {
                    format!("{}@{}", item.username, item.address)
                },
                item.label,
            ));
        }
    }
    config(
        home.join(".ssh/config"),
        home,
        &mut HashSet::new(),
        &mut names,
    );
    known_hosts(&read(&home.join(".ssh/known_hosts")), &mut names);
    ranked(names, fragment)
}
fn ranked(names: Vec<(String, String)>, fragment: &str) -> Vec<Candidate> {
    let (user, prefix) = fragment
        .rsplit_once('@')
        .map(|(user, prefix)| (Some(user), prefix))
        .unwrap_or((None, fragment));
    if user.is_some_and(|user| {
        user.is_empty()
            || !user
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    }) {
        return vec![];
    }
    let mut seen = HashSet::new();
    let mut output = vec![];
    for (destination, label) in names {
        let address = destination.rsplit('@').next().unwrap_or(&destination);
        let value = user
            .map(|user| format!("{user}@{address}"))
            .unwrap_or(destination.clone());
        if (matches(address, prefix) || matches(&value, fragment)) && seen.insert(value.clone()) {
            output.push(Candidate {
                matches: vec![],
                prefix_match: None,
                source_order: 0,
                value,
                label,
                is_dir: false,
                kind: "ssh".into(),
            });
        }
    }
    output.sort_by_cached_key(display_order);
    rank_menu(&mut output, fragment);
    output
}

#[cfg(test)]
#[path = "tests/ssh.rs"]
mod ported_tests;

/// Read only literal aliases. Never ask ssh -G to evaluate Match exec.
pub fn ssh_import(path: &Path) -> Result<(Vec<String>, Vec<String>), &'static str> {
    let text = bounded_read(path, 128 * 1024 + 1)
        .filter(|text| text.len() <= 128 * 1024)
        .ok_or("Cannot read ~/.ssh/config (UTF-8, maximum 128 KiB).")?;
    let mut aliases = Vec::new();
    let mut seen = HashSet::new();
    let mut options = std::collections::BTreeSet::new();
    for line in text.lines() {
        let parts = words(line);
        let Some(key) = parts.first() else { continue };
        if key.eq_ignore_ascii_case("host") {
            for alias in &parts[1..] {
                if host(alias)
                    && alias.len() <= 253
                    && alias.as_bytes()[0].is_ascii_alphanumeric()
                    && seen.insert(alias.to_ascii_lowercase())
                {
                    aliases.push(alias.clone());
                }
            }
        } else if key.len() <= 40 && key.bytes().all(|c| c.is_ascii_alphanumeric()) {
            options.insert(key.to_ascii_lowercase());
        }
    }
    Ok((aliases, options.into_iter().collect()))
}

#[test]
fn import_skips_patterns_and_never_copies_option_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    std::fs::write(
        &path,
        "Host=web WEB db !skip *.dev
 User example
 ProxyJump bastion
Include other
",
    )
    .unwrap();
    let (aliases, options) = ssh_import(&path).unwrap();
    assert_eq!(aliases, ["web", "db"]);
    assert_eq!(options, ["include", "proxyjump", "user"]);
}
