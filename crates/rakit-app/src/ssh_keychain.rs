//! RaKit Native SSH credentials via macOS Security.framework.

use rakit_core::i18n::t;
use rakit_core::{
    DataDir,
    ssh::{Credentials, Host},
};
use rakit_terminal::ssh::Target;
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use zeroize::Zeroizing;

const SERVICE: &str = "dev.rakit.native.dev.ssh-password";

pub(crate) struct Keychain;

impl Credentials for Keychain {
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, &'static str> {
        match get_generic_password(SERVICE, account) {
            Ok(value) => Ok(Some(Zeroizing::new(value))),
            Err(error) if error.code() == -25300 => Ok(None),
            Err(_) => Err(t("Unable to read the SSH password from macOS Keychain.")),
        }
    }

    fn set(&self, account: &str, value: &[u8]) -> Result<(), &'static str> {
        set_generic_password(SERVICE, account, value)
            .map_err(|_| "Unable to save the SSH password in macOS Keychain.")
    }

    fn remove(&self, account: &str) -> Result<(), &'static str> {
        match delete_generic_password(SERVICE, account) {
            Ok(()) => Ok(()),
            Err(error) if error.code() == -25300 => Ok(()),
            Err(_) => Err(t("Unable to remove the SSH password from macOS Keychain.")),
        }
    }
}

pub(crate) fn target(host: &Host) -> std::io::Result<Target> {
    let target = Target::new(&host.address, &host.username, host.port)?;
    if !host.has_native_password() {
        return Ok(target);
    }
    let host = host.clone();
    Ok(target.with_password(move || host.password(&DataDir::from_env().ok()?, &Keychain)))
}
