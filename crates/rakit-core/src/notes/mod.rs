// Ported from RaKit `src-tauri/src/notes/mod.rs` (3cab6227).

mod files;
mod import;
mod model;

pub use files::Vault;
pub use import::{Data, ImportFolder, ImportNote, scan};
pub use model::{Folder, Item, Kind, Note, Skipped, Workspace};

pub fn validate_folder(name: &str) -> Result<(), String> {
    if name.trim().is_empty()
        || name.len() > 640
        || name.encode_utf16().count() > 160
        || name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\')
        || name == "."
        || name == ".."
    {
        return Err("Enter a valid folder name (up to 160 characters).".into());
    }
    Ok(())
}

pub fn validate(note: &Note) -> Result<(), String> {
    if note.id <= 0
        || note.folder_id.is_some_and(|id| id <= 0)
        || note.revision.len() > 16
        || !note.revision.bytes().all(|byte| byte.is_ascii_hexdigit())
        || note.title.len() > 640
        || note.title.chars().any(char::is_control)
    {
        return Err("Invalid note title or ID.".into());
    }
    if note.body.len() > 65536 || note.body.contains('\0') {
        return Err("Notes support up to 64 KiB of Markdown each, without null characters.".into());
    }
    Ok(())
}
/// Only plain web addresses leave the application.
pub fn external_url(input: &str) -> Result<&str, String> {
    let invalid = || "Enter a valid HTTP or HTTPS URL.".to_owned();
    if input.len() > 8192 || input.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(invalid());
    }
    let (scheme, rest) = input.split_once("://").ok_or_else(invalid)?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || host.rsplit('@').next().unwrap_or_default().is_empty()
    {
        return Err(invalid());
    }
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_and_external_links_are_bounded() {
        for name in ["", " ", ".", "..", "a/b", "a\\b", "a\nb"] {
            assert!(validate_folder(name).is_err(), "{name}");
        }
        assert!(validate_folder(&"猫".repeat(160)).is_ok());
        assert!(validate_folder(&"a".repeat(161)).is_err());
        for href in [
            "https://example.com/path?q=hello#anchor",
            "http://localhost:3000",
        ] {
            assert!(external_url(href).is_ok());
        }
        for href in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,test",
            "mailto:a@test.com",
            "//example.com",
            "example.com",
            "-a Safari",
            "https://example.com/\n",
            "",
        ] {
            assert!(external_url(href).is_err(), "{href}");
        }
        assert!(external_url(&format!("https://example.com/{}", "a".repeat(8192))).is_err());
    }
    #[test]
    fn note_boundaries() {
        let mut note = Note {
            id: 1,
            title: "猫".repeat(160),
            body: "é".repeat(32768),
            updated_at: 0,
            folder_id: None,
            revision: String::new(),
        };
        assert!(validate(&note).is_ok());
        note.body.push('x');
        assert!(validate(&note).is_err());
        note.body.clear();
        note.title = "a\nb".into();
        assert!(validate(&note).is_err());
        note.title.clear();
        note.id = 0;
        assert!(validate(&note).is_err());
        note.id = 1;
        note.body = "a\0b".into();
        assert!(validate(&note).is_err());
    }
}
