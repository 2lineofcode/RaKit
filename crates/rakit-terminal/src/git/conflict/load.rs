use super::{
    AtomicBool, Conflict, Document, FILE_LIMIT, Form, Kind, LINE_LIMIT, OnDisk, Snapshot, Stage,
    TEXT_LIMIT, UNREADABLE, Version, Why, git, line,
    merge::{merge_file, rebuild, unlabeled},
    repository::{head, operation_state, parse_stages, sides, stages},
    worktree::on_disk,
};
use crate::git::conflict_text::marked;
use std::path::Path;

fn text_of(bytes: Vec<u8>) -> Version {
    if bytes.len() > TEXT_LIMIT {
        return Version::TooLarge;
    }
    match String::from_utf8(bytes) {
        Ok(text) if text.contains('\0') => Version::Binary,
        Ok(text) if text.split('\n').count() > LINE_LIMIT => Version::TooLarge,
        Ok(text) => Version::Text(text),
        Err(_) => Version::Binary,
    }
}

/// A stage as it would be checked out: line endings and filters applied.
pub(super) fn contents(
    root: &str,
    path: &str,
    oid: &str,
    limit: usize,
    stop: &AtomicBool,
) -> Result<Vec<u8>, String> {
    git(
        root,
        &["cat-file", "--filters", &format!("--path={path}"), oid],
        limit,
        stop,
    )
}

fn version(
    root: &str,
    path: &str,
    stage: Option<&Stage>,
    stop: &AtomicBool,
) -> Result<Version, String> {
    let Some(stage) = stage else {
        return Ok(Version::Missing);
    };
    match stage.mode {
        0o160000 => return Ok(Version::Submodule),
        0o120000 => return Ok(Version::Link),
        _ => {}
    }
    let size = line(root, &["cat-file", "-s", &stage.oid], stop)
        .and_then(|size| size.parse::<usize>().ok())
        .ok_or(UNREADABLE)?;
    if size > TEXT_LIMIT {
        return Ok(Version::TooLarge);
    }
    Ok(text_of(contents(root, path, &stage.oid, FILE_LIMIT, stop)?))
}

pub fn load(cwd: &str, path: &str, stop: &AtomicBool) -> Result<Conflict, String> {
    crate::git::directory(cwd)?;
    if !crate::git::valid_path(path) {
        return Err("Unsupported Git file path.".into());
    }
    let root = crate::git::root(crate::git::Repository::Local(cwd), stop)?;
    let snapshot_stages = stages(&root, path, stop)?;
    let stages = parse_stages(&snapshot_stages, path)?;
    let kind = match stages.each_ref().map(Option::is_some) {
        [true, true, true] => Kind::BothModified,
        [false, true, true] => Kind::BothAdded,
        [true, false, true] => Kind::DeletedByCurrent,
        [true, true, false] => Kind::DeletedByIncoming,
        [true, false, false] => Kind::BothDeleted,
        [false, true, false] => Kind::AddedByCurrent,
        [false, false, true] => Kind::AddedByIncoming,
        [false, false, false] => {
            return Err("Git changes have changed. Refresh the list.".into());
        }
    };
    let snapshot_head = head(&root, stop);
    let operation = operation_state(&root, stop)?;
    let sides = sides(&root, stop)?;
    let (file, bytes) = on_disk(&root, path)?;
    let mut versions = [Version::Missing, Version::Missing, Version::Missing];
    for (slot, stage) in stages.iter().enumerate() {
        versions[slot] = version(&root, path, stage.as_ref(), stop)?;
    }
    let working = match file {
        OnDisk::File { .. } => match text_of(bytes) {
            Version::Text(text) => Some(text),
            _ => None,
        },
        _ => None,
    };
    let has = |wanted: &Version| versions.iter().any(|version| version == wanted);
    let text_kind = matches!(kind, Kind::BothModified | Kind::BothAdded);
    let form = if has(&Version::Submodule) {
        Form::Unsupported(Why::Submodule)
    } else if has(&Version::Link) {
        Form::Unsupported(Why::Link)
    } else if file == OnDisk::Other {
        // Includes a file too large to read and a folder in the file's place.
        match std::fs::symlink_metadata(Path::new(&root).join(path)) {
            Ok(meta) if meta.is_file() && meta.len() > FILE_LIMIT as u64 => {
                Form::Unsupported(Why::TooLarge)
            }
            _ => Form::Unsupported(Why::NotAFile),
        }
    } else if !text_kind
        || has(&Version::Binary)
        || has(&Version::TooLarge)
        || (file != OnDisk::Missing && working.is_none())
    {
        Form::Choose
    } else {
        Form::Text
    };
    let mut result = Document::default();
    let mut rebuilt = None;
    // Whether the file is what Git's merge of these versions would write.
    let mut edited = !matches!(file, OnDisk::Missing);
    let texts = versions.each_ref().map(|version| match version {
        Version::Text(text) => Some(text.as_str()),
        Version::Missing => Some(""),
        _ => None,
    });
    if let [Some(base), Some(ours), Some(theirs)] = texts
        && text_kind
    {
        let texts = [base, ours, theirs];
        if let Some(working) = &working {
            let found = unlabeled(working);
            for base_section in [false, true] {
                if unlabeled(&merge_file(texts, 7, base_section, stop)?) == found {
                    edited = false;
                }
            }
        }
        if form == Form::Text {
            let merged = rebuild(texts, stop)?;
            match &working {
                // Keep what is on disk: it may hold the user's own work.
                Some(working) if edited => {
                    result = Document::new(working.clone(), marked(working).unwrap_or_default());
                    rebuilt = Some(merged);
                }
                _ => result = merged,
            }
        }
    } else if let Some(working) = &working {
        edited = !versions
            .iter()
            .any(|version| matches!(version, Version::Text(text) if text == working));
    }
    // Compared as Git would store it, so binary files count as well.
    let unique = matches!(file, OnDisk::File { .. }) && {
        let stored = line(
            &root,
            &["hash-object", &format!("--path={path}"), "--", path],
            stop,
        );
        !stages
            .iter()
            .flatten()
            .any(|stage| stored.as_deref() == Some(stage.oid.as_str()))
    };
    let driver = line(&root, &["check-attr", "merge", "--", path], stop)
        .and_then(|line| line.rsplit(": ").next().map(str::to_owned))
        .is_some_and(|value| {
            !["unspecified", "set", "unset", "text", "binary", "union"].contains(&value.as_str())
        });
    Ok(Conflict {
        path: path.to_owned(),
        kind,
        sides,
        versions,
        form,
        result,
        rebuilt,
        edited,
        driver,
        working,
        stages,
        unique,
        snapshot: Snapshot {
            head: snapshot_head,
            operation,
            stages: snapshot_stages,
            file,
        },
        root,
    })
}

/// Current against incoming, whole, as a unified diff.
pub fn compare(conflict: &Conflict, stop: &AtomicBool) -> Result<String, String> {
    let [_, Some(current), Some(incoming)] = &conflict.stages else {
        return Ok(String::new());
    };
    let output = git(
        &conflict.root,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--unified=20000",
            &current.oid,
            &incoming.oid,
        ],
        4 * TEXT_LIMIT,
        stop,
    )?;
    String::from_utf8(output).map_err(|_| UNREADABLE.into())
}
