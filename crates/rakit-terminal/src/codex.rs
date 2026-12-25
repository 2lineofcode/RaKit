//! Codex notification setup and launch wiring, ported from RaKit `codex_setup`.

use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
};
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, Value};

pub const SETUP: &str = include_str!("codex/notify.toml");
const INVALID: &str = "Unable to merge the Codex configuration. Check config.toml.";
const WRITE: &str = "Unable to save the Codex configuration.";
const MAX_CONFIG: usize = 256 * 1024;

fn notify(config: &DocumentMut, setup: &DocumentMut) -> Result<Array, String> {
    let relay = setup["notify"].as_array().expect("built-in notify argv");
    let Some(original) = config.get("notify") else {
        return Ok(relay.clone());
    };
    let original = original.as_array().ok_or(INVALID)?;
    if !original.iter().all(|arg| arg.as_str().is_some()) {
        return Err(INVALID.into());
    }
    if original.is_empty() {
        return Ok(relay.clone());
    }
    if original
        .iter()
        .map(Value::as_str)
        .eq(relay.iter().map(Value::as_str))
        || original.get(3).and_then(Value::as_str) == Some("rakit-codex-notify-chain")
    {
        return Ok(original.clone());
    }
    let script = format!(
        "for payload do :; done\n(sh -c {} rakit-codex-notify \"$payload\")\n\"$@\"",
        quote(
            relay
                .get(2)
                .and_then(Value::as_str)
                .expect("built-in relay")
        )
    );
    let mut args = Array::new();
    args.push("sh");
    args.push("-c");
    args.push(script);
    args.push("rakit-codex-notify-chain");
    args.extend(original.iter().cloned());
    Ok(args)
}

fn merge(original: &str) -> Result<String, String> {
    let mut config: DocumentMut = original.parse().map_err(|_| INVALID)?;
    let setup: DocumentMut = SETUP.parse().expect("built-in Codex setup");
    let args = notify(&config, &setup)?;
    let current = config.get("notify").and_then(Item::as_array);
    if !current.is_some_and(|value| {
        value
            .iter()
            .map(Value::as_str)
            .eq(args.iter().map(Value::as_str))
    }) {
        config["notify"] = Item::Value(Value::Array(args));
    }

    let mut group = setup["hooks"]["PermissionRequest"]
        .as_array_of_tables()
        .and_then(|groups| groups.get(0))
        .expect("built-in approval hook")
        .clone();
    // Source positions belong to the template, not the user's existing array of tables.
    group.set_position(None);
    for hook in group["hooks"]
        .as_array_of_tables_mut()
        .expect("built-in hooks")
        .iter_mut()
    {
        hook.set_position(None);
    }
    let hooks = config.entry("hooks").or_insert(Item::Table(Table::new()));
    let hooks = hooks.as_table_like_mut().ok_or(INVALID)?;
    if !hooks.contains_key("PermissionRequest") {
        let mut groups = ArrayOfTables::new();
        groups.push(group);
        hooks.insert("PermissionRequest", Item::ArrayOfTables(groups));
    } else {
        let existing = hooks.get_mut("PermissionRequest").ok_or(INVALID)?;
        if let Some(groups) = existing.as_array_of_tables_mut() {
            let contains_relay = groups.iter().any(|existing| {
                existing.get("hooks").is_some_and(|hooks| {
                    hooks.as_array_of_tables().is_some_and(|entries| {
                        entries.iter().any(|hook| {
                            hook.get("command")
                                .and_then(Item::as_str)
                                .is_some_and(|command| command.contains("rakit-notify;codex;"))
                        })
                    }) || hooks.as_array().is_some_and(|entries| {
                        entries
                            .iter()
                            .any(|hook| hook.to_string().contains("rakit-notify;codex;"))
                    })
                })
            });
            if !contains_relay {
                groups.push(group);
            }
        } else if let Some(groups) = existing.as_value_mut().and_then(Value::as_array_mut) {
            if !groups
                .iter()
                .any(|existing| existing.to_string().contains("rakit-notify;codex;"))
            {
                groups.push(group.into_inline_table());
            }
        } else {
            return Err(INVALID.into());
        }
    }
    let merged = config.to_string();
    if merged.len() > MAX_CONFIG || merged.parse::<DocumentMut>().is_err() {
        return Err(INVALID.into());
    }
    Ok(merged)
}

fn read(path: &Path) -> Result<Option<String>, String> {
    let mut file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(INVALID.into()),
    };
    if !file.metadata().map_err(|_| INVALID)?.is_file() {
        return Err(INVALID.into());
    }
    let mut text = String::new();
    (&mut file)
        .take(MAX_CONFIG as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|_| INVALID)?;
    if text.len() > MAX_CONFIG {
        return Err(INVALID.into());
    }
    Ok(Some(text))
}

fn install(home: &Path) -> Result<(), String> {
    fs::create_dir_all(home).map_err(|_| WRITE)?;
    let directory = File::open(home).map_err(|_| WRITE)?;
    if unsafe { libc::flock(directory.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(WRITE.into());
    }
    let path = home.join("config.toml");
    let original = read(&path)?;
    let merged = merge(original.as_deref().unwrap_or_default())?;
    if original.as_deref() == Some(&merged) {
        return Ok(());
    }
    let temp = home.join(format!(".rakit-config-{}.tmp", uuid::Uuid::new_v4()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temp)
        .map_err(|_| WRITE)?;
    let result = (|| {
        file.write_all(merged.as_bytes()).map_err(|_| WRITE)?;
        file.sync_all().map_err(|_| WRITE)?;
        if read(&path)? != original {
            return Err("The Codex configuration changed. Try again.".into());
        }
        fs::rename(&temp, &path).map_err(|_| WRITE.into())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

fn configured(home: &Path) -> Result<bool, String> {
    let Some(original) = read(&home.join("config.toml"))? else {
        return Ok(false);
    };
    Ok(merge(&original)? == original)
}

pub(crate) struct Launch {
    pub(crate) home: PathBuf,
    pub(crate) relay: String,
}

fn codex_home(default_home: Option<PathBuf>) -> Option<PathBuf> {
    match std::env::var_os("CODEX_HOME").filter(|value| !value.is_empty()) {
        Some(value) => {
            let path = PathBuf::from(value);
            path.is_absolute().then_some(path)
        }
        None => default_home.map(|path| path.join(".codex")),
    }
}

pub(crate) fn launch(default_home: Option<PathBuf>) -> Option<Launch> {
    let home = codex_home(default_home)?;
    let original = read(&home.join("config.toml")).ok()?.unwrap_or_default();
    let config = original.parse().ok()?;
    let setup = SETUP.parse().expect("built-in Codex setup");
    let args = notify(&config, &setup).ok()?;
    let argv = args
        .iter()
        .map(|arg| arg.as_str().map(quote))
        .collect::<Option<Vec<_>>>()?
        .join(" ");
    Some(Launch {
        home,
        relay: format!("{argv} \"$@\"\n"),
    })
}

impl Launch {
    /// The zsh function that starts Codex with the relay for this pane.
    pub(crate) fn wrapper(&self, relay: &str) -> String {
        let mut argv = Array::new();
        argv.push("/bin/sh");
        argv.push(relay);
        format!(
            "\n_rakit_codex_expected_home={}\n_rakit_codex_notify={}\n{}\n",
            quote(&self.home.to_string_lossy()),
            quote(&format!("notify={argv}")),
            include_str!("codex/launch.zsh"),
        )
    }
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn default_home() -> Option<PathBuf> {
    codex_home(std::env::var_os("HOME").map(PathBuf::from))
}

/// Whether the user's Codex configuration already carries the relay. Blocking.
pub fn is_configured() -> bool {
    default_home().is_some_and(|home| configured(&home).unwrap_or(false))
}

/// Add the relay to the user's Codex configuration. Blocking; only on request.
pub fn setup() -> Result<(), String> {
    install(&default_home().ok_or(WRITE)?)
}

/// The launch wrapper for one pane, when the configuration can be read.
pub(crate) fn pane_launch() -> Option<Launch> {
    launch(std::env::var_os("HOME").map(PathBuf::from))
}
