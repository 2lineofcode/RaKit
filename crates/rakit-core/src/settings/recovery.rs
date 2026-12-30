use super::{
    persistence::{NativeChange, save, stage},
    *,
};

/// Set an invalid `settings.json` aside as `settings.invalid-<id>.json` and
/// start from the defaults. Without this every later save would fail.
/// Returns whether that happened.
pub fn recover(data: &DataDir) -> Result<bool, &'static str> {
    const FAILED: &str = "Unable to recover settings.json.";
    if !data.is_writable() {
        return Ok(false);
    }
    let _write = SETTINGS_WRITE.try_lock().map_err(|_| FAILED)?;
    let path = data.root().join("settings.json");
    let Ok(metadata) = std::fs::metadata(&path) else {
        return Ok(false);
    };
    if !metadata.is_file() {
        return Ok(false);
    }
    // A file that cannot be opened is left alone and reported.
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(&path)
        .and_then(|file| file.take(8193).read_to_end(&mut bytes))
        .map_err(|_| FAILED)?;
    let valid = bytes.len() <= 8192
        && serde_json::from_slice::<Value>(&bytes).is_ok_and(|value| value.is_object());
    if valid {
        return Ok(false);
    }
    let root = serde_json::from_str(DEFAULTS).map_err(|_| FAILED)?;
    let replacement = stage(data, &root)?;
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    std::fs::rename(
        &path,
        data.root().join(format!("settings.invalid-{id}.json")),
    )
    .map_err(|_| FAILED)?;
    replacement.persist(&path).map_err(|_| FAILED)?;
    Ok(true)
}
/// Replace every preference with RaKit's defaults.
pub fn restore(data: &DataDir) -> Result<Settings, &'static str> {
    let _write = SETTINGS_WRITE
        .try_lock()
        .map_err(|_| "Settings are already being saved.")?;
    let root = serde_json::from_str(DEFAULTS).map_err(|_| "Unable to save settings.")?;

    save(data, Some(stage(data, &root)?), NativeChange::Remove)
}
