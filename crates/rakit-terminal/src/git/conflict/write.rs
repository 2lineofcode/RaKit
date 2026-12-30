use super::{
    AtomicBool, Conflict, FILE_LIMIT, Form, OnDisk, Pick, STALE, Snapshot, Stage, TEXT_LIMIT,
    UNREADABLE, UNSAFE, Version, WRITE, exec,
    load::contents,
    repository::{head, operation_state, stages},
    worktree::{on_disk, place},
};

/// Fails unless the repository and the file are still as `conflict` saw them.
pub fn verify(conflict: &Conflict, stop: &AtomicBool) -> Result<(), String> {
    let now = Snapshot {
        head: head(&conflict.root, stop),
        operation: operation_state(&conflict.root, stop)?,
        stages: stages(&conflict.root, &conflict.path, stop)?,
        file: on_disk(&conflict.root, &conflict.path)?.0,
    };
    if now != conflict.snapshot {
        return Err(STALE.into());
    }
    Ok(())
}

/// `text` with the line endings of the file it replaces. Mixed endings stay as typed.
fn with_endings(text: &str, like: &str) -> String {
    let crlf = like.matches("\r\n").count();
    let lf = like.matches('\n').count();
    if lf > 0 && crlf == lf {
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else if crlf == 0 && lf > 0 {
        text.replace("\r\n", "\n")
    } else {
        text.to_owned()
    }
}

/// The mode for a file that is not on disk yet.
fn new_mode(stage: Option<&Stage>) -> u32 {
    if stage.is_some_and(|stage| stage.mode & 0o111 != 0) {
        0o755
    } else {
        0o644
    }
}

/// Write the edited result over the file, without staging it.
pub fn save(conflict: &mut Conflict, text: &str, stop: &AtomicBool) -> Result<(), String> {
    if conflict.form != Form::Text {
        return Err("This conflict cannot be edited as text.".into());
    }
    if text.len() > TEXT_LIMIT * 2 {
        return Err("The resolved file is too large to save here.".into());
    }
    verify(conflict, stop)?;
    let like = conflict
        .working
        .as_deref()
        .or(match &conflict.versions[1] {
            Version::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .unwrap_or_default();
    let text = with_endings(text, like);
    let place = place(&conflict.root, &conflict.path, true)?.ok_or(WRITE)?;
    let mode = match conflict.snapshot.file {
        OnDisk::File { mode, .. } => mode,
        _ => new_mode(conflict.stages[1].as_ref()),
    };
    conflict.snapshot.file = place.write(text.as_bytes(), mode, conflict.snapshot.file)?;
    conflict.edited = true;
    conflict.working = Some(text);
    Ok(())
}

fn change_index(conflict: &Conflict, args: &[&str], stop: &AtomicBool) -> Result<(), String> {
    let failed = "The file was written, but Git could not mark it resolved. Refresh and try again.";
    let mut command = crate::git::command(&conflict.root);
    command.args(args).args(["--", &conflict.path]);
    match exec(command, 64 * 1024, stop) {
        Ok((Some(0), _)) if stages(&conflict.root, &conflict.path, stop)?.is_empty() => Ok(()),
        _ => Err(failed.into()),
    }
}

/// Stage the file as it is on disk, which marks the conflict resolved.
pub fn stage(conflict: &Conflict, stop: &AtomicBool) -> Result<(), String> {
    verify(conflict, stop)?;
    if !matches!(conflict.snapshot.file, OnDisk::File { .. }) {
        return Err(UNSAFE.into());
    }
    change_index(conflict, &["add"], stop)
}

/// Resolve with a whole version, or by deleting the file, and stage that.
pub fn take(conflict: &mut Conflict, pick: Pick, stop: &AtomicBool) -> Result<(), String> {
    if !conflict.picks().contains(&pick) {
        return Err("This resolution is not available for the conflict.".into());
    }
    let stage_of = match pick {
        Pick::Working => return stage(conflict, stop),
        Pick::Delete => {
            verify(conflict, stop)?;
            let args: &[&str] = if conflict.snapshot.file == OnDisk::Missing {
                &["rm", "--quiet", "--cached"]
            } else {
                &["rm", "--quiet", "-f"]
            };
            return change_index(conflict, args, stop);
        }
        Pick::Current => conflict.stages[1].clone(),
        Pick::Incoming => conflict.stages[2].clone(),
    }
    .ok_or(UNREADABLE)?;
    verify(conflict, stop)?;
    let bytes = contents(
        &conflict.root,
        &conflict.path,
        &stage_of.oid,
        FILE_LIMIT,
        stop,
    )?;
    let place = place(&conflict.root, &conflict.path, true)?.ok_or(WRITE)?;
    let mode = match conflict.snapshot.file {
        // Keep the other permissions; take the executable bit of the chosen side.
        OnDisk::File { mode, .. } if stage_of.mode & 0o111 != 0 => mode | ((mode & 0o444) >> 2),
        OnDisk::File { mode, .. } => mode & !0o111,
        _ => new_mode(Some(&stage_of)),
    };
    conflict.snapshot.file = place.write(&bytes, mode, conflict.snapshot.file)?;
    stage(conflict, stop)
}
