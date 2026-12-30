//! Offers after a manual login and per-profile dismissals.

use super::{Host, Target, WRITE_FAILED, hosts};
use crate::DataDir;

const IGNORED_FILE: &str = "ssh-ignored.json";
const IGNORED_LIMIT: u64 = 64 * 1024;
const IGNORED_HOSTS: usize = 200;

fn ignored(data: &DataDir) -> Vec<String> {
    data.read_small(IGNORED_FILE, IGNORED_LIMIT)
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// What to offer after logging in to `target`: a new host, or with
/// `has_password`, a saved one that still lacks it. `None` when the profile is
/// read-only, the target was dismissed for good, or there is nothing to add.
pub fn offer(data: &DataDir, target: &Target, has_password: bool) -> Option<Host> {
    if !data.is_writable() || ignored(data).contains(&target.name()) {
        return None;
    }
    let mut hosts = hosts(data).ok()?;
    hosts.retain(|host| target.matches(host));
    if hosts.is_empty() {
        return Some(Host {
            label: target.address.clone(),
            address: target.address.clone(),
            username: target.username.clone(),
            port: target.port,
            ..Host::default()
        });
    }
    // Another entry that has a password already serves this login.
    if !has_password || hosts.iter().any(|host| host.credential_ref.is_some()) {
        return None;
    }
    hosts
        .into_iter()
        .find(|host| !target.username.is_empty() && host.username == target.username)
}

/// Never offer `target` again. The oldest entry makes room past the limit.
pub fn ignore(data: &DataDir, target: &Target) -> Result<(), &'static str> {
    if !data.is_writable() {
        return Err(WRITE_FAILED);
    }
    let mut names = ignored(data);
    let name = target.name();
    names.retain(|other| *other != name);
    names.push(name);
    names.drain(..names.len().saturating_sub(IGNORED_HOSTS));
    let text = serde_json::to_vec(&names).map_err(|_| WRITE_FAILED)?;
    std::fs::create_dir_all(data.root()).map_err(|_| WRITE_FAILED)?;
    let mut file = tempfile::NamedTempFile::new_in(data.root()).map_err(|_| WRITE_FAILED)?;
    std::io::Write::write_all(&mut file, &text).map_err(|_| WRITE_FAILED)?;
    file.persist(data.root().join(IGNORED_FILE))
        .map_err(|_| WRITE_FAILED)?;
    Ok(())
}
