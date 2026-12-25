//! Server-scoped Terminal AI credentials for the active RaKit Native profile.

use rakit_core::DataDir;
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use zeroize::Zeroizing;

const SERVICE: &str = "dev.rakit.native.dev.ai-api-key";
const MISSING: i32 = -25300;

fn account(url: &str) -> Result<String, &'static str> {
    let data = DataDir::from_env().map_err(|_| "The Terminal AI profile is unavailable.")?;
    Ok(format!("{:?}:{url}", data.root()))
}

pub(crate) fn get(url: &str) -> Result<Option<Zeroizing<String>>, &'static str> {
    const ERROR: &str = "Unable to read the AI API key from macOS Keychain.";
    let key = match get_generic_password(SERVICE, &account(url)?) {
        Ok(bytes) => Zeroizing::new(bytes),
        Err(error) if error.code() == MISSING => return Ok(None),
        Err(_) => return Err(ERROR),
    };
    let key = std::str::from_utf8(&key).map_err(|_| ERROR)?;
    if key.is_empty() || key.len() > 4096 || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(ERROR);
    }
    Ok(Some(Zeroizing::new(key.to_owned())))
}

pub(crate) fn update(url: &str, key: Option<&str>) -> Result<(), &'static str> {
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _write = WRITE
        .try_lock()
        .map_err(|_| "An AI API key update is already in progress.")?;
    let account = account(url)?;
    if let Some(key) = key {
        if key.is_empty() || key.len() > 4096 || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err("Invalid AI API key.");
        }
        return set_generic_password(SERVICE, &account, key.as_bytes())
            .map_err(|_| "Unable to save the AI API key to macOS Keychain.");
    }
    match delete_generic_password(SERVICE, &account) {
        Ok(()) => Ok(()),
        Err(error) if error.code() == MISSING => Ok(()),
        Err(_) => Err("Unable to remove the AI API key from macOS Keychain."),
    }
}
