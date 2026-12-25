use super::*;
use std::{
    collections::HashSet,
    net::TcpListener,
    time::{Duration, Instant},
};

pub(super) fn row(ip: Ipv4Addr) -> model::Host {
    model::Host {
        address: ip.to_string(),
        hostname: None,
        name_source: None,
        device_model: None,
        latency_ms: Some(0.0),
        open_ports: vec![],
        refused: 0,
        status: "responded",
        error: None,
    }
}
#[test]
fn scanner_covers_each_address_once_and_retains_measured_zero() {
    let data = Mutex::new(Snapshot::default());
    let (first, last) = range::parse_range("192.0.2.1-192.0.2.200").unwrap();
    scan(first, last, &AtomicBool::new(false), &data, row).unwrap();
    let state = data.lock().unwrap();
    assert_eq!(state.tested, 200);
    assert_eq!(state.responding, 200);
    assert_eq!(
        state
            .results
            .iter()
            .map(|r| &r.address)
            .collect::<HashSet<_>>()
            .len(),
        200
    );
    assert!(state.results.iter().all(|row| row.latency_ms == Some(0.0)));
}
#[test]
fn cancellation_keeps_unchecked_hosts_out_of_results() {
    let data = Mutex::new(Snapshot::default());
    let cancel = AtomicBool::new(true);
    let (first, last) = range::parse_range("192.0.2.0/24").unwrap();
    scan(first, last, &cancel, &data, |_| panic!("cancelled probe")).unwrap();
    assert_eq!(data.lock().unwrap().tested, 0);
    cancel.store(false, Ordering::Release);
    scan(first, last, &cancel, &data, |ip| {
        cancel.store(true, Ordering::Release);
        row(ip)
    })
    .unwrap();
    assert_eq!(data.lock().unwrap().tested, 0);
}
#[test]
fn scan_counts_responses_separately_from_errors_and_silence() {
    let data = Mutex::new(Snapshot::default());
    let (first, last) = range::parse_range("192.0.2.1-192.0.2.3").unwrap();
    scan(first, last, &AtomicBool::new(false), &data, |ip| {
        let mut result = row(ip);
        result.status = match ip.octets()[3] {
            1 => "responded",
            2 => "noReply",
            _ => "error",
        };
        result
    })
    .unwrap();
    let state = data.lock().unwrap();
    assert_eq!(
        (state.tested, state.responding, state.results.len()),
        (3, 1, 3)
    );
}
#[test]
fn real_loopback_probe_opens_only_the_requested_listener_and_cancels() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let result = probe::probe(
        Ipv4Addr::LOCALHOST,
        &[port],
        &AtomicBool::new(false),
        &identity::Identity::load(),
    );
    assert_eq!(result.status, "responded");
    assert_eq!(result.open_ports, [port]);
    assert!(result.latency_ms.is_some(), "{result:?}");
    let started = Instant::now();
    let result = probe::probe(
        Ipv4Addr::LOCALHOST,
        &[port],
        &AtomicBool::new(true),
        &identity::Identity::load(),
    );
    assert!(result.open_ports.is_empty());
    assert!(started.elapsed() < Duration::from_secs(1));
}
#[test]
fn hostnames_are_optional_bounded_and_plain_text() {
    assert_eq!(
        probe::hostname("ip_address: 192.0.2.1\nname: router.local\n"),
        Some("router.local".into())
    );
    assert_eq!(probe::hostname("name: \n"), None);
    assert_eq!(probe::hostname(&format!("name: {}", "x".repeat(254))), None);
    assert_eq!(probe::hostname("name: bad\u{7}name"), None);
    let _ = range::local_subnets().unwrap();
}
