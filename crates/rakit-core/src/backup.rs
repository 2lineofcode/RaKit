//! The copy of RaKit's profile taken before the native app first writes to it.

use crate::{DataDir, layout};
use std::fs;

const FAILED: &str = "Unable to back up the RaKit profile; it stays read-only.";
/// Under the profile's `backups` folder.
const NAME: &str = "before-native";

pub(super) fn first_write(data: &DataDir) -> Result<(), &'static str> {
    // A database from another schema is never written, backup or not.
    let database = layout::open_read(data)?;
    let root = data.root();
    let backups = root.join("backups");
    let target = backups.join(NAME);
    if !root.exists() || target.exists() {
        return Ok(());
    }
    let partial = backups.join(format!(".{NAME}-{}", std::process::id()));
    fs::create_dir_all(&partial).map_err(|_| FAILED)?;
    for entry in fs::read_dir(root).map_err(|_| FAILED)? {
        let entry = entry.map_err(|_| FAILED)?;
        let name = entry.file_name();
        let text = name.to_string_lossy();
        let kept = text == "settings.json"
            || text == "keybindings.json"
            || text.starts_with("terminal-background-");
        if kept && entry.file_type().map_err(|_| FAILED)?.is_file() {
            fs::copy(entry.path(), partial.join(&name)).map_err(|_| FAILED)?;
        }
    }
    if let Some(database) = database {
        // Includes what is still in the write-ahead log.
        let copy = partial.join("rakit.sqlite3");
        database
            .execute("VACUUM INTO ?1", [copy.to_string_lossy()])
            .map_err(|_| FAILED)?;
    }
    fs::rename(&partial, &target).map_err(|_| FAILED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings;
    use serde_json::Value;

    #[test]
    fn the_first_write_keeps_a_copy_and_a_file_rakit_still_accepts() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("Documents/RaKit");
        fs::create_dir_all(&root).unwrap();
        let old = r#"{"general":{"language":"en"}}"#;
        fs::write(root.join("settings.json"), old).unwrap();
        drop(layout::open(&DataDir::new(home.path(), None).unwrap()).unwrap());
        let data = DataDir::new(home.path(), None).unwrap();
        assert!(!data.is_writable());
        data.unlock_writes().unwrap();
        assert!(data.is_writable());
        let copy = root.join("backups/before-native");
        assert_eq!(fs::read_to_string(copy.join("settings.json")).unwrap(), old);
        assert!(copy.join("rakit.sqlite3").is_file());

        let _test = settings::SETTINGS_WRITE_TEST.lock().unwrap();
        let loaded = settings::update_many(
            &data,
            vec![
                ("/terminal/agentBar", false.into()),
                ("/ai/enabled", true.into()),
            ],
        )
        .unwrap();
        assert!(!loaded.agent_bar && !settings::Settings::load(&data).agent_bar);
        let saved: Value =
            serde_json::from_str(&fs::read_to_string(root.join("settings.json")).unwrap()).unwrap();
        // RaKit rejects unknown keys and incomplete groups.
        assert!(saved.pointer("/terminal/agentBar").is_none());
        assert_eq!(saved.pointer("/ai/provider").unwrap(), "openAiCompatible");
        assert!(
            saved.pointer("/terminal/quake").is_none() || saved["terminal"]["quake"].is_object()
        );
    }
}
