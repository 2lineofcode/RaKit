//! A hint that a command may destroy data, to ask before running it again.
//!
//! It reads words, not shell semantics: aliases, scripts, variables and most
//! programs' own flags are beyond it. Callers must never present a command it
//! does not flag as safe.

/// Programs that remove, overwrite or stop things whatever their arguments.
const ALWAYS: [&str; 19] = [
    "rm", "rmdir", "unlink", "shred", "dd", "truncate", "mkfs", "fdisk", "parted", "wipefs",
    "shutdown", "reboot", "halt", "poweroff", "kill", "pkill", "killall", "sudo", "doas",
];

/// Programs that are destructive only with one of these words among their arguments.
const WITH: [(&str, &[&str]); 9] = [
    (
        "git",
        &[
            "--force",
            "-f",
            "--hard",
            "--force-with-lease",
            "clean",
            "--delete",
            "-D",
            "drop",
            "restore",
        ],
    ),
    ("docker", &["rm", "rmi", "prune", "down", "kill"]),
    ("podman", &["rm", "rmi", "prune", "down", "kill"]),
    ("kubectl", &["delete", "drain"]),
    ("terraform", &["destroy", "apply"]),
    ("find", &["-delete", "-exec"]),
    ("rsync", &["--delete"]),
    ("chmod", &["-R", "--recursive"]),
    ("chown", &["-R", "--recursive"]),
];

/// Statements that change data, inside a database client's argument.
const SQL: [&str; 4] = ["drop ", "delete from ", "truncate ", "update "];

pub fn looks_destructive(command: &str) -> bool {
    let lower = command.to_lowercase();
    let database = ["psql", "mysql", "sqlite3", "mariadb"]
        .iter()
        .any(|client| lower.split_whitespace().any(|word| word == *client));
    if database && SQL.iter().any(|statement| lower.contains(statement)) {
        return true;
    }
    // Each part of a pipeline, list or substitution starts its own program.
    command
        .split(['\n', ';', '|', '&', '(', ')', '`'])
        .any(|part| {
            let mut words = part
                .split_whitespace()
                .map(|word| word.trim_matches(['\'', '"']))
                // Assignments before a program belong to its environment.
                .skip_while(|word| {
                    matches!(
                        *word,
                        "do" | "then" | "else" | "elif" | "{" | "!" | "command"
                    ) || word.contains('=') && !word.starts_with('-')
                });
            let Some(program) = words.next() else {
                return false;
            };
            let program = program.rsplit('/').next().unwrap_or(program);
            let arguments: Vec<_> = words.collect();
            ALWAYS.contains(&program)
                || program.starts_with("mkfs.")
                || matches!(program, "xargs" | "env" | "nohup" | "time")
                    && arguments.iter().any(|word| ALWAYS.contains(word))
                || WITH.iter().any(|(name, risky)| {
                    *name == program && arguments.iter().any(|word| risky.contains(word))
                })
                || program == "git"
                    && arguments.first() == Some(&"checkout")
                    && arguments.iter().any(|word| matches!(*word, "." | "--"))
        })
        || overwrites(command)
}

/// A `>` that replaces a file; `>>`, `2>&1` and `/dev/null` do not.
fn overwrites(command: &str) -> bool {
    let bytes = command.as_bytes();
    let mut quote = None;
    for (at, &byte) in bytes.iter().enumerate() {
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if matches!(byte, b'\'' | b'"') => quote = Some(byte),
            None if byte == b'>'
                && bytes.get(at + 1) != Some(&b'>')
                && !matches!(
                    at.checked_sub(1).map(|at| bytes[at]),
                    Some(b'>' | b'=' | b'-')
                ) =>
            {
                let target = command[at + 1..].trim_start_matches('|').trim_start();
                if !target.starts_with('&') && !target.starts_with("/dev/null") {
                    return true;
                }
            }
            None => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::looks_destructive;

    #[test]
    fn flags_common_destructive_commands_and_leaves_ordinary_ones() {
        for command in [
            "rm -rf build",
            "cd x && rm file",
            "/bin/rm file",
            "FOO=1 rm file",
            "ls | xargs rm",
            "git reset --hard HEAD~1",
            "git push -f origin main",
            "git clean -fdx",
            "docker system prune -a",
            "kubectl delete pod api",
            "find . -name '*.o' -delete",
            "psql -c 'DROP TABLE users'",
            "echo hi > notes.txt",
            "for f in *.log; do rm \"$f\"; done",
            "if true; then rm a; fi",
            "{ rm a; }",
            "git checkout -- .",
            "git checkout .",
            "sudo make install",
        ] {
            assert!(looks_destructive(command), "{command}");
        }
        for command in [
            "ls -la",
            "git status",
            "git push origin main",
            "git checkout main",
            "make test 2>&1 | tee log",
            "echo hi >> notes.txt",
            "cargo build > /dev/null",
            "grep -- '->' src",
            "node -e 'a => a'",
            "docker ps",
            "npm run format",
            "psql -c 'select 1'",
        ] {
            assert!(!looks_destructive(command), "{command}");
        }
    }
}
