use super::*;
use std::{io::Write, net::TcpListener, os::unix::net::UnixStream, sync::Arc, thread};

#[test]
fn real_tcp_batches_preserve_open_refused_and_numeric_ports() {
    let mut listeners: Vec<_> = (0..6)
        .map(|_| TcpListener::bind("127.0.0.1:0").unwrap())
        .collect();
    let mut ports: Vec<_> = listeners
        .iter()
        .map(|l| l.local_addr().unwrap().port())
        .collect();
    let closed = listeners.remove(0).local_addr().unwrap().port();
    ports.reverse();
    let results = probe(Ipv4Addr::LOCALHOST, &ports, &AtomicBool::new(false));
    assert_eq!(results.len(), 6);
    assert!(results.windows(2).all(|pair| pair[0].0 < pair[1].0));
    for (port, result) in results {
        if port == closed {
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::ConnectionRefused);
        } else {
            assert!(result.is_ok(), "{port}: {result:?}");
        }
    }
    drop(listeners);
}

// A full local socket cannot become writable until its peer reads; no remote traffic or firewall setup.
fn stalled(port: u16, timeout: Duration) -> (Pending, UnixStream) {
    let (mut sender, receiver) = UnixStream::pair().unwrap();
    sender.set_nonblocking(true).unwrap();
    let mut blocked = false;
    for _ in 0..1024 {
        match sender.write(&[0; 4096]) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                blocked = true;
                break;
            }
            result => panic!("{result:?}"),
        }
    }
    assert!(blocked);
    (
        Pending {
            socket: sender.into(),
            port,
            deadline: Instant::now() + timeout,
        },
        receiver,
    )
}

#[test]
fn timeout_batches_share_wait_without_shortening_each_port_deadline() {
    let timeout = Duration::from_millis(60);
    let run = |batch_size| {
        let start = Instant::now();
        let mut results = vec![];
        for ports in [1, 2, 3, 4, 5, 6].chunks(batch_size) {
            let (pending, peers): (Vec<_>, Vec<_>) =
                ports.iter().map(|&port| stalled(port, timeout)).unzip();
            let batch_start = Instant::now();
            wait(pending, &AtomicBool::new(false), &mut results);
            assert!(batch_start.elapsed() >= Duration::from_millis(50));
            drop(peers);
        }
        assert_eq!(results.len(), 6);
        assert!(
            results
                .iter()
                .all(|(_, result)| result.as_ref().unwrap_err().kind() == io::ErrorKind::TimedOut)
        );
        start.elapsed()
    };
    let serial = run(1);
    let batched = run(BATCH_SIZE);
    eprintln!(
        "six stalled ports, unchanged 60ms fixture timeout: serial={serial:?}, batched={batched:?}"
    );
    assert!(batched < serial, "serial={serial:?}, batched={batched:?}");
}

#[test]
fn cancellation_wakes_pending_sockets_without_fabricating_port_results() {
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let (pending, _peer) = stalled(22, Duration::from_secs(2));
    let thread = thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        stop.store(true, Ordering::Release);
    });
    let mut results = vec![];
    let started = Instant::now();
    wait(vec![pending], &cancel, &mut results);
    thread.join().unwrap();
    assert!(results.is_empty());
    assert!(started.elapsed() < Duration::from_secs(1));
    assert!(probe(Ipv4Addr::LOCALHOST, &[22, 80, 443], &cancel).is_empty());
}

#[test]
fn readiness_errors_are_not_counted_as_open_connections() {
    assert_eq!(
        completed(-1, libc::POLLNVAL).unwrap_err().raw_os_error(),
        Some(libc::EBADF)
    );
    let (socket, _peer) = UnixStream::pair().unwrap();
    assert_eq!(
        completed(socket.as_raw_fd(), libc::POLLHUP)
            .unwrap_err()
            .kind(),
        io::ErrorKind::ConnectionAborted
    );
    assert!(completed(socket.as_raw_fd(), libc::POLLOUT).is_ok());
}
