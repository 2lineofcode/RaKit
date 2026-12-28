use crate::process_wait::run_prepared;
use std::{
    process::Command,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub(super) fn probe(host: &str, cancel: &AtomicBool) -> Result<Option<Option<f64>>, String> {
    #[cfg(target_os = "linux")]
    let mut command = Command::new("/usr/bin/ping");
    #[cfg(target_os = "macos")]
    let mut command = Command::new("/sbin/ping");
    #[cfg(target_os = "linux")]
    command.args(["-n", "-c", "1", "-W", "1", "-w", "2", host]);
    #[cfg(target_os = "macos")]
    command.args(["-n", "-c", "1", "-W", "1000", "-t", "2", host]);
    let result = run_prepared(command, cancel, Duration::from_secs(4));
    if cancel.load(Ordering::Acquire) {
        return Ok(None);
    }
    let output = result?;
    if !output.stderr.trim().is_empty() {
        return Err(output.stderr.trim().into());
    }
    if !output.stdout_valid_utf8 {
        return Err("Invalid ping output.".into());
    }
    parse_output(&output.stdout).map(Some)
}

// Parse the summary rather than individual replies, including replies received after -W.
pub(crate) fn parse_output(text: &str) -> Result<Option<f64>, String> {
    let counts = text
        .lines()
        .find(|line| line.contains("packets transmitted,"))
        .ok_or("Ping did not return packet statistics.")?;
    let fields: Vec<_> = counts.split_whitespace().collect();
    if fields.first() != Some(&"1") || fields.get(3).is_none() {
        return Err("Unsupported ping statistics.".into());
    }
    match fields[3] {
        "0" => Ok(None),
        "1" => {
            let summary = text
                .lines()
                .find(|line| {
                    line.starts_with("round-trip ")
                        || cfg!(target_os = "linux") && line.starts_with("rtt ")
                })
                .and_then(|line| line.split_once(" = "))
                .map(|(_, value)| value)
                .ok_or("Ping reply has no latency measurement.")?;
            let ms = summary
                .split('/')
                .nth(1)
                .and_then(|n| n.parse::<f64>().ok())
                .filter(|ms| ms.is_finite() && *ms >= 0.0)
                .ok_or("Invalid ping latency measurement.")?;
            Ok(Some(ms))
        }
        _ => Err("Unsupported ping reply count.".into()),
    }
}
