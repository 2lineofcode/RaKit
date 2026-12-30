//! Saved SSH hosts and destinations parsed from manual SSH commands.

mod credentials;
mod persistence;
mod suggestions;
#[cfg(test)]
mod tests;

pub use credentials::Credentials;
pub use persistence::{host, hosts, import_aliases, move_host, place_host, remove, save};
pub use suggestions::{ignore, offer};

const WRITE_FAILED: &str = "Unable to save SSH hosts.";

#[derive(Clone, Default)]
pub struct Host {
    pub id: i64,
    pub label: String,
    pub address: String,
    pub username: String,
    pub port: Option<u16>,
    pub credential_ref: Option<String>,
}

impl Host {
    fn normalize_and_validate(&mut self, password: &[u8], clear: bool) -> Result<(), &'static str> {
        let address = self.address.trim();
        let username = self.username.trim();
        if self.id < 0 || !identifier(address, 253) {
            return Err("Enter a hostname, IPv4 address, or SSH config alias.");
        }
        if !username.is_empty() && !identifier(username, 64) {
            return Err("Invalid SSH username.");
        }
        if self.port == Some(0) {
            return Err("SSH port must be between 1 and 65535.");
        }
        let label = self.label.trim();
        if label.chars().count() > 80 || label.chars().any(char::is_control) {
            return Err("Host name must be at most 80 characters without control characters.");
        }
        if !password.is_empty() {
            if clear || username.is_empty() {
                return Err("Enter a username and choose one password action.");
            }
            if !credentials::valid_password(password) {
                return Err("Password must be at most 1023 bytes without NUL or line breaks.");
            }
        }
        self.label = if label.is_empty() {
            address.chars().take(80).collect()
        } else {
            label.into()
        };
        self.address = address.into();
        self.username = username.into();
        Ok(())
    }
}

/// Letters, digits, `.`, `_` and `-`, starting with a letter or digit.
fn identifier(value: &str, max: usize) -> bool {
    value.len() <= max
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

/// Where a typed `ssh` command connected, offered for saving as a host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub address: String,
    /// Empty when the command named none, so OpenSSH config still decides.
    pub username: String,
    pub port: Option<u16>,
}

impl Target {
    /// `destination` is `[user@]host`; `login` and `port` are the `-l` and `-p`
    /// values, empty when absent. `None` when the vault could not hold it.
    pub fn parse(destination: &str, login: &str, port: &str) -> Option<Self> {
        let (username, address) = match destination.split_once('@') {
            // Which of the two OpenSSH would use depends on their order.
            Some(_) if !login.is_empty() => return None,
            Some((username, address)) if !username.is_empty() => (username, address),
            Some(_) => return None,
            None => (login, destination),
        };
        let port = match port {
            "" => None,
            port => Some(port.parse().ok().filter(|port| *port > 0)?),
        };
        (identifier(address, 253) && (username.is_empty() || identifier(username, 64))).then(|| {
            Self {
                address: address.into(),
                username: username.into(),
                port,
            }
        })
    }

    /// `[user@]host[:port]`, as shown and as remembered when dismissed.
    pub fn name(&self) -> String {
        let user = match self.username.as_str() {
            "" => String::new(),
            user => format!("{user}@"),
        };
        let port = self.port.map(|port| format!(":{port}")).unwrap_or_default();
        format!("{user}{}{port}", self.address.to_ascii_lowercase())
    }

    /// The saved host whose password this connection may use. Stricter than
    /// [`Self::matches`]: the command must name the same user, and `resolved`,
    /// the port OpenSSH will dial, must be the host's.
    pub fn password_host<'a>(&self, hosts: &'a [Host], resolved: u16) -> Option<&'a Host> {
        hosts.iter().find(|host| {
            !self.username.is_empty()
                && self.username == host.username
                && self.address.eq_ignore_ascii_case(&host.address)
                && match host.port {
                    Some(port) => port == resolved,
                    None => self.port.is_none_or(|port| port == 22),
                }
                && host.has_native_password()
        })
    }

    fn matches(&self, host: &Host) -> bool {
        self.address.eq_ignore_ascii_case(&host.address)
            && (self.username.is_empty()
                || host.username.is_empty()
                || self.username == host.username)
            && self.port.unwrap_or(22) == host.port.unwrap_or(22)
    }
}
