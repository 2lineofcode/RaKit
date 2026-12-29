use super::*;
fn fixture(script: &str) -> Child {
    Command::new("/bin/sh")
        .args(["-c", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}
#[test]
fn parses_global_ipv4_ipv6_wildcards_and_udp_without_established_tcp_or_unassigned_ports() {
    let data = b"p42\0cnode\0\nf3\0tIPv4\0PTCP\0n127.0.0.1:3000\0TST=LISTEN\0\nf4\0tIPv6\0PTCP\0n*:3000\0TST=LISTEN\0\nf5\0tIPv4\0PTCP\0n127.0.0.1:3001->127.0.0.1:80\0TST=ESTABLISHED\0\nf6\0tIPv6\0PUDP\0n[::1]:5353\0\nf7\0tIPv4\0PUDP\0n192.0.2.1:5000->198.51.100.1:443\0\nf8\0tIPv4\0PUDP\0n*:*\0\np43\0cother\0\nf3\0tIPv4\0PTCP\0n*:3000\0TST=LISTEN\0\n";
    let result = parse(data).unwrap();
    assert_eq!(result.entries.len(), 5);
    assert_eq!(
        result
            .entries
            .iter()
            .filter(|entry| entry.protocol == "TCP")
            .count(),
        3
    );
    let udp = result
        .entries
        .iter()
        .find(|entry| entry.port == 5000)
        .unwrap();
    assert_eq!(
        (udp.pid, udp.address.as_str(), udp.state.as_str()),
        (42, "192.0.2.1", "bound")
    );
    assert!(
        result
            .entries
            .iter()
            .any(|entry| entry.address == "::1" && entry.family == "IPv6")
    );
    assert!(
        result
            .entries
            .iter()
            .all(|entry| entry.executable.is_none())
    );
    assert!(!result.truncated);
}
#[test]
fn dedupes_fd_aliases_without_merging_processes_or_address_families() {
    let data = b"p42\0cnode\0\nf3\0tIPv4\0PTCP\0n*:3000\0TST=LISTEN\0\nf4\0tIPv4\0PTCP\0n*:3000\0TST=LISTEN\0\nf5\0tIPv6\0PTCP\0n*:3000\0TST=LISTEN\0\np43\0cnode\0\nf3\0tIPv4\0PTCP\0n*:3000\0TST=LISTEN\0\n";
    let result = parse(data).unwrap();
    assert_eq!(result.entries.len(), 3);
    assert_eq!(
        result
            .entries
            .iter()
            .filter(|entry| entry.pid == 42)
            .count(),
        2
    );
    assert_eq!(
        result
            .entries
            .iter()
            .filter(|entry| entry.pid == 43)
            .count(),
        1
    );
}
#[test]
fn rejects_malformed_fields_and_skips_missing_or_non_numeric_endpoints() {
    for endpoint in [
        "*:0",
        "*:65536",
        "*:http",
        "127.0.0.1",
        "example.com:80",
        "[::1]:*",
        "[::1]:",
        "[fe80::1%]:80",
    ] {
        assert!(super::endpoint(endpoint).is_none(), "{endpoint}");
    }
    assert_eq!(
        endpoint("[fe80::1%en0]:53"),
        Some(("fe80::1%en0".into(), 53))
    );
    for data in [
        b"pnot-a-pid\0".as_slice(),
        b"p0\0",
        b"p42\0cBAD\x1b\0",
        b"\xff\0",
    ] {
        assert!(parse(data).is_err());
    }
    let result =
        parse(b"p42\0cnode\0\nf1\0tIPv4\0PTCP\0TST=LISTEN\0\nf2\0tIPv4\0PTCP\0n*:80\0").unwrap();
    assert!(result.entries.is_empty());
    assert!(parse(b"").unwrap().entries.is_empty());
}
#[test]
fn row_and_output_limits_are_explicit() {
    let mut bytes = b"p42\0cnode\0\n".to_vec();
    for port in 1..=ROW_LIMIT + 1 {
        bytes.extend_from_slice(
            format!("f{port}\0tIPv4\0PTCP\0n*:{port}\0TST=LISTEN\0\n").as_bytes(),
        );
    }
    let result = parse(&bytes).unwrap();
    assert_eq!(result.entries.len(), ROW_LIMIT);
    assert!(result.truncated);
    for script in [
        format!("/usr/bin/head -c {} /dev/zero", OUTPUT_LIMIT + 1),
        format!("/usr/bin/head -c {} /dev/zero >&2", DIAGNOSTIC_LIMIT + 1),
    ] {
        assert_eq!(
            collect(fixture(&script), &AtomicBool::new(false), TIMEOUT).unwrap_err(),
            "Local port data exceeded the size limit."
        );
    }
}
#[test]
fn deadlines_cancellation_and_read_failures_reap_owned_children() {
    let child = fixture("exec /bin/sleep 10");
    let pid = child.id();
    assert_eq!(
        collect(child, &AtomicBool::new(false), Duration::from_millis(20)).unwrap_err(),
        "Local port inspection timed out."
    );
    assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
    let child = fixture("exec /bin/sleep 10");
    let pid = child.id();
    assert_eq!(
        collect(child, &AtomicBool::new(true), TIMEOUT).unwrap_err(),
        "Local port inspection cancelled."
    );
    assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
    let mut child = fixture("exec /bin/sleep 10");
    let pid = child.id();
    drop(child.stdout.take());
    assert!(collect(child, &AtomicBool::new(false), TIMEOUT).is_err());
    assert_eq!(unsafe { libc::kill(pid as i32, 0) }, -1);
}
#[test]
fn distinguishes_empty_from_restricted_or_failed_inspections() {
    let result = collect(fixture("exit 1"), &AtomicBool::new(false), TIMEOUT).unwrap();
    assert!(result.entries.is_empty());
    assert!(!result.restricted);
    assert!(result.captured_at > 0);
    let script = "printf 'p42\\000cnode\\000\\nf3\\000tIPv4\\000PTCP\\000n*:3000\\000TST=LISTEN\\000\\n'; printf 'lsof: access restricted' >&2; exit 1";
    let result = collect(fixture(script), &AtomicBool::new(false), TIMEOUT).unwrap();
    assert_eq!(result.entries.len(), 1);
    assert!(result.restricted);
    assert!(
        collect(
            fixture("printf 'permission denied' >&2; exit 1"),
            &AtomicBool::new(false),
            TIMEOUT
        )
        .is_err()
    );
    assert!(collect(fixture("exit 2"), &AtomicBool::new(false), TIMEOUT).is_err());
}
#[test]
fn real_lsof_finds_owned_tcp_and_udp_but_excludes_connected_tcp() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (accepted, _) = listener.accept().unwrap();
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let result = inspect(&AtomicBool::new(false)).unwrap();
    let pid = std::process::id() as i32;
    let entries: Vec<_> = result
        .entries
        .iter()
        .filter(|entry| entry.pid == pid)
        .collect();
    assert!(entries.iter().any(|entry| entry.protocol == "TCP"
        && entry.port == listener.local_addr().unwrap().port()
        && entry.state == "listening"));
    assert!(entries.iter().any(|entry| entry.protocol == "UDP"
        && entry.port == udp.local_addr().unwrap().port()
        && entry.state == "bound"));
    assert!(
        !entries
            .iter()
            .any(|entry| entry.protocol == "TCP"
                && entry.port == client.local_addr().unwrap().port())
    );
    assert!(entries.iter().all(|entry| entry.signal_identity.is_none()));
    assert!(super::identity::verified_executable(pid, (0, 0)).is_none());
    assert!(entries.iter().all(|entry| {
        entry
            .executable
            .as_ref()
            .is_some_and(|path| path.starts_with('/'))
    }));
    drop((accepted, client, listener, udp));
}

#[cfg(target_os = "linux")]
#[test]
fn termination_rejects_stale_process_identity() {
    use crate::system_monitor::{self, Action};
    use std::os::unix::process::ExitStatusExt;
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let listener = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let ip = std::env::var("RAKIT_TEST_IP").unwrap_or_else(|_| "127.0.0.1".into());
    let client = std::net::TcpStream::connect((ip.as_str(), port)).unwrap();
    let _accepted = listener.accept().unwrap();
    drop(client);
    // Transfer the listener to a disposable child that blocks on its input pipe.
    let mut child = Command::new("/bin/cat")
        .stdout(Stdio::from(std::os::fd::OwnedFd::from(listener)))
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id() as i32;
    let snapshot = inspect(&AtomicBool::new(false));
    let token = snapshot
        .as_ref()
        .ok()
        .and_then(|snapshot| {
            snapshot
                .entries
                .iter()
                .find(|entry| entry.pid == pid && entry.port == port && entry.protocol == "TCP")
        })
        .and_then(|entry| entry.signal_identity.as_deref());
    let stale = system_monitor::stop_process(&format!("{pid}:0"), Action::Terminate);
    let result = token.map(|token| system_monitor::stop_process(token, Action::Terminate));
    drop(child.stdin.take());
    let status = child.wait().unwrap();
    snapshot.unwrap();
    assert!(stale.is_err());
    assert_eq!(result, Some(Ok(())));
    assert_eq!(status.signal(), Some(libc::SIGTERM));
}
