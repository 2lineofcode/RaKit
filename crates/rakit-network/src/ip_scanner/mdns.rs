use std::{
    ffi::{CString, c_char, c_void},
    net::Ipv4Addr,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

type Service = *mut c_void;
type Reply = unsafe extern "C" fn(
    Service,
    u32,
    u32,
    i32,
    *const c_char,
    u16,
    u16,
    u16,
    *const c_void,
    u32,
    *mut c_void,
);
// macOS exports DNS-SD from libSystem; no separate Bonjour library is shipped.
unsafe extern "C" {
    fn DNSServiceQueryRecord(
        service: *mut Service,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: u16,
        class: u16,
        reply: Reply,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceRefSockFD(service: Service) -> i32;
    fn DNSServiceProcessResult(service: Service) -> i32;
    fn DNSServiceRefDeallocate(service: Service);
}
struct Query(Service);
impl Drop for Query {
    fn drop(&mut self) {
        unsafe { DNSServiceRefDeallocate(self.0) };
    }
}

#[derive(Default)]
struct Answer {
    names: Vec<String>,
    finished: bool,
    records: usize,
}

// DNS-SD returns standalone wire-format RDATA; compression pointers cannot refer outside this record.
fn ptr_name(data: &[u8]) -> Option<String> {
    if data.len() > 255 {
        return None;
    }
    let mut at = 0;
    let mut labels = vec![];
    loop {
        let size = usize::from(*data.get(at)?);
        at += 1;
        if size == 0 {
            let name = labels.join(".");
            return (at == data.len()
                && name.len() <= 253
                && name.to_ascii_lowercase().ends_with(".local"))
            .then_some(name);
        }
        if size > 63 {
            return None;
        }
        let label = std::str::from_utf8(data.get(at..at + size)?).ok()?;
        if label.chars().any(char::is_control) || label.contains('.') {
            return None;
        }
        labels.push(label.to_string());
        at += size;
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn reply(
    _: Service,
    flags: u32,
    _: u32,
    error: i32,
    _: *const c_char,
    kind: u16,
    class: u16,
    length: u16,
    data: *const c_void,
    ttl: u32,
    context: *mut c_void,
) {
    if context.is_null() {
        return;
    }
    // Context is stack-owned by lookup; callbacks run only inside ProcessResult on that same thread.
    let answer = unsafe { &mut *context.cast::<Answer>() };
    if answer.finished {
        return;
    }
    if error != 0 {
        answer.names.clear();
        answer.finished = true;
        return;
    }
    answer.records += 1;
    if kind == 12 && class == 1 && length <= 255 && !data.is_null() {
        if let Some(name) =
            ptr_name(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), usize::from(length)) })
        {
            if flags & 2 == 0 || ttl == 0 {
                answer
                    .names
                    .retain(|previous| !previous.eq_ignore_ascii_case(&name));
            } else if !answer
                .names
                .iter()
                .any(|previous| previous.eq_ignore_ascii_case(&name))
            {
                answer.names.push(name);
            }
        }
    }
    answer.finished = answer.records >= 16 || (flags & 1 == 0 && !answer.names.is_empty());
}

pub(super) fn lookup(
    ip: Ipv4Addr,
    interface: u32,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Option<String> {
    if cancel.load(Ordering::Acquire) {
        return None;
    }
    let [a, b, c, d] = ip.octets();
    let name = CString::new(format!("{d}.{c}.{b}.{a}.in-addr.arpa.")).ok()?;
    let mut answer = Answer::default();
    let mut service = std::ptr::null_mut();
    // ForceMulticast, on the matching interface only; never send these PTRs to an external resolver.
    if unsafe {
        DNSServiceQueryRecord(
            &mut service,
            0x400,
            interface,
            name.as_ptr(),
            12,
            1,
            reply,
            (&mut answer as *mut Answer).cast(),
        )
    } != 0
    {
        return None;
    }
    let query = Query(service);
    let fd = unsafe { DNSServiceRefSockFD(query.0) };
    if fd < 0 {
        return None;
    }
    let deadline = Instant::now() + timeout;
    while !answer.finished && !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
        let mut descriptor = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .clamp(1, 20) as i32;
        let ready = unsafe { libc::poll(&mut descriptor, 1, wait) };
        if ready < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
        if descriptor.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
            return None;
        }
        if cancel.load(Ordering::Acquire) {
            break;
        }
        if descriptor.revents & libc::POLLIN != 0
            && unsafe { DNSServiceProcessResult(query.0) } != 0
        {
            return None;
        }
    }
    drop(query);
    if cancel.load(Ordering::Acquire) || answer.names.len() != 1 {
        return None;
    }
    answer.names.pop()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wire(name: &str) -> Vec<u8> {
        name.split('.')
            .flat_map(|label| std::iter::once(label.len() as u8).chain(label.bytes()))
            .chain([0])
            .collect()
    }
    #[test]
    fn ptr_records_are_bounded_local_names_not_html_or_compression_pointers() {
        assert_eq!(
            ptr_name(&wire("My-iPhone.local")),
            Some("My-iPhone.local".into())
        );
        assert_eq!(
            ptr_name(&wire("<router>.local")),
            Some("<router>.local".into())
        );
        for data in [
            vec![0xc0, 0],
            vec![5, b'a'],
            vec![0],
            wire("remote.example"),
            wire("bad\u{7}.local"),
            wire(&format!("{}.local", "x".repeat(64))),
        ] {
            assert!(ptr_name(&data).is_none());
        }
        let mut trailing = wire("router.local");
        trailing.push(0);
        assert!(ptr_name(&trailing).is_none());
    }
    #[test]
    fn removed_or_failed_records_do_not_keep_a_previous_name() {
        let data = wire("phone.local");
        for (flags, error, ttl) in [(0, 0, 120), (2, 0, 0), (2, -65570, 120)] {
            let mut answer = Answer::default();
            for (flags, error, ttl) in [(3, 0, 120), (flags, error, ttl)] {
                unsafe {
                    reply(
                        std::ptr::null_mut(),
                        flags,
                        0,
                        error,
                        std::ptr::null(),
                        12,
                        1,
                        data.len() as u16,
                        data.as_ptr().cast(),
                        ttl,
                        (&mut answer as *mut Answer).cast(),
                    );
                }
            }
            assert!(answer.names.is_empty());
        }
    }
    #[test]
    fn callback_ignores_removed_failed_and_wrong_record_types() {
        let data = wire("phone.local");
        for (flags, error, kind, ttl) in [
            (0, 0, 12, 120),
            (2, 1, 12, 120),
            (2, 0, 1, 120),
            (2, 0, 12, 0),
        ] {
            let mut answer = Answer::default();
            unsafe {
                reply(
                    std::ptr::null_mut(),
                    flags,
                    0,
                    error,
                    std::ptr::null(),
                    kind,
                    1,
                    data.len() as u16,
                    data.as_ptr().cast(),
                    ttl,
                    (&mut answer as *mut Answer).cast(),
                );
            }
            assert!(answer.names.is_empty());
        }
        let mut answer = Answer::default();
        for name in ["phone.local", "other.local"] {
            let data = wire(name);
            unsafe {
                reply(
                    std::ptr::null_mut(),
                    3,
                    0,
                    0,
                    std::ptr::null(),
                    12,
                    1,
                    data.len() as u16,
                    data.as_ptr().cast(),
                    120,
                    (&mut answer as *mut Answer).cast(),
                );
            }
        }
        assert_eq!(answer.names.len(), 2);
        assert_eq!(
            lookup(
                Ipv4Addr::LOCALHOST,
                1,
                &AtomicBool::new(true),
                Duration::from_secs(1)
            ),
            None
        );
    }
}
