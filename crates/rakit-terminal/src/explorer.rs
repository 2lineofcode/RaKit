use std::{
    fs,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
};

const LIMIT: usize = 500;
const TEXT_LIMIT: usize = 64 * 1024;

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub symlink: bool,
}

pub struct Directory {
    pub entries: Vec<Entry>,
    pub limited: bool,
}

pub struct Preview {
    pub text: String,
    pub truncated: bool,
}

fn validate(cwd: &str, path: &str) -> Result<(), String> {
    for value in [cwd, path] {
        if value.len() > 8192
            || !Path::new(value).is_absolute()
            || value.chars().any(char::is_control)
            || Path::new(value)
                .components()
                .any(|part| matches!(part, Component::ParentDir))
        {
            return Err("Invalid Explorer path.".into());
        }
    }
    if !Path::new(path).starts_with(cwd) {
        return Err("Explorer path is outside the current folder.".into());
    }
    Ok(())
}
fn local_path(cwd: &str, path: &str) -> Result<PathBuf, String> {
    validate(cwd, path)?;
    // Symlinks are visible but never traversed by the tree or preview.
    let root = fs::canonicalize(cwd).map_err(|_| "Explorer folder is unavailable.")?;
    let target = fs::canonicalize(path).map_err(|_| "Explorer path is unavailable.")?;
    if !target.starts_with(&root)
        || fs::symlink_metadata(path)
            .map_err(|_| "Explorer path is unavailable.")?
            .file_type()
            .is_symlink()
    {
        return Err("Symlink preview and traversal are unavailable.".into());
    }
    Ok(target)
}
fn sorted(mut directory: Directory) -> Directory {
    directory
        .entries
        .sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase(), entry.name.clone()));
    directory
}
pub fn list(cwd: &str, path: &str) -> Result<Directory, String> {
    let directory = local_path(cwd, path)?;
    let mut result = Directory {
        entries: vec![],
        limited: false,
    };
    for (scanned, entry) in fs::read_dir(directory)
        .map_err(|_| "Unable to read Explorer folder.")?
        .enumerate()
    {
        if scanned >= 3000 {
            result.limited = true;
            break;
        }
        if result.entries.len() == LIMIT {
            result.limited = true;
            break;
        }
        let entry = entry.map_err(|_| "Unable to read Explorer folder.")?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            result.limited = true;
            continue;
        };
        if name.len() > 1024 || name.chars().any(char::is_control) {
            result.limited = true;
            continue;
        }
        let kind = entry
            .file_type()
            .map_err(|_| "Unable to read Explorer folder.")?;
        result.entries.push(Entry {
            path: Path::new(path).join(&name).to_string_lossy().into_owned(),
            name,
            is_dir: kind.is_dir(),
            symlink: kind.is_symlink(),
        });
    }
    Ok(sorted(result))
}

fn local_preview_bytes(cwd: &str, path: &str, limit: usize) -> Result<Vec<u8>, String> {
    let path = local_path(cwd, path)?;
    if !fs::metadata(&path)
        .map_err(|_| "Unable to read file preview.")?
        .is_file()
    {
        return Err("Only regular files can be previewed.".into());
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| "Unable to read file preview.")?;
    if !file
        .metadata()
        .map_err(|_| "Unable to read file preview.")?
        .is_file()
    {
        return Err("Only regular files can be previewed.".into());
    }
    let mut bytes = vec![];
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Unable to read file preview.")?;
    Ok(bytes)
}

pub fn preview(cwd: &str, path: &str) -> Result<Preview, String> {
    let mut bytes = local_preview_bytes(cwd, path, TEXT_LIMIT)?;
    let truncated = bytes.len() > TEXT_LIMIT;
    bytes.truncate(TEXT_LIMIT);
    if bytes.contains(&0) {
        return Err("This file is not a text document.".into());
    }
    let mut text = String::from_utf8(bytes)
        .or_else(|err| {
            let utf8 = err.utf8_error();
            if truncated && utf8.error_len().is_none() {
                String::from_utf8(err.into_bytes()[..utf8.valid_up_to()].to_vec())
            } else {
                Err(err)
            }
        })
        .map_err(|_| "This file is not a UTF-8 text document.")?;
    text = text.replace("\r\n", "\n");
    Ok(Preview { text, truncated })
}
