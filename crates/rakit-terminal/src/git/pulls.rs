use serde::{Deserialize, Serialize};
use std::{process::Command, sync::atomic::AtomicBool, time::Duration};
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Pull {
    pub number: u32,
    pub title: String,
    pub state: String,
    pub is_draft: bool,
    pub author: Option<Author>,
    pub head_ref_name: String,
    pub base_ref_name: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub changed_files: usize,
}
#[derive(Debug, Deserialize, Serialize)]
pub struct Author {
    pub login: String,
}
#[derive(Debug, Deserialize, Serialize)]
pub struct File {
    pub filename: String,
    pub status: String,
    pub patch: Option<String>,
}
#[derive(Serialize)]
pub struct Detail {
    pub pull: Pull,
    pub files: Vec<File>,
}
pub fn repository(text: &str) -> Result<String, String> {
    let text = text.trim();
    let path = text
        .strip_prefix("git@github.com:")
        .or_else(|| text.strip_prefix("https://github.com/"))
        .or_else(|| text.strip_prefix("ssh://git@github.com/"))
        .ok_or("Pull Requests supports GitHub remotes only.")?;
    let path = path.strip_suffix(".git").unwrap_or(path);
    let parts: Vec<_> = path.split('/').collect();
    if parts.len() != 2
        || parts.iter().any(|part| {
            part.is_empty()
                || part.len() > 100
                || matches!(*part, "." | "..")
                || !part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        })
    {
        return Err("Unsupported GitHub repository URL.".into());
    }
    Ok(path.into())
}
pub fn remote_repository(text: &str) -> Result<String, String> {
    if text.len() > 256 * 1024 {
        return Err("Unsupported GitHub repository URL.".into());
    }
    let mut repositories = Vec::new();
    for line in text.lines() {
        let Some((name, rest)) = line.split_once('\t') else {
            continue;
        };
        let Some(url) = rest.strip_suffix(" (fetch)") else {
            continue;
        };
        if let Ok(repo) = repository(url) {
            if name == "origin" {
                return Ok(repo);
            }
            if !repositories.contains(&repo) {
                repositories.push(repo);
            }
        }
    }
    match repositories.len() {
        0 => Err("No GitHub remote is configured for this repository. Add one to view pull requests.".into()),
        1 => Ok(repositories.remove(0)),
        _ => Err("Multiple GitHub repositories found. Configure origin to choose the pull request repository.".into()),
    }
}
fn gh(args: &[&str], stopped: &AtomicBool) -> Result<String, String> {
    let path = ["/opt/homebrew/bin/gh", "/usr/local/bin/gh", "/usr/bin/gh"]
        .into_iter()
        .find(|path| std::path::Path::new(path).is_file())
        .ok_or("Install GitHub CLI and run gh auth login to view pull requests.")?;
    let mut command = Command::new(path);
    command
        .args(args)
        .current_dir("/")
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PAGER", "cat");
    let output = crate::process_wait::run_prepared(command, stopped, Duration::from_secs(15))
        .map_err(|_| "Pull request read failed or exceeded its limit.")?;
    if !output.success || !output.stdout_valid_utf8 {
        return Err(
            "Unable to read pull requests. Check gh auth login and repository access.".into(),
        );
    }
    Ok(output.stdout)
}
const FIELDS: &str = "number,title,state,isDraft,author,headRefName,baseRefName";
fn validate(pull: &Pull) -> Result<(), String> {
    if pull.number == 0
        || !matches!(pull.state.as_str(), "OPEN" | "CLOSED" | "MERGED")
        || pull.title.len() > 8192
        || pull.body.len() > 128 * 1024
        || pull.head_ref_name.len() > 1024
        || pull.base_ref_name.len() > 1024
    {
        return Err("Unsupported pull request data.".into());
    }
    Ok(())
}
pub fn list(repo: &str, state: &str, stopped: &AtomicBool) -> Result<Vec<Pull>, String> {
    if !matches!(state, "open" | "closed" | "merged" | "all") {
        return Err("Invalid pull request state.".into());
    }
    let text = gh(
        &[
            "pr", "list", "--repo", repo, "--state", state, "--limit", "100", "--json", FIELDS,
        ],
        stopped,
    )?;
    let pulls: Vec<Pull> =
        serde_json::from_str(&text).map_err(|_| "Unsupported pull request data.")?;
    if pulls.len() > 100 {
        return Err("Unsupported pull request data.".into());
    }
    for pull in &pulls {
        validate(pull)?;
    }
    Ok(pulls)
}
pub fn detail(repo: &str, number: u32, stopped: &AtomicBool) -> Result<Detail, String> {
    if number == 0 {
        return Err("Invalid pull request number.".into());
    }
    let number = number.to_string();
    let text = gh(
        &[
            "pr",
            "view",
            &number,
            "--repo",
            repo,
            "--json",
            &format!("{FIELDS},body,changedFiles"),
        ],
        stopped,
    )?;
    let pull: Pull = serde_json::from_str(&text).map_err(|_| "Unsupported pull request data.")?;
    validate(&pull)?;
    if pull.number.to_string() != number {
        return Err("Unsupported pull request data.".into());
    }
    // shortcut: preview at most 100 files; add API pagination for larger pull requests.
    if pull.changed_files > 100 {
        return Err("Pull request preview is limited to 100 changed files.".into());
    }
    let text = gh(
        &[
            "api",
            "--hostname",
            "github.com",
            "--method",
            "GET",
            &format!("repos/{repo}/pulls/{number}/files?per_page=100"),
        ],
        stopped,
    )?;
    let files = parse_files(&text, pull.changed_files)?;
    Ok(Detail { pull, files })
}
fn parse_files(text: &str, expected: usize) -> Result<Vec<File>, String> {
    let files: Vec<File> =
        serde_json::from_str(text).map_err(|_| "Unsupported pull request data.")?;
    if files.len() != expected
        || files.iter().any(|file| {
            !super::valid_path(&file.filename)
                || file
                    .patch
                    .as_ref()
                    .is_some_and(|patch| patch.len() > 256 * 1024)
        })
    {
        return Err(
            "Pull request files changed or exceeded the preview limit. Refresh and retry.".into(),
        );
    }
    Ok(files)
}

#[cfg(test)]
#[path = "tests/pulls.rs"]
mod ported_tests;
