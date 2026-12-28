mod model;
mod storage;

pub use crate::host_history::{load as hosts, validate_host};
use crate::process_wait::nonblocking;
pub use model::{HistoryEntry, Hop, Probe, Snapshot};
use rakit_core::DataDir;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read},
    net::Ipv4Addr,
    process::{Child, Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
pub use storage::{history, remove_history};

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    pub max_hops: u8,
    pub wait_seconds: u8,
    pub save_history: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_hops: 30,
            wait_seconds: 1,
            save_history: true,
        }
    }
}

impl Options {
    pub fn load(data: &DataDir) -> Self {
        let root: serde_json::Value = data
            .read_small("settings.json", 8192)
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let mut options = Self::default();
        if let Some(hops) = root["traceroute"]["maxHops"]
            .as_u64()
            .filter(|n| (1..=30).contains(n))
        {
            options.max_hops = hops as u8;
        }
        if let Some(seconds) = root["traceroute"]["waitSeconds"]
            .as_u64()
            .filter(|n| (1..=5).contains(n))
        {
            options.wait_seconds = seconds as u8;
        }
        if let Some(save) = root["traceroute"]["saveHistory"].as_bool() {
            options.save_history = save;
        }
        options
    }

    pub fn save(self, data: &DataDir) -> Result<(), String> {
        if !data.is_writable() {
            return Err("This profile is read-only.".into());
        }
        self.validate()?;
        rakit_core::settings::update_many(
            data,
            vec![
                ("/traceroute/maxHops", self.max_hops.into()),
                ("/traceroute/waitSeconds", self.wait_seconds.into()),
                ("/traceroute/saveHistory", self.save_history.into()),
            ],
        )
        .map(|_| ())
        .map_err(str::to_owned)
    }

    fn validate(self) -> Result<(), String> {
        if !(1..=MAX_HOPS).contains(&self.max_hops) || !(1..=5).contains(&self.wait_seconds) {
            return Err("A setting is outside its supported range.".into());
        }
        Ok(())
    }
}

const MAX_HOPS: u8 = 30;
const OUTPUT_LIMIT: usize = 64 * 1024;

fn parse_hop(line: &str) -> Result<Option<Hop>, String> {
    let mut tokens = line.split_whitespace();
    let Some(ttl) = tokens.next().and_then(|s| s.parse::<u8>().ok()) else {
        return Ok(None);
    };
    if !(1..=MAX_HOPS).contains(&ttl) {
        return Err("Unexpected traceroute output.".into());
    }
    let mut address = None;
    let mut probes: Vec<Probe> = vec![];
    while let Some(token) = tokens.next() {
        if token == "*" {
            probes.push(Probe {
                address: None,
                rtt_ms: None,
                annotation: None,
            });
        } else if let Ok(ip) = token.parse::<Ipv4Addr>() {
            address = Some(ip);
        } else if token.starts_with('!') && token.len() <= 16 {
            let probe = probes.last_mut().ok_or("Unexpected traceroute output.")?;
            probe.annotation = Some(token.into());
        } else {
            let rtt = token
                .parse::<f64>()
                .map_err(|_| "Unexpected traceroute output.")?;
            if !rtt.is_finite() || rtt < 0.0 || address.is_none() || tokens.next() != Some("ms") {
                return Err("Unexpected traceroute output.".into());
            }
            probes.push(Probe {
                address,
                rtt_ms: Some(rtt),
                annotation: None,
            });
        }
    }
    if probes.len() != 3 {
        return Err("Unexpected traceroute output.".into());
    }
    Ok(Some(Hop { ttl, probes }))
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            status: "idle".into(),
            host: String::new(),
            address: None,
            hops: vec![],
            error: None,
            max_hops: 30,
            wait_seconds: 1,
            save_history: true,
            history_id: None,
            history_error: None,
        }
    }
}
impl Snapshot {
    pub(crate) fn validate_saved(&self) -> Result<(), String> {
        let valid = ["reached", "incomplete"].contains(&self.status.as_str())
            && validate_host(&self.host).is_ok()
            && self.address.is_some()
            && (1..=MAX_HOPS).contains(&self.max_hops)
            && (1..=5).contains(&self.wait_seconds)
            && !self.hops.is_empty()
            && self.hops.len() <= self.max_hops as usize
            && self.error.is_none()
            && self.history_error.is_none()
            && self.hops.iter().enumerate().all(|(i, hop)| {
                hop.ttl as usize == i + 1
                    && hop.probes.len() == 3
                    && hop.probes.iter().all(|p| match p.rtt_ms {
                        Some(rtt) => {
                            rtt.is_finite()
                                && rtt >= 0.0
                                && p.address.is_some()
                                && p.annotation
                                    .as_ref()
                                    .is_none_or(|v| v.starts_with('!') && v.len() <= 16)
                        }
                        None => p.address.is_none() && p.annotation.is_none(),
                    })
            })
            && (self.status == "reached") == reached(self);
        if valid {
            Ok(())
        } else {
            Err("Invalid saved traceroute result.".into())
        }
    }
}

struct OwnedChild(Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn drain(pipe: &mut impl Read, bytes: &mut Vec<u8>) -> Result<(), String> {
    let mut buffer = [0; 4096];
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                bytes.extend_from_slice(&buffer[..n]);
                if bytes.len() > OUTPUT_LIMIT {
                    return Err("Traceroute output exceeded the size limit.".into());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err("Unable to read traceroute output.".into()),
        }
    }
}
fn collect(
    mut child: OwnedChild,
    cancel: &AtomicBool,
    timeout: Duration,
    mut receive: impl FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let mut output = child
        .0
        .stdout
        .take()
        .ok_or("Unable to read traceroute output.")?;
    let mut diagnostics = child
        .0
        .stderr
        .take()
        .ok_or("Unable to read traceroute output.")?;
    nonblocking(&output)?;
    nonblocking(&diagnostics)?;
    let deadline = Instant::now() + timeout;
    let mut bytes = vec![];
    let mut errors = vec![];
    let mut consumed = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("Traceroute timed out.".into());
        }
        drain(&mut output, &mut bytes)?;
        drain(&mut diagnostics, &mut errors)?;
        let exit = child
            .0
            .try_wait()
            .map_err(|_| "Traceroute worker failed.")?;
        if exit.is_some() {
            drain(&mut output, &mut bytes)?;
            drain(&mut diagnostics, &mut errors)?;
        }
        while consumed < bytes.len() {
            let end = bytes[consumed..]
                .iter()
                .position(|b| *b == b'\n')
                .map(|n| consumed + n);
            let Some(end) = end.or_else(|| exit.is_some().then_some(bytes.len())) else {
                break;
            };
            let line = std::str::from_utf8(&bytes[consumed..end])
                .map_err(|_| "Unexpected traceroute output.")?;
            receive(line)?;
            consumed = (end + 1).min(bytes.len());
        }
        if let Some(exit) = exit {
            if !exit.success() {
                return Err(format!("Traceroute exited with {exit}."));
            }
            return Ok(());
        }
        thread::sleep(Duration::from_millis(20));
    }
}
fn trace(host: &str, cancel: &AtomicBool, data: &Mutex<Snapshot>) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let address: std::net::Ipv4Addr = {
        let mut command = Command::new("/usr/bin/getent");
        command.args(["ahostsv4", "--", host]);
        let result = crate::process_wait::run_prepared(command, cancel, Duration::from_secs(4))?;
        result
            .stdout
            .split_whitespace()
            .next()
            .and_then(|ip| ip.parse().ok())
            .ok_or("No IPv4 address was found for this host.")?
    };
    #[cfg(target_os = "macos")]
    let Some(address) = crate::port_scan::resolve(host, cancel)? else {
        return Ok(());
    };
    if cancel.load(Ordering::Relaxed) {
        return Ok(());
    }
    {
        let mut state = data.lock().map_err(|_| "Traceroute state lock failed.")?;
        state.address = Some(address);
        state.status = "running".into();
    }
    let (max_hops, wait_seconds) = {
        let state = data.lock().map_err(|_| "Traceroute state lock failed.")?;
        (state.max_hops, state.wait_seconds)
    };
    #[cfg(target_os = "linux")]
    let program = {
        let system = std::path::PathBuf::from("/usr/bin/traceroute");
        if system.is_file() {
            system
        } else {
            std::env::home_dir()
                .filter(|home| home.is_absolute())
                .map(|home| home.join(".local/bin/traceroute"))
                .unwrap_or(system)
        }
    };
    #[cfg(not(target_os = "linux"))]
    let program = "/usr/sbin/traceroute";
    let child = Command::new(program)
        .args([
            "-n",
            "-m",
            &max_hops.to_string(),
            "-q",
            "3",
            "-w",
            &wait_seconds.to_string(),
            &address.to_string(),
        ])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Unable to start traceroute: {e}"))?;
    collect(
        OwnedChild(child),
        cancel,
        Duration::from_secs(u64::from(max_hops) * 3 * u64::from(wait_seconds) + 15),
        |line| {
            if let Some(hop) = parse_hop(line)? {
                let mut state = data.lock().unwrap();
                if hop.ttl as usize != state.hops.len() + 1 || hop.ttl > state.max_hops {
                    return Err("Unexpected traceroute output.".into());
                }
                state.hops.push(hop);
            }
            Ok(())
        },
    )?;
    if !cancel.load(Ordering::Acquire) && data.lock().unwrap().hops.is_empty() {
        return Err("Traceroute returned no hops.".into());
    }
    Ok(())
}
pub fn reached(state: &Snapshot) -> bool {
    state.address.is_some()
        && state.hops.iter().flat_map(|hop| &hop.probes).any(|probe| {
            probe.address == state.address
                && probe.rtt_ms.is_some()
                && probe.annotation.as_deref().is_none_or(|s| s == "!")
        })
}

pub fn run(
    profile: &DataDir,
    host: &str,
    options: Options,
    cancel: &AtomicBool,
    snapshot: &Mutex<Snapshot>,
) -> Result<Snapshot, String> {
    let host = validate_host(host)?;
    options.validate()?;
    *snapshot.lock().unwrap() = Snapshot {
        status: "resolving".into(),
        host: host.clone(),
        max_hops: options.max_hops,
        wait_seconds: options.wait_seconds,
        save_history: options.save_history,
        ..Snapshot::default()
    };
    let host_error = if profile.is_writable() {
        crate::host_history::remember(profile, &host).err()
    } else {
        None
    };
    let traced = if cancel.load(Ordering::Acquire) {
        Ok(())
    } else {
        trace(&host, cancel, snapshot)
    };
    let mut result = snapshot.lock().unwrap().clone();
    result.status = if cancel.load(Ordering::Acquire) {
        "cancelled"
    } else if let Err(error) = traced {
        result.error = Some(error);
        "error"
    } else if reached(&result) {
        "reached"
    } else {
        "incomplete"
    }
    .into();
    if options.save_history && matches!(result.status.as_str(), "reached" | "incomplete") {
        match storage::save(profile, &result) {
            Ok(id) => result.history_id = Some(id),
            Err(error) => {
                result.history_error = Some(format!("Unable to save traceroute result: {error}"))
            }
        }
    }
    if let Some(error) = host_error {
        let warning = format!("Unable to remember this host: {error}");
        result.history_error = Some(match result.history_error.take() {
            Some(previous) => format!("{previous} {warning}"),
            None => warning,
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(target_os = "linux")]
    fn linux_traceroute_reaches_loopback() {
        if !std::path::Path::new("/usr/bin/traceroute").is_file()
            && !std::env::home_dir()
                .is_some_and(|home| home.join(".local/bin/traceroute").is_file())
        {
            return;
        }
        let data = Mutex::new(Snapshot {
            max_hops: 1,
            ..Default::default()
        });
        trace("127.0.0.1", &AtomicBool::new(false), &data).unwrap();
        assert!(reached(&data.lock().unwrap()));
    }
    #[test]
    fn collects_multi_router_hops_and_keeps_complete_hops_on_parser_failure() {
        let data = Mutex::new(Snapshot::default());
        let cancel = AtomicBool::new(false);
        let child = Command::new("/bin/sh")
            .args([
                "-c",
                "printf '%s\\n' '1 192.0.2.1 0 ms * 192.0.2.2 3.0 ms !H' '2 192.0.2.3 NaN ms * *'",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let result = collect(OwnedChild(child), &cancel, Duration::from_secs(2), |line| {
            if let Some(hop) = parse_hop(line)? {
                data.lock().unwrap().hops.push(hop);
            }
            Ok(())
        });
        assert!(result.is_err());
        let snapshot = data.into_inner().unwrap();
        assert_eq!(snapshot.hops.len(), 1);
        let probes = &snapshot.hops[0].probes;
        assert_eq!(probes[0].rtt_ms, Some(0.0));
        assert_eq!(probes[1].rtt_ms, None);
        assert_eq!(probes[2].address, Some(Ipv4Addr::new(192, 0, 2, 2)));
        assert_eq!(probes[2].annotation.as_deref(), Some("!H"));
        assert!(validate_host("-n").is_err());
    }

    #[test]
    fn cancels_and_reaps_child() {
        let child = Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id();
        let cancel = AtomicBool::new(true);
        collect(OwnedChild(child), &cancel, Duration::from_secs(2), |_| {
            Ok(())
        })
        .unwrap();
        // SAFETY: waitpid checks a recorded child PID and accepts a null status pointer.
        assert_eq!(
            unsafe { libc::waitpid(pid as i32, std::ptr::null_mut(), libc::WNOHANG) },
            -1
        );
        assert_eq!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
    }

    #[test]
    fn legacy_fixture_round_trips_and_retains_only_the_latest_results() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("test");
        let data = DataDir::new(home.path(), Some(&root)).unwrap();
        // Snapshot from the legacy RaKit storage fixture.
        let fixture = serde_json::json!({
            "status":"reached", "host":"example.com", "address":"192.0.2.1",
            "maxHops":12, "waitSeconds":2, "saveHistory":true, "historyId":null,
            "historyError":null, "error":null, "hops":[{"ttl":1,"probes":[
                {"address":"192.0.2.1","rttMs":1.5,"annotation":null},
                {"address":null,"rttMs":null,"annotation":null},
                {"address":"192.0.2.1","rttMs":2.5,"annotation":null}
            ]}]
        });
        let db = rakit_core::layout::open(&data).unwrap();
        db.execute(
            "INSERT INTO traceroute_results(result_json) VALUES (?1)",
            [fixture.to_string()],
        )
        .unwrap();
        let mut rows = history(&data).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, 1);
        rows[0].result.history_id = None;
        for _ in 0..100 {
            storage::save(&data, &rows[0].result).unwrap();
        }
        let json: String = db
            .query_row(
                "SELECT result_json FROM traceroute_results WHERE id = 101",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).unwrap(),
            fixture
        );
        let rows = history(&data).unwrap();
        assert_eq!(rows.len(), 100);
        assert_eq!(rows[99].id, 2);
        remove_history(&data, Some(101)).unwrap();
        assert_eq!(history(&data).unwrap()[0].id, 100);
        remove_history(&data, None).unwrap();
        assert!(history(&data).unwrap().is_empty());
        assert_eq!(
            crate::host_history::load(&data).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn options_use_the_legacy_keys_and_leave_other_settings_intact() {
        let home = tempfile::tempdir().unwrap();
        let data = DataDir::new(home.path(), Some(home.path())).unwrap();
        let file = home.path().join("settings.json");
        std::fs::write(&file, r#"{"traceroute":{"maxHops":12,"waitSeconds":7,"saveHistory":false,"future":true},"theme":"other"}"#).unwrap();
        let loaded = Options::load(&data);
        assert_eq!(
            (loaded.max_hops, loaded.wait_seconds, loaded.save_history),
            (12, 1, false)
        );
        Options::default().save(&data).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        assert_eq!(
            saved["traceroute"],
            serde_json::json!({
                "maxHops":30, "waitSeconds":1, "saveHistory":true, "future":true
            })
        );
        assert_eq!(saved["theme"], "other");
        let normal = DataDir::new(home.path(), None).unwrap();
        assert!(Options::default().save(&normal).is_err());
        assert!(remove_history(&normal, None).is_err());
        assert!(!normal.root().exists());
    }
}
