use super::{run, snapshot, valid_path};
use std::sync::atomic::AtomicBool;

pub fn inspect(cwd: &str, path: &str, group: &str, stopped: &AtomicBool) -> Result<String, String> {
    // shortcut: conflicts have no combined diff viewer; add one when conflict inspection is implemented.
    if !valid_path(path) || !["staged", "modified"].contains(&group) {
        return Err("Diff preview is unavailable for this file.".into());
    }
    let files = snapshot(cwd, stopped)?;
    let change = files
        .changes
        .iter()
        .find(|change| change.path == path && change.group == group)
        .ok_or("Git changes have changed. Refresh the list.")?;
    // Porcelain paths are repository-relative, even when the command was run in a subdirectory.
    let root = run(cwd, &["rev-parse", "--show-toplevel"], stopped)?;
    let root = root
        .strip_suffix('\n')
        .ok_or("Working directory is unavailable.")?;
    let mut args = vec![
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--unified=3",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--ignore-submodules=all",
    ];
    if group == "staged" {
        args.push("--cached");
    }
    args.extend(["--", path]);
    if group == "staged"
        && let Some(original) = &change.original
    {
        args.push(original);
    }
    run(root, &args, stopped)
}
