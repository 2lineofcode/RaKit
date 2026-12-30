use super::*;
use std::fs;
use tempfile::NamedTempFile;

const FAILED: &str = "Unable to save settings.";

fn read_object(data: &DataDir, name: &str, fallback: &str) -> Result<Value, &'static str> {
    let text = data.read_small(name, 8192);
    let source = match text.as_deref() {
        Some(text) => text,
        None if fs::symlink_metadata(data.root().join(name))
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            fallback
        }
        None => {
            return Err(if name == NATIVE_FILE {
                "native-settings.json could not be read."
            } else {
                "settings.json could not be read."
            });
        }
    };
    serde_json::from_str::<Value>(source)
        .ok()
        .filter(Value::is_object)
        .ok_or(if name == NATIVE_FILE {
            "native-settings.json is not a valid JSON object."
        } else {
            "settings.json is not valid JSON."
        })
}

/// Change one value of `settings.json`, keeping every other key, then return the
/// parsed result. Only for profiles the caller is allowed to write.
pub fn update(data: &DataDir, pointer: &str, value: Value) -> Result<Settings, &'static str> {
    update_many(data, vec![(pointer, value)])
}

/// Like [`update`], with every change written together.
pub fn update_many(data: &DataDir, changes: Vec<(&str, Value)>) -> Result<Settings, &'static str> {
    let _write = SETTINGS_WRITE
        .try_lock()
        .map_err(|_| "Settings are already being saved.")?;
    let (native, shared): (Vec<_>, Vec<_>) = changes
        .into_iter()
        .partition(|(pointer, _)| NATIVE_KEYS.contains(pointer));

    let native = if native.is_empty() {
        NativeChange::Keep
    } else {
        let mut root = read_object(data, NATIVE_FILE, "{}")?;
        for (pointer, value) in native {
            put(&mut root, pointer, value);
        }
        NativeChange::Replace(stage(data, &root)?)
    };
    let shared = if shared.is_empty() {
        None
    } else {
        let mut root = read_object(data, "settings.json", DEFAULTS)?;
        let defaults: Value = serde_json::from_str(DEFAULTS).map_err(|_| FAILED)?;
        for (pointer, value) in shared {
            // RaKit rejects a group that lacks fields, so a missing one starts whole.
            for (end, _) in pointer.match_indices('/').skip(1) {
                let group = &pointer[..end];
                if root.pointer(group).is_none()
                    && let Some(default) = defaults.pointer(group)
                {
                    put(&mut root, group, default.clone());
                }
            }
            put(&mut root, pointer, value);
        }

        Some(stage(data, &root)?)
    };
    save(data, shared, native)
}

/// Set the value at `pointer`, creating the objects on the way.
pub(super) fn put(root: &mut Value, pointer: &str, value: Value) {
    let mut target = root;
    for key in pointer.split('/').skip(1) {
        if !target.is_object() {
            *target = Value::Object(Default::default());
        }
        let Some(object) = target.as_object_mut() else {
            return;
        };
        target = object.entry(key).or_insert(Value::Null);
    }
    *target = value;
}

pub(super) fn stage(data: &DataDir, root: &Value) -> Result<NamedTempFile, &'static str> {
    use std::io::Write;
    let text = serde_json::to_vec_pretty(root).map_err(|_| FAILED)?;
    if text.len() > 8192 {
        return Err(FAILED);
    }
    fs::create_dir_all(data.root()).map_err(|_| FAILED)?;
    let mut file = NamedTempFile::new_in(data.root()).map_err(|_| FAILED)?;
    file.write_all(&text).map_err(|_| FAILED)?;
    Ok(file)
}

pub(super) enum NativeChange {
    Keep,
    Replace(NamedTempFile),
    Remove,
}

// Publish shared preferences first. Keep the old inode until the native change succeeds.
pub(super) fn save(
    data: &DataDir,
    shared: Option<NamedTempFile>,
    native: NativeChange,
) -> Result<Settings, &'static str> {
    let path = data.root().join("settings.json");
    let overrides = data.root().join(NATIVE_FILE);
    let backup = if shared.is_some() && !matches!(native, NativeChange::Keep) {
        let dir = tempfile::Builder::new()
            .prefix(".settings-backup-")
            .tempdir_in(data.root())
            .map_err(|_| FAILED)?;
        let old = dir.path().join("settings.json");
        match fs::hard_link(&path, &old) {
            Ok(()) => Some((dir, Some(old))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some((dir, None)),
            Err(_) => return Err(FAILED),
        }
    } else {
        None
    };
    if let Some(file) = shared {
        file.persist(&path).map_err(|_| FAILED)?;
    }
    let result = match native {
        NativeChange::Keep => Ok(()),
        NativeChange::Replace(file) => file.persist(overrides).map(drop).map_err(|e| e.error),
        NativeChange::Remove => match fs::remove_file(overrides) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
    };
    if result.is_err() {
        if let Some((dir, old)) = backup {
            let rollback = match old {
                Some(old) => fs::rename(old, path),
                None => fs::remove_file(path),
            };
            if rollback.is_err() {
                let _ = dir.keep();
                return Err("Unable to roll back settings. Check the profile directory.");
            }
        }
        return Err(FAILED);
    }
    Ok(Settings::load(data))
}
