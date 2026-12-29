//! Masks secrets in `docker inspect` before the text reaches the UI or clipboard.
//! It errs toward hiding: environment values, arguments and unknown labels all go.

use super::{Error, Result};
use serde_json::{Map, Value};

const MASK: &str = "••••••";

/// `scheme://user:password@host` without the user info.
pub(super) fn url_credentials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("://") {
        let (head, tail) = rest.split_at(start + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\''))
            .unwrap_or(tail.len());
        match tail[..end].rfind('@') {
            Some(at) => {
                out.push_str(MASK);
                rest = &tail[at..];
            }
            None => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

fn secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "credential",
        "apikey",
        "api_key",
        "privatekey",
        "private_key",
    ]
    .iter()
    .any(|word| key.contains(word))
        || matches!(key.as_str(), "auth" | "authorization" | "identitytoken")
}

fn mask_values(map: &mut Map<String, Value>, keep: impl Fn(&str) -> bool) {
    for (key, value) in map {
        if !keep(key) {
            *value = MASK.into();
        }
    }
}

fn walk(key: &str, value: &mut Value) {
    if secret_key(key) && !value.is_null() {
        // Paths such as `SecretsPath` are names, not values, but masking is cheap.
        *value = MASK.into();
        return;
    }
    match (key, value) {
        // `NAME=value`: names help, values never show.
        ("Env", Value::Array(items)) => {
            for item in items {
                let name = item.as_str().and_then(|text| text.split_once('='));
                *item = match name {
                    Some((name, _)) => format!("{name}={MASK}").into(),
                    None => MASK.into(),
                };
            }
        }
        // Arguments often carry passwords in forms no rule can list.
        ("Cmd" | "Entrypoint" | "Args" | "Test", Value::Array(items)) => {
            // A lone element with spaces is a whole command line.
            let line = items.len() == 1
                && items[0]
                    .as_str()
                    .is_some_and(|text| text.contains(char::is_whitespace));
            if items.len() > 1 || line || key == "Args" && !items.is_empty() {
                let keep = usize::from(key != "Args" && !line);
                let hidden = items.len() - keep;
                items.truncate(keep);
                items.push(format!("{MASK} ({hidden})").into());
            }
        }
        ("Labels", Value::Object(map)) => mask_values(map, |label| {
            (label.starts_with("com.docker.compose.") || label.starts_with("org.opencontainers."))
                && !secret_key(label)
        }),
        // Driver options may hold a log token or a network share password.
        ("Options" | "DriverOpts" | "DriverOptions", Value::Object(map)) => {
            mask_values(map, |_| false)
        }
        ("LogConfig", Value::Object(map)) => {
            if let Some(Value::Object(config)) = map.get_mut("Config") {
                mask_values(config, |name| matches!(name, "max-size" | "max-file"));
            }
        }
        // Health check output repeats whatever the check printed.
        ("Log", Value::Array(items)) => items.clear(),
        ("Annotations", Value::Object(map)) => mask_values(map, |_| false),
        (_, Value::Object(map)) => {
            for (key, value) in map {
                walk(key, value);
            }
        }
        (_, Value::Array(items)) => {
            for item in items {
                walk(key, item);
            }
        }
        (_, Value::String(text)) if text.contains("://") => *text = url_credentials(text),
        _ => {}
    }
}

pub fn redact_inspect(bytes: &[u8]) -> Result<String> {
    let mut value: Value = serde_json::from_slice(bytes).map_err(|_| Error::Malformed)?;
    walk("", &mut value);
    serde_json::to_string_pretty(&value).map_err(|_| Error::Malformed)
}
