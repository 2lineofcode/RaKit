//! OpenSSH in a pane's PTY, using the saved host's validated endpoint.

pub mod askpass;

use portable_pty::CommandBuilder;
use std::{io, path::Path};

pub struct Target {
    address: String,
    username: String,
    port: Option<u16>,
    pub(crate) cwd: Option<String>,
    pub(crate) password: Option<LoadPassword>,
}

type SavedPassword = fn(&rakit_core::ssh::Target, u16) -> Option<zeroize::Zeroizing<Vec<u8>>>;

static SAVED_PASSWORD: std::sync::OnceLock<SavedPassword> = std::sync::OnceLock::new();

/// Let a typed `ssh` command use a saved host's password. `lookup` gets the
/// command's target and the port OpenSSH resolved, and runs off the main thread.
pub fn use_saved_passwords(lookup: SavedPassword) {
    let _ = SAVED_PASSWORD.set(lookup);
}

pub(crate) fn saved_password(
    target: &rakit_core::ssh::Target,
    port: u16,
) -> Option<zeroize::Zeroizing<Vec<u8>>> {
    SAVED_PASSWORD.get()?(target, port)
}

type LoadPassword = Box<dyn FnOnce() -> Option<zeroize::Zeroizing<Vec<u8>>> + Send>;

impl Target {
    pub fn new(address: &str, username: &str, port: Option<u16>) -> io::Result<Self> {
        let address = address.trim();
        let username = username.trim();
        let identifier = |value: &str, max: usize| {
            value.len() <= max
                && value
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        if !identifier(address, 253)
            || !username.is_empty() && !identifier(username, 64)
            || port == Some(0)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid SSH endpoint.",
            ));
        }
        Ok(Self {
            address: address.into(),
            username: username.into(),
            port,
            cwd: None,
            password: None,
        })
    }

    pub fn with_password(
        mut self,
        read: impl FnOnce() -> Option<zeroize::Zeroizing<Vec<u8>>> + Send + 'static,
    ) -> Self {
        self.password = Some(Box::new(read));
        self
    }

    pub fn at(mut self, cwd: Option<&Path>) -> io::Result<Self> {
        if let Some(path) = cwd {
            let text = path
                .to_str()
                .filter(|text| {
                    path.is_absolute()
                        && text.len() <= 8192
                        && !text.chars().any(char::is_control)
                        && !path
                            .components()
                            .any(|part| part == std::path::Component::ParentDir)
                })
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidInput, "Invalid remote directory.")
                })?;
            self.cwd = Some(text.into());
        }
        Ok(self)
    }

    pub(crate) fn command(
        self,
        integration: Option<(&Path, &str)>,
        password: bool,
    ) -> CommandBuilder {
        let mut command = CommandBuilder::new("/usr/bin/ssh");
        command.args([
            "-tt",
            "-oStrictHostKeyChecking=ask",
            "-oBatchMode=no",
            "-oForkAfterAuthentication=no",
            "-oPermitLocalCommand=no",
            "-oRemoteCommand=none",
            "-oServerAliveInterval=15",
            "-oServerAliveCountMax=3",
        ]);
        if password {
            command.args([
                "-oPreferredAuthentications=password,keyboard-interactive",
                "-oPubkeyAuthentication=no",
                "-oPasswordAuthentication=yes",
            ]);
        }
        if !self.username.is_empty() {
            command.args(["-l", &self.username]);
        }
        if let Some(port) = self.port {
            command.args(["-p", &port.to_string()]);
        }
        if let Some((socket, _)) = integration {
            command.args(["-oControlMaster=yes", "-oControlPersist=no", "-S"]);
            command.arg(socket);
        } else {
            command.args(["-oControlMaster=no", "-oControlPath=none"]);
        }
        command.args(["--", &self.address]);
        if let Some((_, bootstrap)) = integration {
            command.arg(bootstrap);
        }
        command.env_remove("RAKIT_NATIVE_SSH_ASKPASS_SOCKET");
        command.env_remove("SSH_ASKPASS");
        command.env("SSH_ASKPASS_REQUIRE", "never");
        command
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_options_and_host_in_separate_arguments() {
        for (address, username) in [
            ("-oProxyCommand=example", ""),
            ("alias", "a@b"),
            ("host\n", "ops name"),
        ] {
            assert!(Target::new(address, username, None).is_err());
        }
        assert!(Target::new("alias", "", Some(0)).is_err());
        let command = Target::new("jump.test", "ops", Some(2222))
            .unwrap()
            .command(None, false);
        let args = command.get_argv();
        assert_eq!(args[0], "/usr/bin/ssh");
        assert_eq!(
            args[args.len() - 8..],
            [
                "-l",
                "ops",
                "-p",
                "2222",
                "-oControlMaster=no",
                "-oControlPath=none",
                "--",
                "jump.test"
            ]
            .map(std::ffi::OsString::from)
        );
        assert!(args.iter().any(|arg| arg == "-oStrictHostKeyChecking=ask"));
    }
    #[test]
    fn password_profiles_keep_host_key_confirmation_and_interactive_methods() {
        let target = Target::new("jump.test", "ops", None).unwrap();
        let command = target.command(None, true);
        let args = command.get_argv();
        for option in [
            "-oStrictHostKeyChecking=ask",
            "-oBatchMode=no",
            "-oPreferredAuthentications=password,keyboard-interactive",
            "-oPubkeyAuthentication=no",
        ] {
            assert!(args.iter().any(|arg| arg == option));
        }
    }
}
