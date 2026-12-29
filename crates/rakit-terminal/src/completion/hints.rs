//! Local composer hints. All filesystem checks run on the completion worker.
use super::{
    ShellCatalog, cli_specs,
    local::{executable, visit_path},
};
use crate::{Block, ai};
use rakit_core::history::Entry;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// Prefer a swapped pair or repeated letter, then a missing/extra letter, then a substitution.
fn typo_rank(a: &[u8], b: &[u8]) -> Option<u8> {
    if a.len().abs_diff(b.len()) > 1 || a == b {
        return None;
    }
    let i = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (x, y) = (&a[i..], &b[i..]);
    if x.len() == y.len() {
        if x.len() >= 2 && x[0] == y[1] && x[1] == y[0] && x[2..] == y[2..] {
            return Some(0);
        }
        return (x[1..] == y[1..]).then(|| 2 + key_distance(x[0], y[0]));
    }
    let (long, short) = if a.len() > b.len() { (a, y) } else { (b, x) };
    (long[i + 1..] == *short).then_some(if i > 0 && long[i] == long[i - 1] {
        0
    } else {
        1
    })
}

fn key_distance(a: u8, b: u8) -> u8 {
    let position = |key: u8| {
        ["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm"]
            .iter()
            .enumerate()
            .find_map(|(row, keys)| {
                keys.find(key.to_ascii_lowercase() as char)
                    .map(|col| (2 * col + row, 2 * row))
            })
    };
    match (position(a), position(b)) {
        (Some((x, y)), Some((u, v))) => (x.abs_diff(u) + y.abs_diff(v)) as u8,
        _ => 30,
    }
}

fn valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
}

fn available(context: &ShellCatalog, remote: bool, command: &str) -> bool {
    let Some(name) = command
        .split_ascii_whitespace()
        .next()
        .filter(|name| valid_name(name))
    else {
        return false;
    };
    if remote {
        super::remote_command_status(context, name) == Some(true)
    } else {
        super::command_status(context, name) == Some(true)
    }
}

/// The provider has no shell access. Reject unknown executables and misspelled subcommands.
pub fn valid_ai_hint(context: &ShellCatalog, remote: bool, command: &str) -> bool {
    let mut words = command.split_ascii_whitespace();
    let Some(tool) = words.next() else {
        return false;
    };
    // A known executable alone does not make a destructive model suggestion appropriate.
    if matches!(
        tool,
        "rm" | "rmdir" | "sudo" | "dd" | "kill" | "killall" | "reboot" | "shutdown" | "mkfs"
    ) || words.any(|word| {
        matches!(
            word,
            "reset"
                | "clean"
                | "push"
                | "commit"
                | "delete"
                | "remove"
                | "uninstall"
                | "destroy"
                | "--force"
                | "--hard"
                | "-D"
        )
    }) {
        return false;
    }
    available(context, remote, command) && cli_specs::subcommand_candidates(command).is_none()
}

// Only use diagnostics to rank known names. Never insert arbitrary terminal output.
fn recommendations(block: &Block) -> Vec<&str> {
    let mut hints = Vec::new();
    let mut list = false;
    for line in block.lines.iter().take(128) {
        let text = line.text.trim();
        if text.len() > 512 {
            continue;
        }
        let words = if text.starts_with("The most similar command") {
            list = true;
            continue;
        } else if let Some((_, tail)) = [
            "Did you mean",
            "Did You Mean",
            "did you mean",
            "similar name exists:",
        ]
        .iter()
        .find_map(|marker| text.split_once(marker))
        {
            list = true;
            tail
        } else if list && line.text.starts_with(char::is_whitespace) {
            text
        } else {
            list = false;
            continue;
        };
        // A diagnostic may include prose or a full shell snippet. Only accept a single name.
        let name = words.trim().trim_matches(['\'', '"', '`', '?', ':', ',']);
        if valid_name(name) && !matches!(name, "this" | "these") {
            hints.push(name);
        }
        if hints.len() >= 32 {
            break;
        }
    }
    hints
}

/// History is newest first, already isolated by host.
pub fn command_hints(
    context: &ShellCatalog,
    remote: bool,
    command: &str,
    exit: u8,
    history: &[Entry],
    block: Option<&Block>,
) -> Vec<String> {
    if exit != 0
        && command
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" -_./:=,@%+".contains(&b))
    {
        let target = if exit == 127 {
            command
                .split(' ')
                .next()
                .filter(|name| !available(context, remote, name))
                .map(|name| (0, name, Vec::new()))
        } else if available(context, remote, command) {
            cli_specs::subcommand_candidates(command)
        } else {
            None
        };
        if let Some((start, name, subcommands)) = target
            && (2..=128).contains(&name.len())
            && valid_name(name)
        {
            let diagnostics = block
                .filter(|b| b.command == command && b.exit_status == Some(exit))
                .map(recommendations)
                .unwrap_or_default();
            let mut scored = Vec::new();
            let mut consider = |candidate: &str, file: Option<&std::fs::DirEntry>| {
                let suggested = diagnostics.contains(&candidate);
                let edit = typo_rank(name.as_bytes(), candidate.as_bytes());
                if (edit.is_none() && (start == 0 || !suggested))
                    || !valid_name(candidate)
                    || file.is_some_and(|file| !executable(file))
                {
                    return;
                }
                let replacement = format!(
                    "{}{candidate}{}",
                    &command[..start],
                    &command[start + name.len()..]
                );
                let mut usage = 0;
                for entry in history.iter().filter(|entry| entry.exit_code == Some(0)) {
                    if entry.command == replacement {
                        usage += 4;
                    } else if entry
                        .command
                        .starts_with(&replacement[..start + candidate.len()])
                        && entry.command.as_bytes().get(start + candidate.len()) == Some(&b' ')
                    {
                        usage += 1;
                    }
                }
                scored.push((
                    !suggested,
                    std::cmp::Reverse(usage),
                    edit.unwrap_or(40),
                    replacement,
                ));
            };
            if start != 0 {
                for candidate in &subcommands {
                    consider(candidate, None);
                }
            } else {
                for candidate in context
                    .commands
                    .iter()
                    .chain(context.aliases.keys())
                    .chain(&context.private_functions)
                {
                    consider(candidate, None);
                }
                if !remote {
                    visit_path(
                        context,
                        Instant::now() + Duration::from_millis(150),
                        8192,
                        |candidate, file| {
                            consider(candidate, Some(file));
                            true
                        },
                    );
                }
            }
            if !scored.is_empty() {
                scored.sort_unstable();
                scored.dedup();
                return scored.into_iter().take(5).map(|item| item.3).collect();
            }
        }
    }
    predict(context, remote, command, exit, history)
}

fn predict(
    context: &ShellCatalog,
    remote: bool,
    command: &str,
    exit: u8,
    history: &[Entry],
) -> Vec<String> {
    let mut counts = HashMap::new();
    let mut samples = 0;
    for (index, pair) in history.windows(2).enumerate() {
        let (next, prev) = (&pair[0], &pair[1]);
        if prev.command != command
            || prev.exit_code != Some(exit.into())
            || next.exit_code != Some(0)
            || prev.cwd != next.cwd
            || prev.cwd.as_deref() != Some(&context.cwd)
            || !prev.started_at.zip(next.started_at).is_some_and(|(a, b)| {
                let elapsed = b
                    .saturating_sub(a)
                    .saturating_sub(prev.duration_ms.unwrap_or_default() as i64);
                (0..=600_000).contains(&elapsed)
            })
        {
            continue;
        }
        let entry = counts.entry(next.command.as_str()).or_insert((0, index));
        entry.0 += 1;
        samples += 1;
        if samples == 25 {
            break;
        }
    }
    if samples < 2 {
        return Vec::new();
    }
    let mut ranked: Vec<_> = counts
        .into_iter()
        .filter(|(candidate, (count, _))| {
            count * 4 >= samples
                && ai::suggestion(candidate, command) == Some(*candidate)
                && predictable(candidate)
        })
        .collect();
    ranked.sort_unstable_by_key(|(_, (count, index))| (std::cmp::Reverse(*count), *index));
    ranked
        .into_iter()
        .filter(|(name, _)| available(context, remote, name))
        .take(5)
        .map(|(name, _)| name.to_owned())
        .collect()
}

// Avoid resurfacing credentials, arbitrary arguments or destructive operations on an empty prompt.
fn predictable(command: &str) -> bool {
    let mut words = command.split_ascii_whitespace();
    let Some(tool) = words.next() else {
        return false;
    };
    if matches!(
        tool,
        "rm" | "sudo"
            | "kill"
            | "shutdown"
            | "reboot"
            | "logout"
            | "exit"
            | "dd"
            | "printenv"
            | "env"
    ) {
        return false;
    }
    let Some(action) = words.next() else {
        return valid_name(tool);
    };
    let known_action = "status diff log show commit test build check run dev start list ls ps version info branch fetch pull push fmt lint install get describe --version --help";
    let common_args = "--cached --staged --short --oneline --release -a -s -l dev test build lint";
    known_action
        .split_ascii_whitespace()
        .any(|name| name == action)
        && words.all(|arg| common_args.split_ascii_whitespace().any(|name| name == arg))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell() -> ShellCatalog {
        ShellCatalog {
            commands: ["snap", "nmap", "cron", "bmon", "git", "cargo"]
                .map(String::from)
                .into(),
            cwd: "/repo".into(),
            ..Default::default()
        }
    }

    fn entry(command: &str, at: i64) -> Entry {
        Entry {
            command: command.into(),
            cwd: Some("/repo".into()),
            started_at: Some(at),
            exit_code: Some(0),
            ..Default::default()
        }
    }

    #[test]
    fn ai_cannot_borrow_local_tools_or_offer_unknown_subcommands() {
        let mut catalog = shell();
        catalog.paths = vec!["/usr/bin".into()];
        assert!(!valid_ai_hint(&catalog, true, "ls /tmp"));
        assert!(!valid_ai_hint(&catalog, true, "git statsu"));
        assert!(valid_ai_hint(&catalog, true, "git diff --cached"));
        assert!(!valid_ai_hint(&catalog, true, "git reset --hard"));
        catalog.commands.push("rm".into());
        assert!(!valid_ai_hint(&catalog, true, "rm -rf ."));
    }

    #[test]
    fn ambiguous_typos_consider_keyboard_then_learn_from_success() {
        let shell = shell();
        let hints =
            |command, history: &[Entry]| command_hints(&shell, true, command, 127, history, None);
        assert_eq!(hints("nnap", &[]), ["nmap", "snap"]);
        assert_eq!(hints("cmon", &[]), ["bmon", "cron"]);
        assert_eq!(
            hints("nnap list", &[entry("snap info", 1)]),
            ["snap list", "nmap list"]
        );
        assert_eq!(hints("nnap", &[entry("unknown-tool", 1)]), ["nmap", "snap"]);
        let mut failed = entry("cron", 1);
        failed.exit_code = Some(127);
        assert_eq!(hints("cmon", &[failed]), ["bmon", "cron"]);
    }

    #[test]
    fn cli_can_recommend_a_known_subcommand_but_not_inject_text() {
        let mut block = Block {
            id: 1,
            command: "git stts".into(),
            cwd: Some("/repo".into()),
            remote_session: 0,
            exit_status: Some(1),
            seconds: None,
            lines: [
                "The most similar command is",
                "  status",
                "  arbitrary; pwd",
                "  reset --hard",
                "  push && echo",
                "  clean # example",
            ]
            .map(|text| crate::OutputLine {
                text: text.into(),
                ..Default::default()
            })
            .into(),
        };
        assert_eq!(
            command_hints(&shell(), true, "git stts", 1, &[], Some(&block)),
            ["git status"]
        );
        block.lines[0].text = "Did you mean `status`?".into();
        block.lines.truncate(1);
        assert_eq!(
            command_hints(&shell(), true, "git stts", 1, &[], Some(&block)),
            ["git status"]
        );
        assert!(command_hints(&shell(), true, "git stxx", 1, &[], Some(&block)).is_empty());
    }

    #[test]
    fn next_commands_match_scope_exit_recency_and_available_tools() {
        let mut entries = [
            "git log",
            "git status",
            "git diff",
            "git status",
            "git diff",
            "git status",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, c)| entry(c, 10000 - i as i64 * 1000))
        .collect::<Vec<_>>();
        let hints =
            |history: &[Entry]| command_hints(&shell(), true, "git status", 0, history, None);
        assert_eq!(hints(&entries), ["git diff", "git log"]);
        assert!(hints(&entries[..2]).is_empty());
        entries[0].command = "git push --token=secret".into();
        assert_eq!(hints(&entries), ["git diff"]);
        entries[0].command = "notinstalled status".into();
        assert_eq!(hints(&entries), ["git diff"]);
        entries[1].cwd = Some("/elsewhere".into());
        entries[3].exit_code = Some(1);
        assert!(hints(&entries).is_empty());
        entries[3].exit_code = Some(0);
        entries[5].started_at = Some(-700000);
        assert!(hints(&entries).is_empty());
    }
}
