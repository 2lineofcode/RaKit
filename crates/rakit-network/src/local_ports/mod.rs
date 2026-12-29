#[cfg(target_os = "linux")]
mod identity {
    pub fn identity(pid: i32) -> Option<(u64, u64)> {
        Some((rakit_core::linux::process(pid)?.start, 0))
    }
    pub fn verified_executable(pid: i32, started: (u64, u64)) -> Option<String> {
        if identity(pid)? != started {
            return None;
        }
        let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
        let path = path.to_str()?;
        (identity(pid)? == started && path.starts_with('/') && !path.chars().any(char::is_control))
            .then(|| path.to_owned())
    }
}
#[cfg(target_os = "macos")]
mod identity;
mod model;
use crate::process_wait::{CollectError, collect_child};
pub use model::{Entry, Snapshot};
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const ROW_LIMIT: usize = 2000;
const OUTPUT_LIMIT: usize = 1024 * 1024;
const DIAGNOSTIC_LIMIT: usize = 16 * 1024;
const TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct File {
    fd: String,
    protocol: String,
    family: String,
    name: String,
    state: String,
}
fn endpoint(name: &str) -> Option<(String, u16)> {
    let local = name.split_once("->").map_or(name, |(local, _)| local);
    let (address, port) = local.rsplit_once(':')?;
    let port = port.parse::<u16>().ok().filter(|port| *port > 0)?;
    let address = address
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
        .unwrap_or(address);
    if address != "*" {
        // Scoped numeric IPv6 addresses still identify local interfaces without name lookup.
        let (ip, zone) = address
            .split_once('%')
            .map_or((address, None), |(ip, zone)| (ip, Some(zone)));
        let ip = ip.parse::<IpAddr>().ok()?;
        if zone.is_some_and(|zone| {
            !ip.is_ipv6()
                || zone.is_empty()
                || zone.len() > 64
                || !zone
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        }) {
            return None;
        }
    }
    Some((address.into(), port))
}
fn parse(bytes: &[u8]) -> Result<Snapshot, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Unsupported local port data.")?;
    let mut result = Snapshot {
        entries: vec![],
        captured_at: 0,
        truncated: false,
        restricted: false,
    };
    let mut pid = None;
    let mut process = String::new();
    let mut file: Option<File> = None;
    let mut seen = HashSet::new();
    let mut flush = |file: Option<File>, pid: Option<i32>, process: &str| {
        let (Some(file), Some(pid)) = (file, pid) else {
            return;
        };
        if !matches!(file.family.as_str(), "IPv4" | "IPv6")
            || process.is_empty()
            || (file.protocol != "UDP" && !(file.protocol == "TCP" && file.state == "LISTEN"))
        {
            return;
        }
        let Some((address, port)) = endpoint(&file.name) else {
            return;
        };
        if !seen.insert((
            pid,
            file.protocol.clone(),
            file.family.clone(),
            address.clone(),
            port,
        )) {
            return;
        }
        if result.entries.len() >= ROW_LIMIT {
            result.truncated = true;
            return;
        }
        result.entries.push(Entry {
            signal_identity: None,
            pid,
            process: process.into(),
            executable: None,
            fd: file.fd,
            state: if file.protocol == "TCP" {
                "listening"
            } else {
                "bound"
            }
            .into(),
            protocol: file.protocol,
            family: file.family,
            address,
            port,
        });
    };
    for field in text.split('\0') {
        let field = field.trim_start_matches('\n');
        if field.is_empty() {
            continue;
        }
        let (key, value) = field
            .split_at_checked(1)
            .ok_or("Unsupported local port data.")?;
        if value.len() > 4096 || value.chars().any(char::is_control) {
            return Err("Unsupported local port data.".into());
        }
        match key {
            "p" => {
                flush(file.take(), pid, &process);
                pid = Some(
                    value
                        .parse::<i32>()
                        .ok()
                        .filter(|pid| *pid > 0)
                        .ok_or("Unsupported local port data.")?,
                );
                process.clear();
            }
            "c" => process = value.into(),
            "f" => {
                flush(file.take(), pid, &process);
                file = Some(File {
                    fd: value.into(),
                    ..File::default()
                });
            }
            "t" => {
                if let Some(file) = &mut file {
                    file.family = value.into();
                }
            }
            "P" => {
                if let Some(file) = &mut file {
                    file.protocol = value.into();
                }
            }
            "n" => {
                if let Some(file) = &mut file {
                    file.name = value.into();
                }
            }
            "T" => {
                if let (Some(file), Some(state)) = (&mut file, value.strip_prefix("ST=")) {
                    file.state = state.into();
                }
            }
            _ => {}
        }
    }
    flush(file, pid, &process);
    result.entries.sort_by(|a, b| {
        (
            a.port,
            &a.process,
            a.pid,
            &a.protocol,
            &a.family,
            &a.address,
        )
            .cmp(&(
                b.port,
                &b.process,
                b.pid,
                &b.protocol,
                &b.family,
                &b.address,
            ))
    });
    Ok(result)
}
fn collect(child: Child, cancelled: &AtomicBool, timeout: Duration) -> Result<Snapshot, String> {
    let output = collect_child(child, cancelled, timeout, [OUTPUT_LIMIT, DIAGNOSTIC_LIMIT])
        .map_err(|error| match error {
            CollectError::Read => "Unable to read local port data.",
            CollectError::Wait => "Unable to inspect local ports.",
            CollectError::Limit => "Local port data exceeded the size limit.",
            CollectError::Cancelled => "Local port inspection cancelled.",
            CollectError::Timeout => "Local port inspection timed out.",
        })?;
    let success = output.status.success();
    let restricted = "Unable to inspect local ports. Access may be restricted.";
    if !success && output.status.code() != Some(1) {
        return Err(restricted.into());
    }
    let mut result = parse(&output.stdout)?;
    if !success && !output.stderr.is_empty() && result.entries.is_empty() {
        return Err(restricted.into());
    }
    result.restricted = !output.stderr.is_empty() || (!success && !output.stdout.is_empty());
    result.captured_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "Unable to timestamp local port data.")?
        .as_millis() as u64;
    Ok(result)
}
#[cfg(target_os = "linux")]
fn process_lifetimes(cancelled: &AtomicBool, deadline: Instant) -> HashMap<i32, (u64, u64)> {
    rakit_core::linux::pids()
        .into_iter()
        .flatten()
        .take(65536)
        .take_while(|_| !cancelled.load(Ordering::Acquire) && Instant::now() < deadline)
        .filter_map(|pid| Some((pid, identity::identity(pid)?)))
        .collect()
}
#[cfg(target_os = "macos")]
fn process_lifetimes(cancelled: &AtomicBool, deadline: Instant) -> HashMap<i32, (u64, u64)> {
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return HashMap::new();
    }
    let mut pids = vec![0i32; (count as usize + 32).min(65536)];
    let count = unsafe {
        libc::proc_listallpids(
            pids.as_mut_ptr().cast(),
            std::mem::size_of_val(pids.as_slice()) as i32,
        )
    };
    pids.into_iter()
        .take(count.max(0) as usize)
        .take_while(|_| !cancelled.load(Ordering::Acquire) && Instant::now() < deadline)
        .filter_map(|pid| identity::identity(pid).map(|identity| (pid, identity)))
        .collect()
}
fn scan_ports(
    args: &[&str],
    cancelled: &AtomicBool,
    timeout: Duration,
) -> Result<Snapshot, String> {
    let child = Command::new(if cfg!(target_os = "linux") {
        "/usr/bin/lsof"
    } else {
        "/usr/sbin/lsof"
    })
    .args(args)
    .env("LC_ALL", "C")
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(|_| "Unable to start local port inspection.")?;
    collect(child, cancelled, timeout)
}
pub(crate) fn listening_for(pid: i32) -> Result<Vec<String>, String> {
    let pid_arg = pid.to_string();
    let snapshot = scan_ports(
        &[
            "-nP",
            "-a",
            "-p",
            &pid_arg,
            "-iTCP",
            "-sTCP:LISTEN",
            "-F0pcftPnT",
        ],
        &AtomicBool::new(false),
        TIMEOUT,
    )?;
    let mut endpoints = snapshot
        .entries
        .into_iter()
        .filter(|entry| entry.pid == pid && entry.protocol == "TCP")
        .map(|entry| {
            if entry.address.contains(':') {
                format!("[{}]:{}", entry.address, entry.port)
            } else {
                format!("{}:{}", entry.address, entry.port)
            }
        })
        .collect::<Vec<_>>();
    endpoints.sort_unstable();
    endpoints.dedup();
    Ok(endpoints)
}

pub fn inspect(cancelled: &AtomicBool) -> Result<Snapshot, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Local port inspection cancelled.".into());
    }
    let deadline = Instant::now() + TIMEOUT;
    let lifetimes = process_lifetimes(cancelled, deadline);
    if cancelled.load(Ordering::Acquire) {
        return Err("Local port inspection cancelled.".into());
    }
    if Instant::now() >= deadline {
        return Err("Local port inspection timed out.".into());
    }
    let mut result = scan_ports(
        #[cfg(target_os = "linux")]
        &["-nP", "-iTCP", "-iUDP", "-F0pcftPnT"],
        #[cfg(target_os = "macos")]
        &["-nP", "-iTCP", "-sTCP:LISTEN", "-iUDP", "-F0pcftPnT"],
        cancelled,
        deadline.saturating_duration_since(Instant::now()),
    )?;
    let mut executables = HashMap::new();
    for entry in &mut result.entries {
        if cancelled.load(Ordering::Acquire) {
            return Err("Local port inspection cancelled.".into());
        }
        if Instant::now() >= deadline {
            return Err("Local port inspection timed out.".into());
        }
        entry.signal_identity = lifetimes.get(&entry.pid).and_then(|started| {
            let token = crate::system_monitor::signal_identity(entry.pid)?;
            (identity::identity(entry.pid) == Some(*started)).then_some(token)
        });
        entry.executable = executables
            .entry(entry.pid)
            .or_insert_with(|| {
                lifetimes
                    .get(&entry.pid)
                    .and_then(|started| identity::verified_executable(entry.pid, *started))
            })
            .clone();
    }
    if cancelled.load(Ordering::Acquire) {
        return Err("Local port inspection cancelled.".into());
    }
    result.captured_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "Unable to timestamp local port data.")?
        .as_millis() as u64;
    Ok(result)
}

#[cfg(test)]
mod tests;
