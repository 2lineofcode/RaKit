use super::{
    model::{Change, Snapshot},
    run, valid_path,
};
use std::sync::atomic::AtomicBool;

pub fn parse(text: &str) -> Result<Snapshot, String> {
    let mut changes = vec![];
    let mut records = text.split_terminator('\0');
    if !text.is_empty() && !text.ends_with('\0') {
        return Err("Unsupported Git status output.".into());
    }
    while let Some(record) = records.next() {
        let bytes = record.as_bytes();
        if bytes.len() < 4 || bytes[2] != b' ' || !record.is_char_boundary(3) {
            return Err("Unsupported Git status output.".into());
        }
        let path = &record[3..];
        if !valid_path(path) {
            return Err("Unsupported Git file path.".into());
        }
        let pair = &record[..2];
        let original = if bytes[..2].contains(&b'R') || bytes[..2].contains(&b'C') {
            let original = records.next().filter(|path| valid_path(path));
            if original.is_none() {
                return Err("Unsupported Git rename output.".into());
            }
            original.map(str::to_owned)
        } else {
            None
        };
        let mut add = |group: &str, status: &str| {
            changes.push(Change {
                path: path.into(),
                group: group.into(),
                status: status.into(),
                original: original.clone(),
            })
        };
        if pair == "!!" {
            add("ignored", "Ignored");
        } else if pair == "??" {
            add("untracked", "Untracked");
        } else if ["DD", "AU", "UD", "UA", "DU", "AA", "UU"].contains(&pair) {
            add("conflicts", "Unmerged");
        } else {
            for (code, group) in [(bytes[0], "staged"), (bytes[1], "modified")] {
                let status = match code {
                    b' ' => continue,
                    b'M' => "Modified",
                    b'A' => "Added",
                    b'D' => "Deleted",
                    b'R' => "Renamed",
                    b'C' => "Copied",
                    b'T' => "Type changed",
                    _ => return Err("Unsupported Git status output.".into()),
                };
                add(group, status);
            }
        }
        if changes.len() > 500 {
            return Err("Too many Git changes to inspect.".into());
        }
    }
    Ok(Snapshot { changes })
}

pub fn snapshot(cwd: &str, stopped: &AtomicBool) -> Result<Snapshot, String> {
    parse(&run(
        cwd,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=all",
        ],
        stopped,
    )?)
}

// Git's NUL status format keeps repository-relative paths even below the root.
pub fn explorer_parse(text: &str) -> Result<Snapshot, String> {
    let (prefix, text) = text
        .split_once('\n')
        .ok_or("Unsupported Git status output.")?;
    if !prefix.is_empty() && !valid_path(prefix.trim_end_matches('/')) {
        return Err("Unsupported Git file path.".into());
    }
    let mut snapshot = parse(text)?;
    for change in &mut snapshot.changes {
        change.path = change
            .path
            .strip_prefix(prefix)
            .filter(|path| valid_path(path))
            .ok_or("Unsupported Git file path.")?
            .to_owned();
    }
    Ok(snapshot)
}

pub fn explorer(cwd: &str, stopped: &AtomicBool) -> Result<Snapshot, String> {
    let prefix = run(cwd, &["rev-parse", "--show-prefix"], stopped)?;
    let text = run(
        cwd,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignored=matching",
            "--ignore-submodules=all",
            "--",
            ".",
        ],
        stopped,
    )?;
    explorer_parse(&(prefix + &text))
}
