use super::RemoteTarget;
use crate::{explorer, git};
use std::sync::atomic::AtomicBool;

impl RemoteTarget {
    pub fn search_files(
        &self,
        query: &str,
        hidden: bool,
        stop: &AtomicBool,
    ) -> Result<explorer::Directory, String> {
        explorer::search_query(query)?;
        self.require_idle()?;
        let data = self.invoke(
            "bash",
            concat!(
                include_str!("../ssh-explorer-search.sh"),
                "
",
                r#"cd -- "$1" || exit 1
export LC_ALL=C
_rakit_explorer_search "$2" "$3""#
            ),
            &[&self.cwd, query, if hidden { "" } else { "visible" }],
            &[],
            false,
            stop,
        )?;
        let text = std::str::from_utf8(&data).map_err(|_| "Invalid SSH search results.")?;
        let mut entries = Vec::new();
        let mut status = None;
        for record in text.split_terminator('\x1e') {
            let (kind, value) = record
                .split_once('\x1f')
                .ok_or("Invalid SSH search result.")?;
            match kind {
                "f" if status.is_none() && entries.len() < 500 && git::valid_path(value) => {
                    entries.push(explorer::Entry {
                        name: value.to_owned(),
                        path: format!("{}/{value}", self.cwd.trim_end_matches('/')),
                        is_dir: false,
                        symlink: false,
                    });
                }
                "status" if status.is_none() && matches!(value, "0" | "1") => {
                    status = Some(value == "1");
                }
                _ => return Err("Invalid SSH search results.".into()),
            }
        }
        entries.sort_by_cached_key(|entry| (entry.name.len(), entry.name.to_ascii_lowercase()));
        Ok(explorer::Directory {
            entries,
            limited: status.ok_or("Incomplete SSH search results.")?,
        })
    }

    pub fn content_search(
        &self,
        query: &str,
        case: bool,
        regex: bool,
        hidden: bool,
        stop: &AtomicBool,
    ) -> Result<explorer::Matches, String> {
        explorer::search_query(query)?;
        if regex {
            regex::RegexBuilder::new(query)
                .size_limit(256 * 1024)
                .build()
                .map_err(|_| "Invalid or unsupported search expression.")?;
        }
        self.require_idle()?;
        let mut args = vec![
            &*self.cwd,
            query,
            if case {
                "--case-sensitive"
            } else {
                "--ignore-case"
            },
        ];
        if !regex {
            args.push("--fixed-strings");
        }
        if hidden {
            args.push("--hidden");
        }
        let data = self.invoke(
            "sh", r#"
cd -- "$1" || exit 1
query=$2
shift 2
command -v rg >/dev/null || { printf 'missing-rg'; exit 0; }
rg --json --line-buffered --no-config --no-ignore --threads 4 --max-depth 33 --max-filesize 32M --regex-size-limit 262144 --crlf --glob '!.git' --glob '!.git/**' "$@" -e "$query" -- . | head -c 250000
"#,
            &args, &[], false, stop,
        )?;
        if data == b"missing-rg" {
            return Err("Install ripgrep on the SSH host to search file contents.".into());
        }
        let mut matches = Vec::new();
        let mut limited = true;
        for line in data.split_inclusive(|byte| *byte == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            let event: serde_json::Value =
                serde_json::from_slice(line).map_err(|_| "Invalid SSH search results.")?;
            match event["type"].as_str() {
                Some("summary") => limited = false,
                Some("match") => {
                    let detail = &event["data"];
                    let Some(path) = detail["path"]["text"]
                        .as_str()
                        .and_then(|p| p.strip_prefix("./"))
                        .filter(|p| git::valid_path(p))
                    else {
                        continue;
                    };
                    let Some(line) = detail["line_number"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .filter(|n| *n != 0)
                    else {
                        continue;
                    };
                    let Some(text) = detail["lines"]["text"].as_str() else {
                        continue;
                    };
                    let hit = detail["submatches"][0]["start"]
                        .as_u64()
                        .and_then(|at| usize::try_from(at).ok())
                        .unwrap_or(0);
                    let start = text
                        .get(..hit)
                        .and_then(|prefix| prefix.char_indices().rev().nth(40))
                        .map_or(0, |(at, _)| at);
                    matches.push(explorer::ContentMatch {
                        path: format!("{}/{path}", self.cwd.trim_end_matches('/')),
                        line,
                        text: text[start..]
                            .trim_end_matches(['\r', '\n'])
                            .chars()
                            .take(160)
                            .collect(),
                    });
                    if matches.len() >= 500 {
                        break;
                    }
                }
                _ => {}
            }
        }
        Ok(explorer::Matches { matches, limited })
    }
}
