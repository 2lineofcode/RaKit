use super::RemoteTarget;
use crate::explorer;
use std::{path::Path, sync::atomic::AtomicBool, time::Duration};

impl RemoteTarget {
    pub fn list(&self, path: &str, stop: &AtomicBool) -> Result<explorer::Directory, String> {
        explorer::validate(&self.cwd, path)?;
        parse_directory(path, &self.read("list", &[path], stop)?)
    }

    pub fn preview(&self, path: &str, stop: &AtomicBool) -> Result<explorer::Preview, String> {
        explorer::validate(&self.cwd, path)?;
        explorer::decode_preview(self.read("preview", &[path], stop)?)
    }

    /// The bytes of a picture under the current folder.
    pub fn image(&self, path: &str, stop: &AtomicBool) -> Result<Vec<u8>, String> {
        const LIMIT: usize = 8 * 1024 * 1024;
        explorer::validate(&self.cwd, path)?;
        let params = ["image", &self.cwd, path];
        let bytes = self.invoke_within(
            "sh",
            include_str!("../ssh-read-only.sh"),
            &params,
            &[],
            false,
            stop,
            (LIMIT + 1, Duration::from_secs(60)),
        )?;
        if bytes.len() > LIMIT {
            return Err("Pictures over SSH are limited to 8 MB.".into());
        }
        Ok(bytes)
    }

    fn explorer_action(
        &self,
        action: &str,
        path: &str,
        expected: &str,
        value: &str,
        write: bool,
        stop: &AtomicBool,
    ) -> Result<String, String> {
        explorer::validate(&self.cwd, path)?;
        self.require_idle()?;
        let relative = Path::new(path)
            .strip_prefix(&self.cwd)
            .ok()
            .and_then(Path::to_str)
            .ok_or("Invalid Explorer path.")?;
        let request = [action, relative, expected, value, ""].join("\0");
        let command = r#"cd -- "$1" || exit 1
command -v python3 >/dev/null || { printf unsupported; exit 0; }
exec python3 -I -c "$2"
"#;
        let data = self.invoke(
            "sh",
            command,
            &[&self.cwd, include_str!("../ssh-explorer-action.py")],
            request.as_bytes(),
            write,
            stop,
        )?;
        let result = std::str::from_utf8(&data).map_err(|_| "Invalid SSH file response.")?;
        let error = match result {
            "conflict" => "File changed on disk. Reopen the preview before saving.",
            "stale" => "File or folder changed. Refresh Explorer and try again.",
            "exists" => "An entry with this name already exists.",
            "not-empty" => "Only empty remote folders can be deleted.",
            "unsupported" => {
                "This SSH file action requires Python 3 and filesystem support on the server."
            }
            "preserved" => {
                "The source was preserved in a .rakit-action directory. Inspect the folder before trying again."
            }
            "readonly" => "This remote file is read-only.",
            "invalid" | "failed" => "The SSH file action failed.",
            _ => return Ok(result.into()),
        };
        Err(error.into())
    }

    pub fn size(&self, path: &str, stop: &AtomicBool) -> Result<(u64, bool), String> {
        let text = self.explorer_action("size", path, "", "", false, stop)?;
        let (size, limited) = text
            .strip_prefix('+')
            .map_or((text.as_str(), false), |size| (size, true));
        Ok((size.parse().map_err(|_| "Invalid SSH file size.")?, limited))
    }

    /// The entry's identity, and whether it is a folder.
    pub fn prepare_file_action(
        &self,
        path: &str,
        stop: &AtomicBool,
    ) -> Result<(String, bool), String> {
        let result = self.explorer_action("prepare", path, "", "", false, stop)?;
        let stamp = result
            .strip_prefix(['d', 'f'])
            .filter(|stamp| {
                stamp.len() <= 256
                    && stamp.split(':').count() == 3
                    && stamp
                        .bytes()
                        .all(|c| c.is_ascii_digit() || c == b':' || c == b'-')
            })
            .ok_or("Invalid SSH file identity.")?;
        Ok((stamp.into(), result.starts_with('d')))
    }

    pub fn mutate_file(
        &self,
        action: &str,
        path: &str,
        stamp: &str,
        name: &str,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        if !matches!(action, "create" | "mkdir" | "rename" | "delete")
            || name.len() > 255
            || name.chars().any(char::is_control)
            || name.contains('/')
            || stamp.len() > 256
        {
            return Err("Invalid SSH file action.".into());
        }
        self.finish_file_action(action, path, stamp, name, stop)
    }

    pub fn save_file(
        &self,
        path: &str,
        expected: &str,
        text: &str,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        if [expected, text]
            .iter()
            .any(|value| value.len() > 65536 || value.contains('\0'))
        {
            return Err("Only complete UTF-8 text files up to 64 KiB can be saved.".into());
        }
        self.finish_file_action("save", path, expected, text, stop)
    }

    fn finish_file_action(
        &self,
        action: &str,
        path: &str,
        expected: &str,
        value: &str,
        stop: &AtomicBool,
    ) -> Result<(), String> {
        if self.explorer_action(action, path, expected, value, true, stop)? != "ok" {
            return Err("Invalid SSH file action response.".into());
        }
        Ok(())
    }
}
pub(super) fn parse_directory(path: &str, bytes: &[u8]) -> Result<explorer::Directory, String> {
    let mut entries = Vec::new();
    let mut limited = false;
    for record in bytes.split_inclusive(|byte| *byte == 0) {
        let Some(record) = record.strip_suffix(&[0]) else {
            return Err("Incomplete SSH directory listing.".into());
        };
        if record == b"!" || entries.len() == 500 {
            limited = true;
            break;
        }
        let Some((&kind, name)) = record.split_first() else {
            return Err("Invalid SSH directory listing.".into());
        };
        let Ok(name) = std::str::from_utf8(name) else {
            limited = true;
            continue;
        };
        if name.is_empty()
            || name.len() > 1024
            || name.contains('/')
            || matches!(name, "." | "..")
            || name.chars().any(char::is_control)
            || !matches!(kind, b'd' | b'l' | b'f')
        {
            limited = true;
            continue;
        }
        entries.push(explorer::Entry {
            name: name.to_owned(),
            path: format!("{}/{name}", path.trim_end_matches('/')),
            is_dir: kind == b'd',
            symlink: kind == b'l',
        });
    }
    Ok(explorer::sorted(explorer::Directory { entries, limited }))
}
