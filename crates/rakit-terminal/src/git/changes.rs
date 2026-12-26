use super::{commit, model::DiscardFile, valid_path};
use std::collections::HashSet;

pub(crate) fn payload(
    action: &str,
    files: &[DiscardFile],
    message: &str,
) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    let mut field = |text: &str| {
        data.extend_from_slice(text.as_bytes());
        data.push(0);
    };
    field(action);
    match action {
        "stage-all" | "unstage-all" if files.is_empty() && message.is_empty() => {}
        "stage" | "discard" | "stage-selected" | "unstage-selected" | "stash"
            if message.is_empty() && !files.is_empty() && files.len() <= 500 =>
        {
            if action == "stage" && files.len() != 1 {
                return Err("Invalid Git changes request.".into());
            }
            let mut seen = HashSet::new();
            for file in files {
                let valid_group = match action {
                    "stage" => matches!(file.group.as_str(), "modified" | "untracked" | "staged"),
                    "unstage-selected" => file.group == "staged",
                    _ => matches!(file.group.as_str(), "modified" | "untracked"),
                };
                if !valid_path(&file.path) || !seen.insert(&file.path) || !valid_group {
                    return Err("Invalid Git changes request.".into());
                }
                field(&file.group);
                field(&file.path);
            }
        }
        "commit" if files.is_empty() => {
            commit::validate_message(message)?;
            field(message);
        }
        _ => return Err("Invalid Git changes request.".into()),
    }
    if data.len() > 65536 {
        return Err("Too many Git changes to update at once.".into());
    }
    Ok(data)
}

pub(crate) fn result(text: &str, action: &str) -> Result<(), String> {
    let error = match text.trim_end().strip_prefix("changes-v1\n") {
        Some("ok") => return Ok(()),
        Some("invalid") if !matches!(action, "stage-selected" | "unstage-selected" | "stash") => {
            "Invalid Git changes request."
        }
        Some("limit") => "Too many Git changes to update at once.",
        Some("stale") => "Git changes have changed. Refresh the list.",
        Some("message") => "Enter a commit message up to 8 KiB.",
        Some("staged") => "Stage changes before committing.",
        Some("stash-index") => "Unstage changes before stashing selected files.",
        Some("conflicts") => "Resolve Git conflicts before committing.",
        Some("directory") => "Git changes are unavailable for directories or submodules.",
        Some("failed") if action == "commit" => {
            "Git commit failed. Check your Git identity, hooks and signing, then refresh before trying again."
        }
        Some("failed") if action == "discard" => "Unable to discard Git changes. Refresh the list.",
        Some("failed") if action == "stash" => {
            "Unable to stash selected files. Check Changes and Stashes before trying again."
        }
        Some("failed") => "Unable to change Git staging. Refresh before trying again.",
        _ => {
            "Git changes did not finish normally. Inspect Changes and reconnect older SSH sessions before trying again."
        }
    };
    Err(error.into())
}

#[cfg(test)]
#[path = "tests/changes.rs"]
mod ported_tests;
