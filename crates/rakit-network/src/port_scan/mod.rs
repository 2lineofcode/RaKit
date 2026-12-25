mod model;
use crate::{host_history::validate_host, process_wait::run_prepared};
pub use model::{PortResult, Snapshot};
use rakit_core::DataDir;
use std::{
    io::ErrorKind,
    net::Ipv4Addr,
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const TOTAL_PORTS: usize = u16::MAX as usize;
const CONCURRENCY: usize = 128;
const TIMEOUT: Duration = Duration::from_millis(500);

fn parse_address(text: &str) -> Result<Ipv4Addr, String> {
    text.lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("ip_address:")
                .and_then(|value| value.trim().parse().ok())
        })
        .ok_or("No IPv4 address was found for this host.".into())
}
pub(crate) fn resolve(host: &str, cancel: &AtomicBool) -> Result<Option<Ipv4Addr>, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }
    if let Ok(address) = host.parse::<Ipv4Addr>() {
        return Ok(Some(address));
    }
    let mut command = Command::new("/usr/bin/dscacheutil");
    command.args(["-q", "host", "-a", "name", host]);
    let output = run_prepared(command, cancel, Duration::from_secs(4));
    if cancel.load(Ordering::Acquire) {
        return Ok(None);
    }
    parse_address(&output?.stdout).map(Some)
}

fn check_port(address: Ipv4Addr, port: u16, timeout: Duration, cancel: &AtomicBool) -> PortResult {
    let started = Instant::now();
    let result = crate::ip_scanner::tcp::probe_with_timeout(address, &[port], cancel, timeout)
        .pop()
        .map_or_else(
            || Err(std::io::Error::from(ErrorKind::Interrupted)),
            |(_, result)| result,
        );
    match result {
        Ok(()) => PortResult {
            port,
            status: "open".into(),
            connect_ms: Some(started.elapsed().as_secs_f64() * 1000.0),
            message: "TCP connection established.".into(),
        },
        Err(error) => {
            let (status, message) = match error.kind() {
                ErrorKind::ConnectionRefused => ("closed", "Connection refused.".into()),
                ErrorKind::TimedOut | ErrorKind::WouldBlock => (
                    "timeout",
                    format!("No TCP response within {} ms.", timeout.as_millis()),
                ),
                _ => ("error", error.to_string()),
            };
            PortResult {
                port,
                status: status.into(),
                connect_ms: None,
                message,
            }
        }
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            status: "idle".into(),
            host: String::new(),
            address: None,
            total: 0,
            timeout_ms: TIMEOUT.as_millis() as u64,
            concurrency: CONCURRENCY,
            tested: 0,
            closed: 0,
            timeouts: 0,
            errors: 0,
            last_error: None,
            results: vec![],
            message: "Ready to scan.".into(),
        }
    }
}
fn scan_ports(
    cancel: &AtomicBool,
    data: &Mutex<Snapshot>,
    concurrency: usize,
    check: impl Fn(u16) -> PortResult + Sync,
) -> Result<(), String> {
    let next = AtomicUsize::new(1);
    thread::scope(|scope| -> Result<(), String> {
        for _ in 0..concurrency {
            let next = &next;
            let check = &check;
            thread::Builder::new()
                .name("tcp-port".into())
                .spawn_scoped(scope, move || {
                    while !cancel.load(Ordering::Relaxed) {
                        let port = next.fetch_add(1, Ordering::Relaxed);
                        if port > TOTAL_PORTS {
                            break;
                        }
                        let result = check(port as u16);
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let Ok(mut state) = data.lock() else {
                            break;
                        };
                        state.tested += 1;
                        match result.status.as_str() {
                            "open" => state.results.push(result),
                            "closed" => state.closed += 1,
                            "timeout" => state.timeouts += 1,
                            _ => {
                                state.errors += 1;
                                state.last_error = Some(result.message);
                            }
                        }
                    }
                })
                .map_err(|e| {
                    cancel.store(true, Ordering::Relaxed);
                    format!("Unable to start a scan worker: {e}")
                })?;
        }
        Ok(())
    })
}
fn scan(
    host: &str,
    cancel: &AtomicBool,
    data: &Mutex<Snapshot>,
    timeout_ms: u64,
    concurrency: usize,
) -> Result<(), String> {
    let Some(address) = resolve(host, cancel)? else {
        return Ok(());
    };
    {
        let mut state = data.lock().map_err(|_| "Port scan state lock failed.")?;
        state.address = Some(address);
        state.status = "running".into();
        state.message = "Scanning all 65,535 TCP ports…".into();
    }
    scan_ports(cancel, data, concurrency, |port| {
        check_port(address, port, Duration::from_millis(timeout_ms), cancel)
    })
}

pub fn initial(host: &str) -> Result<Snapshot, String> {
    Ok(Snapshot {
        status: "resolving".into(),
        host: validate_host(host)?,
        total: TOTAL_PORTS,
        message: "Resolving the target…".into(),
        ..Snapshot::default()
    })
}

pub fn run(
    data_dir: &DataDir,
    host: &str,
    cancel: &AtomicBool,
    data: &Mutex<Snapshot>,
) -> Result<(), String> {
    let host = validate_host(host)?;
    let saved = data_dir
        .read_small("settings.json", 1024 * 1024)
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let settings = saved.as_ref().and_then(|value| value.get("portScan"));
    let number = |key: &str, range: std::ops::RangeInclusive<u64>, default| {
        settings
            .and_then(|value| value.get(key))
            .and_then(|value| value.as_u64())
            .filter(|value| range.contains(value))
            .unwrap_or(default)
    };
    let timeout_ms = number("timeoutMs", 100..=5000, TIMEOUT.as_millis() as u64);
    let concurrency = number("concurrency", 1..=128, CONCURRENCY as u64) as usize;
    {
        let mut state = data.lock().map_err(|_| "Port scan state lock failed.")?;
        state.timeout_ms = timeout_ms;
        state.concurrency = concurrency;
    }
    let result = scan(&host, cancel, data, timeout_ms, concurrency);
    let mut state = data.lock().map_err(|_| "Port scan state lock failed.")?;
    match result {
        Err(error) => {
            state.status = "error".into();
            state.message = error;
        }
        Ok(()) if cancel.load(Ordering::Acquire) => {
            state.status = "cancelled".into();
            state.message = "Scan stopped; untested ports have no result.".into();
        }
        Ok(()) => {
            state.status = "completed".into();
            state.message = "Scan completed.".into();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn measures_a_loopback_listener() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let result = check_port(Ipv4Addr::LOCALHOST, port, TIMEOUT, &AtomicBool::new(false));
        assert_eq!(result.status, "open");
        assert!(result.connect_ms.is_some_and(|elapsed| elapsed >= 0.0));
    }

    #[test]
    fn cancelled_scan_reads_legacy_settings_and_makes_no_connections() {
        let home = tempfile::tempdir().unwrap();
        let profile = home.path().join("test");
        std::fs::create_dir(&profile).unwrap();
        let data = DataDir::new(home.path(), Some(&profile)).unwrap();
        std::fs::write(
            profile.join("settings.json"),
            r#"{"portScan":{"timeoutMs":200,"concurrency":4}}"#,
        )
        .unwrap();
        let state = Mutex::new(initial("127.0.0.1").unwrap());
        run(&data, "127.0.0.1", &AtomicBool::new(true), &state).unwrap();
        let state = state.into_inner().unwrap();
        assert_eq!((state.timeout_ms, state.concurrency), (200, 4));
        assert_eq!(state.tested, 0);
        assert_eq!(state.status, "cancelled");
    }

    #[test]
    fn checks_each_port_once() {
        let state = Mutex::new(Snapshot::default());
        scan_ports(&AtomicBool::new(false), &state, 4, |port| PortResult {
            port,
            status: "open".into(),
            connect_ms: None,
            message: String::new(),
        })
        .unwrap();
        let state = state.into_inner().unwrap();
        let mut ports = state
            .results
            .into_iter()
            .map(|row| row.port)
            .collect::<Vec<_>>();
        ports.sort_unstable();
        assert_eq!(state.tested, TOTAL_PORTS);
        assert!(ports.into_iter().eq(1..=u16::MAX));
    }
}
