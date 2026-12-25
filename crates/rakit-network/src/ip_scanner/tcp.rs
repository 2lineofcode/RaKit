use std::{
    io,
    net::Ipv4Addr,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

const BATCH_SIZE: usize = 4;
const TIMEOUT: Duration = Duration::from_millis(300);

struct Pending {
    socket: OwnedFd,
    port: u16,
    deadline: Instant,
}

fn connect(ip: Ipv4Addr, port: u16) -> io::Result<(OwnedFd, bool)> {
    let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0
        || unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0
    {
        return Err(io::Error::last_os_error());
    }
    let address = libc::sockaddr_in {
        sin_len: std::mem::size_of::<libc::sockaddr_in>() as u8,
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: port.to_be(),
        sin_addr: libc::in_addr {
            s_addr: u32::from_ne_bytes(ip.octets()),
        },
        sin_zero: [0; 8],
    };
    let result = unsafe {
        libc::connect(
            fd,
            (&address as *const libc::sockaddr_in).cast(),
            std::mem::size_of_val(&address) as libc::socklen_t,
        )
    };
    if result == 0 {
        return Ok((socket, false));
    }
    let error = io::Error::last_os_error();
    if matches!(error.raw_os_error(), Some(libc::EINPROGRESS | libc::EINTR)) {
        Ok((socket, true))
    } else {
        Err(error)
    }
}

fn completed(fd: i32, events: i16) -> io::Result<()> {
    if events & libc::POLLNVAL != 0 {
        return Err(io::Error::from_raw_os_error(libc::EBADF));
    }
    let mut error: libc::c_int = 0;
    let mut length = std::mem::size_of_val(&error) as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_ERROR,
            (&mut error as *mut libc::c_int).cast(),
            &mut length,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    if error != 0 {
        return Err(io::Error::from_raw_os_error(error));
    }
    if events & libc::POLLOUT == 0 {
        return Err(io::Error::from_raw_os_error(libc::ECONNABORTED));
    }
    Ok(())
}

fn wait(mut pending: Vec<Pending>, cancel: &AtomicBool, results: &mut Vec<(u16, io::Result<()>)>) {
    while !pending.is_empty() && !cancel.load(Ordering::Acquire) {
        let mut descriptors: Vec<_> = pending
            .iter()
            .map(|p| libc::pollfd {
                fd: p.socket.as_raw_fd(),
                events: libc::POLLOUT,
                revents: 0,
            })
            .collect();
        let remaining = pending
            .iter()
            .map(|p| p.deadline.saturating_duration_since(Instant::now()))
            .min()
            .unwrap_or_default();
        let ready = unsafe {
            libc::poll(
                descriptors.as_mut_ptr(),
                descriptors.len() as libc::nfds_t,
                remaining.as_millis().clamp(1, 20) as i32,
            )
        };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            let code = error.raw_os_error().unwrap_or(libc::EIO);
            results.extend(
                pending
                    .drain(..)
                    .map(|p| (p.port, Err(io::Error::from_raw_os_error(code)))),
            );
            break;
        }
        if cancel.load(Ordering::Acquire) {
            break;
        }
        for index in (0..pending.len()).rev() {
            let events = descriptors[index].revents;
            let outcome = if events != 0 {
                Some(completed(pending[index].socket.as_raw_fd(), events))
            } else if Instant::now() >= pending[index].deadline {
                Some(Err(io::Error::from(io::ErrorKind::TimedOut)))
            } else {
                None
            };
            if let Some(outcome) = outcome {
                let p = pending.swap_remove(index);
                results.push((p.port, outcome));
            }
        }
    }
}

pub(super) fn probe(
    ip: Ipv4Addr,
    ports: &[u16],
    cancel: &AtomicBool,
) -> Vec<(u16, io::Result<()>)> {
    probe_with_timeout(ip, ports, cancel, TIMEOUT)
}

pub(crate) fn probe_with_timeout(
    ip: Ipv4Addr,
    ports: &[u16],
    cancel: &AtomicBool,
    timeout: Duration,
) -> Vec<(u16, io::Result<()>)> {
    let mut results = Vec::with_capacity(ports.len());
    for batch in ports.chunks(BATCH_SIZE) {
        let mut pending = vec![];
        for &port in batch {
            if cancel.load(Ordering::Acquire) {
                return results;
            }
            match connect(ip, port) {
                Ok((socket, true)) => pending.push(Pending {
                    socket,
                    port,
                    deadline: Instant::now() + timeout,
                }),
                Ok((_, false)) => results.push((port, Ok(()))),
                Err(error) => results.push((port, Err(error))),
            }
        }
        wait(pending, cancel, &mut results);
    }
    results.sort_unstable_by_key(|(port, _)| *port);
    results
}

#[cfg(test)]
mod tests;
