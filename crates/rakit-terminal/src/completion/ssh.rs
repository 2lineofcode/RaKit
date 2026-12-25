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
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
    else {
        return String::new();
    };
    if !file.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return String::new();
    }
    let mut bytes = vec![];
    if file.take(128 * 1024).read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    String::from_utf8(bytes).unwrap_or_default()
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
            for value in parts.iter().skip(1).filter(|value| host(value)) {
                if names.len() < 1000 {
                    names.push((value.clone(), String::new()));
                }
            }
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
mod tests {
    use super::*;

    #[test]
    fn suggestions_use_aliases_known_host_fields_and_saved_metadata_without_keys_or_execution() {
        let fixture = tempfile::tempdir().unwrap();
        let ssh = fixture.path().join(".ssh");
        std::fs::create_dir(&ssh).unwrap();
        std::fs::write(ssh.join("config"), "Host prod example.test\nHost *.wild !excluded\nInclude extra\nProxyCommand touch sentinel\nMatch exec \"touch sentinel\"\n").unwrap();
        std::fs::write(
            ssh.join("extra"),
            "Host=\"included\" # note\nInclude config\n",
        )
        .unwrap();
        std::fs::write(ssh.join("known_hosts"), "10.0.0.1,known.test ssh-ed25519 AAAAKEY\n[other.test]:2222 ssh-rsa AAAAKEY\n|1|HASH|HASH ssh-ed25519 AAAAKEY\n@revoked revoked.test ssh-rsa AAAAKEY\n").unwrap();
        let home = fixture.path().to_str().unwrap();
        let values = complete(home, "", vec![])
            .into_iter()
            .map(|item| item.value)
            .collect::<Vec<_>>();
        assert_eq!(
            values,
            [
                "10.0.0.1",
                "example.test",
                "included",
                "known.test",
                "other.test",
                "prod"
            ]
        );
        assert_eq!(complete(home, "bob@pro", vec![])[0].value, "bob@prod");
        assert_eq!(complete(home, "bob@rod", vec![])[0].value, "bob@prod");
        assert_eq!(complete(home, "OTHER", vec![])[0].value, "other.test");
        assert_eq!(complete(home, "bob@prd", vec![])[0].value, "bob@prod");
        assert!(complete(home, "[", vec![]).is_empty());
        std::fs::write(
            ssh.join("known_hosts"),
            "100.113.201.87 ssh-ed25519 KEY\n201.example.test ssh-ed25519 KEY\n",
        )
        .unwrap();
        let partial = complete(home, "201", vec![]);
        assert_eq!(
            partial
                .iter()
                .map(|item| item.value.as_str())
                .collect::<Vec<_>>(),
            ["201.example.test", "100.113.201.87"]
        );
        assert_eq!(
            complete(home, "alice@201", vec![])[1].value,
            "alice@100.113.201.87"
        );
        assert!(complete(home, "missing", vec![]).is_empty());
        let saved = SavedHost {
            label: "Production".into(),
            address: "prod".into(),
            username: "bob".into(),
        };
        let choices = complete(home, "alice@pro", vec![saved]);
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].value, "alice@prod");
        assert_eq!(choices[0].label, "Production");
        assert!(!fixture.path().join("sentinel").exists());
        assert_eq!(words("Host = \"quoted\" # comment"), ["Host", "quoted"]);
        for file in ["config", "extra", "known_hosts"] {
            std::fs::remove_file(ssh.join(file)).unwrap();
        }
        std::fs::remove_dir(ssh).unwrap();
    }
}
