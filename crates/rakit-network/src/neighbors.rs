//! Passive inventory. Never solicit neighbors or perform network name resolution.
use serde::Deserialize;
use std::{
    collections::HashMap, net::IpAddr, process::Command, sync::atomic::AtomicBool, time::Duration,
};

#[derive(Deserialize, Debug, Clone)]
pub struct Neighbor {
    #[serde(rename = "dst")]
    pub address: IpAddr,
    pub dev: String,
    #[serde(default, rename = "lladdr")]
    pub mac: String,
    #[serde(default)]
    state: Vec<String>,
    #[serde(skip)]
    pub hostname: String,
}

impl Neighbor {
    pub fn status(&self) -> &'static str {
        match self.state.first().map(String::as_str) {
            Some("REACHABLE") => "Reachable",
            Some("FAILED") => "Unreachable",
            Some("PERMANENT") => "Static",
            Some("STALE") => "Stale",
            Some("DELAY" | "PROBE" | "INCOMPLETE") => "Pending",
            _ => "Unknown",
        }
    }
}

fn parse(raw: &str) -> Result<Vec<Neighbor>, String> {
    let mut rows: Vec<Neighbor> =
        serde_json::from_str(raw).map_err(|_| "Invalid neighbor table.")?;
    rows.retain(|r| {
        !r.address.is_unspecified() && !r.address.is_multicast() && !r.address.is_loopback()
    });
    rows.sort_by(|a, b| (&a.dev, a.address).cmp(&(&b.dev, b.address)));
    rows.dedup_by(|a, b| a.dev == b.dev && a.address == b.address);
    Ok(rows)
}

fn names(rows: &mut [Neighbor], hosts: &str, cache: &str) {
    let mut local = HashMap::new();
    for line in hosts.lines() {
        let mut fields = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_whitespace();
        if let (Some(ip), Some(name)) = (
            fields.next().and_then(|s| s.parse::<IpAddr>().ok()),
            fields.next(),
        ) {
            local.entry(ip).or_insert(name);
        }
    }
    for line in cache.lines() {
        if let Some((address, name)) = line.trim().split_once(": ")
            && let Ok(ip) = address.parse::<IpAddr>()
            && let Some(host) = name.split_whitespace().next()
            && host.len() <= 254
            && host
                .trim_end_matches('.')
                .to_ascii_lowercase()
                .ends_with(".local")
            && !host.chars().any(char::is_control)
        {
            local.entry(ip).or_insert(host);
        }
    }
    for row in rows {
        if let Some(name) = local.get(&row.address) {
            row.hostname = (*name).into();
        }
    }
}

pub fn inspect(cancel: &AtomicBool) -> Result<Vec<Neighbor>, String> {
    use crate::process_wait::run_prepared;
    let mut ip = Command::new("/usr/bin/ip");
    ip.args(["-j", "neigh", "show"]);
    let table = run_prepared(ip, cancel, Duration::from_secs(2))
        .map_err(|_| "Unable to read neighbors. Check iproute2.")?;
    if !table.success {
        return Err("Unable to read neighbors. Check iproute2.".into());
    }
    let mut rows = parse(&table.stdout)?;
    if rows.is_empty() {
        return Ok(rows);
    }
    let mut lookup = Command::new("/usr/bin/resolvectl");
    lookup
        .env("LC_ALL", "C")
        .args([
            "--network=no",
            "--synthesize=no",
            "--protocol=mdns",
            "--legend=no",
            "query",
        ])
        .args(rows.iter().take(256).map(|r| r.address.to_string()));
    // Mixed hits and misses return nonzero, but stdout still contains the hits.
    let cache = run_prepared(lookup, cancel, Duration::from_secs(2))
        .map(|r| r.stdout)
        .unwrap_or_default();
    use std::io::Read;
    let mut hosts = String::new();
    if let Ok(file) = std::fs::File::open("/etc/hosts") {
        let _ = file.take(1024 * 1024).read_to_string(&mut hosts);
    }
    names(&mut rows, &hosts, &cache);
    Ok(rows)
}

#[test]
fn distinguishes_interfaces_states_and_cached_names() {
    let mut rows=parse(r#"[{"dst":"192.0.2.1","dev":"eth0","lladdr":"02:00:00:00:00:01","state":["STALE"]},{"dst":"2001:db8::2","dev":"eth0","state":["REACHABLE"]},{"dst":"192.0.2.1","dev":"eth1","state":["FAILED"]},{"dst":"ff02::1","dev":"eth1"}]"#).unwrap();
    names(
        &mut rows,
        "192.0.2.1 printer # alias",
        "2001:db8::2: laptop.local -- link: eth0\n192.0.2.1: other.local",
    );
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].hostname, "printer");
    assert_eq!(rows[0].status(), "Stale");
    assert_eq!(rows[1].hostname, "laptop.local");
    assert_eq!(rows[2].status(), "Unreachable");
    assert!(parse("invalid").is_err());
}

#[test]
fn linux_neighbor_cache_is_readable_and_cancellable() {
    if !std::path::Path::new("/usr/bin/ip").exists() {
        return;
    }
    let rows = inspect(&AtomicBool::new(false)).unwrap();
    assert!(rows.iter().all(|r| !r.address.is_multicast()));
    assert!(inspect(&AtomicBool::new(true)).is_err());
}
