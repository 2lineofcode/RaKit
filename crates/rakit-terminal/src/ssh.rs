//! OpenSSH in a pane's PTY, using the saved host's validated endpoint.

use portable_pty::CommandBuilder;
use std::io;

pub struct Target {
    address: String,
    username: String,
    port: Option<u16>,
}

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
        })
    }

    pub(crate) fn command(self) -> CommandBuilder {
        let mut command = CommandBuilder::new("/usr/bin/ssh");
        command.args([
            "-tt",
            "-oStrictHostKeyChecking=ask",
            "-oBatchMode=no",
            "-oForkAfterAuthentication=no",
            "-oControlMaster=no",
            "-oControlPath=none",
            "-oPermitLocalCommand=no",
            "-oRemoteCommand=none",
            "-oServerAliveInterval=15",
        ]);
        if !self.username.is_empty() {
            command.args(["-l", &self.username]);
        }
        if let Some(port) = self.port {
            command.args(["-p", &port.to_string()]);
        }
        command.args(["--", &self.address]);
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
            .command();
        let args = command.get_argv();
        assert_eq!(args[0], "/usr/bin/ssh");
        assert_eq!(
            args[args.len() - 6..],
            ["-l", "ops", "-p", "2222", "--", "jump.test"].map(std::ffi::OsString::from)
        );
        assert!(args.iter().any(|arg| arg == "-oStrictHostKeyChecking=ask"));
    }
}
