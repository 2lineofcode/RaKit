use super::model::Host;
use crate::process_wait::run_prepared;
use std::process::Command;
use std::{
    io::ErrorKind,
    net::Ipv4Addr,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub(super) fn hostname(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let name = line.trim().strip_prefix("name:")?.trim();
        (!name.is_empty() && name.len() <= 253 && !name.chars().any(char::is_control))
            .then(|| name.to_string())
    })
}

pub(super) fn probe(
    ip: Ipv4Addr,
    ports: &[u16],
    cancel: &AtomicBool,
    identity: &super::identity::Identity,
) -> Host {
    let address = ip.to_string();
    let mut host = Host {
        address: address.clone(),
        hostname: None,
        name_source: None,
        device_model: None,
        latency_ms: None,
        open_ports: vec![],
        refused: 0,
        status: "noReply",
        error: None,
    };
    let args = ["-n", "-c", "1", "-W", "500", "-t", "1", &address].map(String::from);
    match run("/sbin/ping", &args, cancel, Duration::from_secs(2)) {
        Ok(output) if output.stderr.trim().is_empty() => match parse_output(&output.stdout) {
            Ok(latency) => host.latency_ms = latency,
            Err(error) => host.error = Some(error),
        },
        Ok(output) => host.error = Some(output.stderr.chars().take(512).collect()),
        Err(error) => host.error = Some(error),
    }
    for (port, result) in super::tcp::probe(ip, ports, cancel) {
        match result {
            Ok(()) => host.open_ports.push(port),
            Err(error) => match error.kind() {
                ErrorKind::ConnectionRefused => host.refused += 1,
                ErrorKind::TimedOut | ErrorKind::WouldBlock => {}
                _ => host.error = Some(error.to_string()),
            },
        }
    }
    host.status = if host.latency_ms.is_some() || !host.open_ports.is_empty() || host.refused > 0 {
        "responded"
    } else if host.error.is_some() {
        "error"
    } else {
        "noReply"
    };
    if cancel.load(Ordering::Acquire) || identity.local_host(ip, &mut host) {
        return host;
    }
    if host.status == "responded" {
        let args = ["-q", "host", "-a", "ip_address", &address].map(String::from);
        if let Ok(output) = run(
            "/usr/bin/dscacheutil",
            &args,
            cancel,
            Duration::from_secs(1),
        ) {
            if output.success {
                host.hostname = hostname(&output.stdout);
                if host.hostname.is_some() {
                    host.name_source = Some("system");
                }
            }
        }
    }
    if host.status == "responded" && host.hostname.is_none() && !cancel.load(Ordering::Acquire) {
        host.hostname = super::identity::mdns_name(identity, ip, cancel);
        if host.hostname.is_some() {
            host.name_source = Some("mdns");
        }
    }
    host
}

fn run(
    path: &str,
    args: &[String],
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<crate::process_wait::CommandOutput, String> {
    let mut command = Command::new(path);
    command.args(args);
    run_prepared(command, cancel, timeout)
}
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
                .find(|line| line.starts_with("round-trip "))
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
