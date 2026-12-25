use serde::Serialize;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
const MAX_ROUTE_BYTES: usize = 1024 * 1024;
#[derive(Clone, Copy)]
struct Counters {
    received: u64,
    sent: u64,
    changed_at: (i32, i32),
}

type Interfaces = BTreeMap<u16, Counters>;

#[derive(Clone)]
pub(super) struct Sample(Instant, Interfaces);

#[derive(Clone, Copy, Serialize)]
pub struct Rate {
    pub download: f64,
    pub upload: f64,
}

fn sample_delta(before: &Sample, after: &Sample, max_gap: Duration) -> Option<(Rate, Duration)> {
    let elapsed = after.0.saturating_duration_since(before.0);
    if elapsed.is_zero() || elapsed > max_gap {
        return None;
    }
    Some((directional_delta(&before.1, &after.1)?, elapsed))
}

pub(super) fn snapshot() -> Option<Sample> {
    let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
    let mut len = 0;
    // SAFETY: The MIB and output length are valid for the call. A null buffer requests the size.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as _,
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || len > MAX_ROUTE_BYTES
    {
        return None;
    }
    let mut bytes = vec![0; len.saturating_add(4096).min(MAX_ROUTE_BYTES)];
    len = bytes.len();
    // SAFETY: The output buffer is writable for the advertised length and no input is passed.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as _,
            bytes.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    let interfaces = parse_interfaces(bytes.get(..len)?, is_network_interface)?;
    Some(Sample(Instant::now(), interfaces))
}

pub(super) fn rate(before: &Sample, after: &Sample, max_gap: Duration) -> Option<Rate> {
    let (bytes, elapsed) = sample_delta(before, after, max_gap)?;
    Some(Rate {
        download: bytes.download / elapsed.as_secs_f64(),
        upload: bytes.upload / elapsed.as_secs_f64(),
    })
}

fn is_network_interface(index: u16) -> bool {
    let mut name = [0u8; libc::IFNAMSIZ];
    // SAFETY: The name buffer is writable for IFNAMSIZ bytes, as required by if_indextoname.
    if unsafe { libc::if_indextoname(index.into(), name.as_mut_ptr().cast()) }.is_null() {
        return false;
    }
    let Ok(name) = std::ffi::CStr::from_bytes_until_nul(&name) else {
        return false;
    };
    // shortcut: counts en* adapters to avoid double-counting tunnels and bridges, revisit for other adapter types.
    name.to_bytes()
        .strip_prefix(b"en")
        .is_some_and(|suffix| !suffix.is_empty() && suffix.iter().all(u8::is_ascii_digit))
}

fn parse_interfaces(mut bytes: &[u8], mut include: impl FnMut(u16) -> bool) -> Option<Interfaces> {
    let mut interfaces = Interfaces::new();
    while !bytes.is_empty() {
        let &[low, high, version, kind] = bytes.get(..4)? else {
            return None;
        };
        let length = usize::from(u16::from_ne_bytes([low, high]));
        if length < 4 || length > bytes.len() {
            return None;
        }
        let (message, remaining) = bytes.split_at(length);
        bytes = remaining;
        if version != libc::RTM_VERSION as u8 || kind != libc::RTM_IFINFO2 as u8 {
            continue;
        }
        if message.len() < size_of::<libc::if_msghdr2>() {
            return None;
        }
        // SAFETY: The complete C header is in-bounds and only contains integer fields.
        let header = unsafe { message.as_ptr().cast::<libc::if_msghdr2>().read_unaligned() };
        let index = header.ifm_index;
        if header.ifm_flags & libc::IFF_UP != 0 && include(index) {
            let data = header.ifm_data;
            interfaces.insert(
                index,
                Counters {
                    received: data.ifi_ibytes,
                    sent: data.ifi_obytes,
                    changed_at: (data.ifi_lastchange.tv_sec, data.ifi_lastchange.tv_usec),
                },
            );
        }
    }
    Some(interfaces)
}

fn directional_delta(before: &Interfaces, after: &Interfaces) -> Option<Rate> {
    let mut total = (before.is_empty() && after.is_empty()).then_some(Rate {
        download: 0.,
        upload: 0.,
    });
    for (index, current) in after {
        if let Some(previous) = before
            .get(index)
            .filter(|p| current.changed_at == p.changed_at)
            && let (Some(rx), Some(tx)) = (
                current.received.checked_sub(previous.received),
                current.sent.checked_sub(previous.sent),
            )
        {
            let total = total.get_or_insert(Rate {
                download: 0.,
                upload: 0.,
            });
            total.download += rx as f64;
            total.upload += tx as f64;
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;
    const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);

    fn message(index: u16, received: u64, sent: u64) -> Vec<u8> {
        let mut bytes = vec![0; size_of::<libc::if_msghdr2>()];
        let len = bytes.len() as u16;
        bytes[..2].copy_from_slice(&len.to_ne_bytes());
        bytes[2] = libc::RTM_VERSION as u8;
        bytes[3] = libc::RTM_IFINFO2 as u8;
        let flags = offset_of!(libc::if_msghdr2, ifm_flags);
        bytes[flags..flags + 4].copy_from_slice(&libc::IFF_UP.to_ne_bytes());
        let id = offset_of!(libc::if_msghdr2, ifm_index);
        bytes[id..id + 2].copy_from_slice(&index.to_ne_bytes());
        let data = offset_of!(libc::if_msghdr2, ifm_data);
        let rx = data + offset_of!(libc::if_data64, ifi_ibytes);
        let tx = data + offset_of!(libc::if_data64, ifi_obytes);
        bytes[rx..rx + 8].copy_from_slice(&received.to_ne_bytes());
        bytes[tx..tx + 8].copy_from_slice(&sent.to_ne_bytes());
        bytes
    }

    #[test]
    fn sums_only_comparable_inbound_and_outbound_deltas() {
        let start = [
            message(1, 10_000_000_000, 10_000_000_000),
            message(2, 300, 500),
            message(4, 300, 500),
        ]
        .concat();
        let end = [
            message(1, 10_004_800_000, 10_001_600_000),
            message(2, 299, 10_000),
            message(3, 9_000_000, 9_000_000),
            message(4, 100_000_000, 100_000_000),
        ]
        .concat();
        let before = parse_interfaces(&start, |id| id < 4).unwrap();
        let after = parse_interfaces(&end, |id| id < 4).unwrap();
        let now = Instant::now();
        let before = Sample(now, before);
        let after = Sample(now + Duration::from_secs(2), after);
        let (delta, elapsed) = sample_delta(&before, &after, SAMPLE_INTERVAL * 3).unwrap();
        assert_eq!(
            (delta.download, delta.upload, elapsed.as_secs()),
            (4_800_000., 1_600_000., 2)
        );
        assert_eq!(
            sample_delta(
                &before,
                &Sample(now + SAMPLE_INTERVAL, before.1.clone()),
                SAMPLE_INTERVAL * 3
            )
            .unwrap()
            .0
            .download,
            0.
        );
        let late = Sample(now + Duration::from_secs(4), after.1);
        assert!(sample_delta(&before, &late, SAMPLE_INTERVAL * 3).is_none());
        assert_eq!(
            rate(&before, &late, Duration::from_secs(8))
                .unwrap()
                .download,
            1_200_000.
        );
        assert!(parse_interfaces(&end[..end.len() - 1], |_| true).is_none());
    }
}
