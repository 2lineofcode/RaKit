//! Password references and their binding to a profile and SSH endpoint.

use super::Host;
use crate::DataDir;
use std::os::unix::ffi::OsStrExt;
use zeroize::Zeroizing;

pub(super) const NATIVE: &str = "native-ssh-file-v1:";
const OLD_NATIVE: &str = "native-ssh-v1:";

fn reference_with_prefix<'a>(reference: &'a str, prefix: &str) -> Option<&'a str> {
    let account = reference.strip_prefix(prefix)?;
    (account.len() == 32 && account.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some(reference)
}

pub trait Credentials {
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, &'static str>;
    fn set(&self, account: &str, value: &[u8]) -> Result<(), &'static str>;
    fn remove(&self, account: &str) -> Result<(), &'static str>;
}

impl Host {
    /// Whether the stored reference points to a password file.
    pub fn has_native_password(&self) -> bool {
        self.native_reference().is_some()
    }

    pub fn has_old_native_password(&self) -> bool {
        self.credential_ref
            .as_deref()
            .and_then(|reference| reference_with_prefix(reference, OLD_NATIVE))
            .is_some()
    }

    fn native_reference(&self) -> Option<&str> {
        reference_with_prefix(self.credential_ref.as_deref()?, NATIVE)
    }

    pub(super) fn update_reference(
        &mut self,
        previous: Option<&Host>,
        clear: bool,
        replace: bool,
    ) -> Result<(), &'static str> {
        self.credential_ref = previous.and_then(|old| old.credential_ref.clone());
        if let Some(old) = previous
            && old.credential_ref.is_some()
        {
            let endpoint_changed = old.address != self.address
                || old.username != self.username
                || old.port != self.port;
            if !old.has_native_password()
                && !old.has_old_native_password()
                && (endpoint_changed || clear || replace)
            {
                return Err("Manage this host's legacy password in RaKit.");
            }
            if endpoint_changed && !clear && !replace {
                return Err("Re-enter or remove the saved password when changing the endpoint.");
            }
        }
        if clear {
            self.credential_ref = None;
        }
        if replace {
            self.credential_ref = Some(format!("{NATIVE}{}", uuid::Uuid::new_v4().simple()));
        }
        Ok(())
    }

    pub(super) fn store_password(
        &self,
        data: &DataDir,
        credentials: &dyn Credentials,
        password: &[u8],
    ) -> Result<(), &'static str> {
        let reference = self.native_reference().ok_or(super::WRITE_FAILED)?;
        let mut value = Zeroizing::new(self.binding(data));
        value.extend_from_slice(password);
        credentials.set(reference, &value)
    }

    fn binding(&self, data: &DataDir) -> Vec<u8> {
        let mut binding = data.root().as_os_str().as_bytes().to_vec();
        let port = self.port.map(|port| port.to_string()).unwrap_or_default();
        for field in [
            self.address.as_str(),
            self.username.as_str(),
            &port,
            self.credential_ref.as_deref().unwrap_or_default(),
        ] {
            binding.push(0);
            binding.extend_from_slice(field.as_bytes());
        }
        binding.push(0);
        binding
    }

    pub fn password(
        &self,
        data: &DataDir,
        credentials: &dyn Credentials,
    ) -> Option<Zeroizing<Vec<u8>>> {
        let reference = self.native_reference()?;
        let value = credentials.get(reference).ok()??;
        let value = value.strip_prefix(&self.binding(data)[..])?;
        valid_password(value).then(|| Zeroizing::new(value.to_vec()))
    }
}

pub(super) fn valid_password(value: &[u8]) -> bool {
    !value.is_empty()
        && value.len() <= 1023
        && !value.iter().any(|byte| matches!(byte, 0 | b'\r' | b'\n'))
}

// shortcut: a failed cleanup can leave an orphaned password file, add durable cleanup if files accumulate.
pub(super) fn cleanup_password(data: &DataDir, host: &Host, credentials: &dyn Credentials) {
    if let Some(reference) = host.native_reference()
        && host.password(data, credentials).is_some()
    {
        let _ = credentials.remove(reference);
    }
}
