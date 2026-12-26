use super::{command, snapshot};
use std::{sync::atomic::AtomicBool, time::Duration};

pub fn validate_message(message: &str) -> Result<(), String> {
    if message.trim().is_empty()
        || message.len() > 8192
        || message
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err("Enter a commit message up to 8 KiB.".into());
    }
    Ok(())
}

pub fn commit(cwd: &str, message: &str, stopped: &AtomicBool) -> Result<(), String> {
    validate_message(message)?;
    let status = snapshot(cwd, stopped)?;
    if status.changes.iter().any(|file| file.group == "conflicts") {
        return Err("Resolve Git conflicts before committing.".into());
    }
    if !status.changes.iter().any(|file| file.group == "staged") {
        return Err("Stage changes before committing.".into());
    }
    let mut command = command(cwd);
    // Keep configured hooks/signing; never stage files, amend, or retry a commit.
    command.args([
        "commit",
        "--quiet",
        "--cleanup=verbatim",
        "--message",
        message,
    ]);
    let output = crate::process_wait::run_prepared(command, stopped, Duration::from_secs(60))
        .map_err(
            |_| "Git commit did not finish normally. Check the repository before trying again.",
        )?;
    if !output.success {
        return Err("Git commit failed. Check your Git identity, hooks and signing, then refresh before trying again.".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "tests/commit.rs"]
mod ported_tests;
