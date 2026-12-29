//! Saved commands, argument templates, and palette recents in the RaKit tables.

use crate::{DataDir, layout};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const LIMIT: i64 = 200;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SavedCommand {
    pub id: Option<i64>,
    pub name: String,
    pub command: String,
    pub template: bool,
    pub arguments: Vec<Argument>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Argument {
    pub name: String,
    pub default_value: String,
    pub required: bool,
}

struct Occurrence {
    name: String,
    from: usize,
    to: usize,
    quote: &'static str,
}

pub struct Template {
    pub names: Vec<String>,
    occurrences: Vec<Occurrence>,
}

fn argument_name(name: &str) -> bool {
    name.len() <= 64
        && name
            .bytes()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// A bounded template lexer, not a shell interpreter. Ambiguous contexts are rejected.
pub fn parse_template(command: &str) -> Result<Template, &'static str> {
    const BAD_NAME: &str = "Use argument names like {{branch}} (letters, digits and underscores).";
    const UNSUPPORTED: &str =
        "Argument templates do not support substitutions, heredocs or arithmetic.";
    let mut template = Template {
        names: Vec::new(),
        occurrences: Vec::new(),
    };
    if !command.contains("{{") {
        return Ok(template);
    }
    if command.len() > 8192 {
        return Err("Command template exceeds 8 KiB.");
    }
    let bytes = command.as_bytes();
    let (mut quote, mut boundary, mut at) = (0u8, true, 0);
    while at < bytes.len() {
        let c = bytes[at];
        let pair = bytes.get(at..at + 2).unwrap_or_default();
        if pair == b"{{" {
            let end = command[at + 2..].find("}}").ok_or(BAD_NAME)? + at + 2;
            let name = command[at + 2..end].trim();
            if !argument_name(name) {
                return Err(BAD_NAME);
            }
            if !template.names.iter().any(|item| item == name) {
                template.names.push(name.to_owned());
            }
            template.occurrences.push(Occurrence {
                name: name.to_owned(),
                from: at,
                to: end + 2,
                quote: match quote {
                    b'\'' => "'",
                    b'"' => "\"",
                    _ => "",
                },
            });
            if template.names.len() > 32 || template.occurrences.len() > 256 {
                return Err("Use at most 32 arguments and 256 placeholders.");
            }
            at = end + 2;
            boundary = false;
            continue;
        }
        if c == b'\\' && quote != b'\'' {
            if bytes.get(at + 1..at + 3) == Some(b"{{") {
                return Err("Disable template arguments to save literal {{braces}}.");
            }
            at += 2;
            continue;
        }
        if quote == b'\'' {
            if c == quote {
                quote = 0;
            }
            at += 1;
            continue;
        }
        let next = bytes.get(at + 1).copied().unwrap_or(0);
        if c == b'`'
            || (c == b'$' && b"({['\"".contains(&next))
            || (quote == 0 && [&b"<<"[..], b"<(", b">(", b"(("].contains(&pair))
        {
            return Err(UNSUPPORTED);
        }
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
            at += 1;
            continue;
        }
        if c == b'#' && boundary {
            let end = command[at..]
                .find('\n')
                .map_or(bytes.len(), |found| at + found);
            if command[at..end].contains("{{") {
                return Err("Move argument placeholders out of shell comments.");
            }
            at = end + 1;
            boundary = true;
            continue;
        }
        if c == b'\'' || c == b'"' {
            quote = c;
        }
        boundary = c.is_ascii_whitespace() || b";|&()<>".contains(&c);
        at += 1;
    }
    if quote != 0 {
        return Err("Close shell quotes before saving an argument template.");
    }
    Ok(template)
}

/// Keep the definitions that still have a placeholder and add the new ones.
pub fn template_arguments(template: &Template, previous: &[Argument]) -> Vec<Argument> {
    template
        .names
        .iter()
        .map(|name| {
            previous
                .iter()
                .find(|argument| &argument.name == name)
                .cloned()
                .unwrap_or_else(|| Argument {
                    name: name.clone(),
                    default_value: String::new(),
                    required: true,
                })
        })
        .collect()
}

/// Insert every value as a quoted shell literal.
pub fn expand(
    command: &str,
    arguments: &[Argument],
    values: &HashMap<String, String>,
) -> Result<String, &'static str> {
    let template = parse_template(command)?;
    if !template
        .names
        .iter()
        .eq(arguments.iter().map(|argument| &argument.name))
    {
        return Err("Argument definitions do not match the command. Edit the saved command.");
    }
    for argument in arguments {
        let value = values.get(&argument.name);
        if value.is_none_or(|value| argument.required && value.is_empty()) {
            return Err("Fill in all required arguments.");
        }
        if value.is_some_and(|value| value.len() > 4096 || value.chars().any(char::is_control)) {
            return Err("Argument values must be plain text up to 4 KiB.");
        }
    }
    let (mut expanded, mut at) = (String::new(), 0);
    for occurrence in &template.occurrences {
        let value = values[&occurrence.name].replace('\'', "'\\''");
        // Close and reopen the surrounding quote so the value stays literal.
        expanded.push_str(&command[at..occurrence.from]);
        expanded.push_str(&format!(
            "{quote}'{value}'{quote}",
            quote = occurrence.quote
        ));
        at = occurrence.to;
    }
    expanded.push_str(&command[at..]);
    if expanded.len() > 65535 {
        return Err("Expanded command exceeds 64 KiB.");
    }
    Ok(expanded)
}

impl SavedCommand {
    pub fn validate(&self) -> Result<(), &'static str> {
        const DEFINITIONS: &str = "Invalid argument definitions.";
        if self.id.is_some_and(|id| id <= 0)
            || self.name.trim().is_empty()
            || self.name.len() > 128
            || self.name.chars().any(char::is_control)
            || self.command.trim().is_empty()
            || self.command.len() > 8192
            || self
                .command
                .chars()
                .any(|c| c.is_control() && c != '\n' && c != '\t')
        {
            return Err("Enter a name (128 bytes maximum) and command (8 KiB maximum).");
        }
        if serde_json::to_vec(&self.arguments)
            .map_err(|_| DEFINITIONS)?
            .len()
            > 16384
        {
            return Err("Argument definitions exceed 16 KiB.");
        }
        if !self.template {
            return if self.arguments.is_empty() {
                Ok(())
            } else {
                Err(DEFINITIONS)
            };
        }
        let template = parse_template(&self.command)?;
        let matches = template
            .names
            .iter()
            .eq(self.arguments.iter().map(|argument| &argument.name));
        if !matches
            || self.arguments.iter().any(|argument| {
                argument.default_value.len() > 4096
                    || argument.default_value.chars().any(char::is_control)
            })
        {
            return Err(DEFINITIONS);
        }
        Ok(())
    }
}

pub fn load(data: &DataDir) -> Result<Vec<SavedCommand>, &'static str> {
    const FAILED: &str = "Unable to load saved commands.";
    let Some(connection) = layout::open_read(data)? else {
        return Ok(Vec::new());
    };
    let mut statement = connection
        .prepare("SELECT id,name,command,template,arguments_json FROM saved_commands ORDER BY name COLLATE NOCASE,id LIMIT 200")
        .map_err(|_| FAILED)?;
    let rows = statement
        .query_map([], |row| {
            let arguments: String = row.get(4)?;
            Ok(SavedCommand {
                id: Some(row.get(0)?),
                name: row.get(1)?,
                command: row.get(2)?,
                template: row.get(3)?,
                arguments: serde_json::from_str(&arguments).unwrap_or_default(),
            })
        })
        .map_err(|_| FAILED)?;
    Ok(rows
        .filter_map(Result::ok)
        .filter(|entry| entry.validate().is_ok())
        .collect())
}

pub fn save(data: &DataDir, entry: &SavedCommand) -> Result<(), &'static str> {
    const FAILED: &str = "Unable to save command.";
    entry.validate()?;
    let arguments = serde_json::to_string(&entry.arguments).map_err(|_| FAILED)?;
    let mut connection = layout::open(data)?;
    let transaction = connection.transaction().map_err(|_| FAILED)?;
    if let Some(id) = entry.id {
        let changed = transaction
            .execute(
                "UPDATE saved_commands SET name=?1,command=?2,template=?4,arguments_json=?5 WHERE id=?3",
                params![entry.name.trim(), entry.command, id, entry.template, arguments],
            )
            .map_err(|_| FAILED)?;
        if changed != 1 {
            return Err("Saved command no longer exists.");
        }
    } else {
        let count: i64 = transaction
            .query_row("SELECT count(*) FROM saved_commands", [], |row| row.get(0))
            .map_err(|_| FAILED)?;
        if count >= LIMIT {
            return Err("Saved command limit reached (200).");
        }
        transaction
            .execute(
                "INSERT INTO saved_commands(name,command,template,arguments_json) VALUES (?1,?2,?3,?4)",
                params![entry.name.trim(), entry.command, entry.template, arguments],
            )
            .map_err(|_| FAILED)?;
    }
    transaction.commit().map_err(|_| FAILED)
}

pub fn delete(data: &DataDir, id: i64) -> Result<(), &'static str> {
    const FAILED: &str = "Unable to delete saved command.";
    let mut connection = layout::open(data)?;
    let transaction = connection.transaction().map_err(|_| FAILED)?;
    transaction
        .execute("DELETE FROM saved_commands WHERE id=?1", [id])
        .and_then(|_| {
            transaction.execute(
                "DELETE FROM palette_recents WHERE target=?1",
                [format!("command:{id}")],
            )
        })
        .map_err(|_| FAILED)?;
    transaction.commit().map_err(|_| FAILED)
}

/// Targets RaKit also accepts; anything else is not recorded.
pub fn recordable(target: &str) -> bool {
    let page = matches!(
        target,
        "action:new-note"
            | "action:new-ssh"
            | "action:git-changes"
            | "themes"
            | "background-animation"
            | "page:terminal"
            | "page:notes"
            | "page:ssh"
            | "page:database"
            | "page:system-monitor"
            | "page:docker"
            | "page:settings"
            | "page:ping"
            | "page:trace"
            | "page:scan"
            | "page:ipscan"
            | "page:ports"
    );
    let item = target.split_once(':').is_some_and(|(kind, id)| match kind {
        "ssh" | "command" | "database" => id
            .parse::<i64>()
            .is_ok_and(|number| number > 0 && number.to_string() == id),
        // Notes are files here and have no number; RaKit ignores keys it cannot match.
        "note" => !id.is_empty(),
        _ => false,
    });
    target.len() <= 64 && (page || item)
}

pub fn recents(data: &DataDir) -> Vec<String> {
    let Ok(Some(connection)) = layout::open_read(data) else {
        return Vec::new();
    };
    connection
        .prepare("SELECT target FROM palette_recents ORDER BY id DESC LIMIT 5")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()
        })
        .unwrap_or_default()
}

pub fn record_recent(data: &DataDir, target: &str) -> Result<(), &'static str> {
    const FAILED: &str = "Unable to save recent actions.";
    if !recordable(target) {
        return Ok(());
    }
    let mut connection = layout::open(data)?;
    let transaction = connection.transaction().map_err(|_| FAILED)?;
    transaction
        .execute("DELETE FROM palette_recents WHERE target=?1", [target])
        .and_then(|_| {
            transaction.execute("INSERT INTO palette_recents(target) VALUES (?1)", [target])
        })
        .and_then(|_| {
            transaction.execute(
                "DELETE FROM palette_recents WHERE id NOT IN (SELECT id FROM palette_recents ORDER BY id DESC LIMIT 5)",
                [],
            )
        })
        .map_err(|_| FAILED)?;
    transaction.commit().map_err(|_| FAILED)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults(command: &str) -> Vec<Argument> {
        template_arguments(&parse_template(command).unwrap(), &[])
    }

    fn values(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect()
    }

    #[test]
    fn template_variables_keep_first_use_order_and_definitions() {
        let parsed = parse_template("git {{action}} -- {{branch}} {{branch}}").unwrap();
        assert_eq!(parsed.names, ["action", "branch"]);
        assert_eq!(parsed.occurrences.len(), 3);
        assert_eq!(
            parse_template("echo {{ branch }}").unwrap().names,
            ["branch"]
        );
        let previous = |name: &str, default: &str, required| Argument {
            name: name.into(),
            default_value: default.into(),
            required,
        };
        let kept = template_arguments(
            &parsed,
            &[
                previous("branch", "main", false),
                previous("gone", "unused", true),
            ],
        );
        assert_eq!(kept.len(), 2);
        assert!(kept[0].required && kept[0].default_value.is_empty());
        assert!(!kept[1].required && kept[1].default_value == "main");
        for bad in [
            "echo {{bad-name}}",
            "echo {{1bad}}",
            "echo {{unfinished",
            "echo {{}}",
            "echo '{{name}}",
            "echo # {{comment}}",
            "echo \\{{name}}",
        ] {
            assert!(parse_template(bad).is_err(), "{bad}");
        }
        let many: Vec<_> = (0..33).map(|at| format!("{{{{a{at}}}}}")).collect();
        assert!(parse_template(&many.join(" ")).is_err());
        assert!(parse_template(&"{{a}}".repeat(257)).is_err());
    }

    #[test]
    fn expansion_validates_values_and_bounds() {
        let command = "echo {{name}} {{optional}}";
        let mut arguments = defaults(command);
        arguments[1].required = false;
        let expand_with = |pairs: &[(&str, &str)]| expand(command, &arguments, &values(pairs));
        assert!(expand_with(&[("name", ""), ("optional", "")]).is_err());
        assert!(expand_with(&[("name", "yes")]).is_err());
        assert_eq!(
            expand_with(&[("name", "yes"), ("optional", "")]).unwrap(),
            "echo 'yes' ''"
        );
        assert!(expand(command, &[], &HashMap::new()).is_err());
        let long = "\u{65e5}".repeat(1366);
        for value in ["a\n", "a\t", "a\0", "a\x1b", &long] {
            assert!(expand_with(&[("name", value), ("optional", "")]).is_err());
        }
        let repeated = format!("echo {}", ["{{name}}"; 100].join(" "));
        let filled = values(&[("name", &"x".repeat(4096))]);
        assert!(expand(&repeated, &defaults(&repeated), &filled).is_err());
    }

    #[test]
    fn argument_values_stay_literal_in_real_shells() {
        let directory = tempfile::tempdir().unwrap();
        let command = "printf '%s\\0' {{value}} 'single:{{value}}' \"double:{{value}}\" \
            $RKT_FIXTURE{{value}} \"$RKT_FIXTURE{{value}}\" --key={{value}} | /bin/cat";
        for value in [
            "plain",
            "space name",
            "a'b",
            "a\"b",
            "$(printf injected)",
            "`printf injected`",
            "; printf injected #",
            "*?[x]",
            "\u{65e5}\u{672c}\u{1f600}",
            "{{other}}",
            "$HOME!\\end",
        ] {
            let expanded =
                expand(command, &defaults(command), &values(&[("value", value)])).unwrap();
            let expected = [
                value.to_owned(),
                format!("single:{value}"),
                format!("double:{value}"),
                format!("prefix{value}"),
                format!("prefix{value}"),
                format!("--key={value}"),
            ];
            for (shell, flags) in [
                ("/bin/bash", &["--noprofile", "--norc", "-c"][..]),
                ("/bin/zsh", &["-f", "-c"][..]),
            ] {
                let output = std::process::Command::new(shell)
                    .args(flags)
                    .arg(&expanded)
                    .env_clear()
                    .env("PATH", "/usr/bin:/bin")
                    .env("ZDOTDIR", directory.path())
                    .env("RKT_FIXTURE", "prefix")
                    .output()
                    .unwrap();
                assert!(output.status.success(), "{shell}: {expanded}");
                let text = String::from_utf8(output.stdout).unwrap();
                let printed: Vec<_> = text.split_terminator('\0').collect();
                assert_eq!(printed, expected, "{shell}");
            }
        }
    }

    #[test]
    fn complex_syntax_is_rejected_only_for_templates() {
        for syntax in [
            "$(date)",
            "${HOME}",
            "$[1+1]",
            "$'ansi'",
            "`date`",
            "<(echo a)",
            "(( 1 ))",
            "<<EOF\nx\nEOF",
        ] {
            assert!(
                parse_template(&format!("echo {{{{name}}}} {syntax}")).is_err(),
                "{syntax}"
            );
        }
        assert!(parse_template("echo $(date)").unwrap().names.is_empty());
    }

    #[test]
    fn saved_commands_and_recents_round_trip_in_a_profile() {
        let profile = tempfile::tempdir().unwrap();
        let data = DataDir::new(profile.path(), Some(profile.path())).unwrap();
        assert!(load(&data).unwrap().is_empty());
        let entry = SavedCommand {
            name: " Switch ".into(),
            command: "git switch {{branch}}".into(),
            template: true,
            arguments: defaults("git switch {{branch}}"),
            ..SavedCommand::default()
        };
        save(&data, &entry).unwrap();
        let stored = load(&data).unwrap().remove(0);
        assert_eq!(stored.name, "Switch");
        assert_eq!(stored.arguments[0].name, "branch");
        let id = stored.id.unwrap();
        assert!(
            save(
                &data,
                &SavedCommand {
                    id: Some(id + 1),
                    ..stored.clone()
                }
            )
            .is_err()
        );

        let targets = [
            format!("command:{id}"),
            "ssh:2".into(),
            "page:notes".into(),
            "action:new-note".into(),
            "note:Work/Plan".into(),
            "database:3".into(),
        ];
        for target in &targets {
            record_recent(&data, target).unwrap();
        }
        record_recent(&data, "ssh:2").unwrap();
        for ignored in ["file:/tmp/x", "setting:a/b/c", "command:0", "ssh:02"] {
            record_recent(&data, ignored).unwrap();
        }
        assert_eq!(
            recents(&data),
            [
                "ssh:2",
                "database:3",
                "note:Work/Plan",
                "action:new-note",
                "page:notes"
            ]
        );
        record_recent(&data, &targets[0]).unwrap();
        delete(&data, id).unwrap();
        assert!(load(&data).unwrap().is_empty());
        assert!(!recents(&data).contains(&targets[0]));
        for index in 0..LIMIT {
            let entry = SavedCommand {
                name: index.to_string(),
                command: "true".into(),
                ..SavedCommand::default()
            };
            save(&data, &entry).unwrap();
        }
        assert!(
            save(
                &data,
                &SavedCommand {
                    name: "over".into(),
                    command: "true".into(),
                    ..SavedCommand::default()
                }
            )
            .is_err()
        );
    }
}
