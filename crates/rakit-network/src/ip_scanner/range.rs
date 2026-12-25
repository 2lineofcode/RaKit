use super::model::Subnet;
use std::{
    collections::HashSet,
    ffi::CStr,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

pub(super) const MAX_HOSTS: u32 = 1024;

pub(super) fn address(value: &str) -> Result<u32, String> {
    let ip: Ipv4Addr = value
        .trim()
        .parse()
        .map_err(|_| "Enter a valid IPv4 subnet or range.")?;
    let number = u32::from(ip);
    if ip.octets()[0] == 0 || ip.octets()[0] >= 224 {
        return Err("Use unicast IPv4 addresses for the scan.".into());
    }
    Ok(number)
}

pub(super) fn parse_range(value: &str) -> Result<(u32, u32), String> {
    if value.len() > 80 {
        return Err("Enter a valid IPv4 subnet or range.".into());
    }
    let value = value.trim();
    let (first, last) = if let Some((ip, prefix)) = value.split_once('/') {
        let ip = address(ip)?;
        let prefix: u32 = prefix
            .trim()
            .parse()
            .map_err(|_| "Enter a valid IPv4 subnet or range.")?;
        if prefix > 32 {
            return Err("Enter a valid IPv4 subnet or range.".into());
        }
        let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
        let network = ip & mask;
        let broadcast = network | !mask;
        if prefix < 31 {
            (network + 1, broadcast - 1)
        } else {
            (network, broadcast)
        }
    } else if let Some((first, last)) = value.split_once('-') {
        (address(first)?, address(last)?)
    } else {
        let ip = address(value)?;
        (ip, ip)
    };
    if first > last {
        return Err("The first address must not exceed the last address.".into());
    }
    if u64::from(last) - u64::from(first) + 1 > u64::from(MAX_HOSTS) {
        return Err("Scan at most 1,024 IPv4 addresses at a time.".into());
    }
    address(&Ipv4Addr::from(first).to_string())?;
    address(&Ipv4Addr::from(last).to_string())?;
    Ok((first, last))
}

pub(super) fn validate_ports(ports: &[u16]) -> Result<Vec<u16>, String> {
    if ports.len() > 16 || ports.contains(&0) {
        return Err("Choose up to 16 TCP ports from 1 to 65,535.".into());
    }
    let mut ports = ports.to_vec();
    ports.sort_unstable();
    ports.dedup();
    Ok(ports)
}

fn subnet(ip: Ipv4Addr, mask: u32) -> Option<String> {
    let prefix = mask.leading_ones();
    if mask != u32::MAX.checked_shl(32 - prefix).unwrap_or(0) {
        return None;
    }
    Some(format!("{}/{prefix}", Ipv4Addr::from(u32::from(ip) & mask)))
}

pub fn local_subnets() -> Result<Vec<Subnet>, String> {
    interface_snapshot()?.subnets
}

pub(super) struct InterfaceSnapshot {
    pub subnets: Result<Vec<Subnet>, String>,
    pub addresses: Result<HashSet<IpAddr>, String>,
}

pub(super) fn interface_snapshot() -> Result<InterfaceSnapshot, String> {
    let mut head = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return Err("Network interfaces unavailable.".into());
    }
    struct Addresses(*mut libc::ifaddrs);
    impl Drop for Addresses {
        fn drop(&mut self) {
            unsafe { libc::freeifaddrs(self.0) };
        }
    }
    let _owner = Addresses(head);
    let mut current = head;
    let mut result = vec![];
    let mut addresses = HashSet::new();
    let mut count = 0;
    while !current.is_null() {
        count += 1;
        if count > 8192 {
            return Err("Network interfaces unavailable.".into());
        }
        let entry = unsafe { &*current };
        current = entry.ifa_next;
        if entry.ifa_name.is_null()
            || entry.ifa_addr.is_null()
            || entry.ifa_flags & libc::IFF_UP as u32 == 0
        {
            continue;
        }
        // SAFETY: getifaddrs owns these addresses until _owner drops. Check the family and size before casting.
        let (family, size) = unsafe { ((*entry.ifa_addr).sa_family, (*entry.ifa_addr).sa_len) };
        let ip = match family as i32 {
            libc::AF_INET if size as usize >= std::mem::size_of::<libc::sockaddr_in>() => {
                let addr = unsafe { &*entry.ifa_addr.cast::<libc::sockaddr_in>() };
                IpAddr::V4(Ipv4Addr::from(addr.sin_addr.s_addr.to_ne_bytes()))
            }
            libc::AF_INET6 if size as usize >= std::mem::size_of::<libc::sockaddr_in6>() => {
                let addr = unsafe { &*entry.ifa_addr.cast::<libc::sockaddr_in6>() };
                IpAddr::V6(Ipv6Addr::from(addr.sin6_addr.s6_addr))
            }
            _ => continue,
        };
        if !ip.is_unspecified() && addresses.len() <= 128 {
            addresses.insert(ip);
        }
        let IpAddr::V4(ip) = ip else { continue };
        if entry.ifa_netmask.is_null() || entry.ifa_flags & libc::IFF_LOOPBACK as u32 != 0 {
            continue;
        }
        // macOS trims the trailing zero bytes of a netmask (`sa_len` is 7 for a /24),
        // so copy only what it reports into a zeroed `sockaddr_in` prefix.
        let length = usize::from(unsafe { (*entry.ifa_netmask).sa_len }).min(8);
        let mut mask = [0u8; 8];
        unsafe {
            std::ptr::copy_nonoverlapping(entry.ifa_netmask.cast::<u8>(), mask.as_mut_ptr(), length)
        };
        let mask = u32::from_be_bytes([mask[4], mask[5], mask[6], mask[7]]);
        if mask == 0 {
            continue;
        }
        if address(&ip.to_string()).is_err() {
            continue;
        }
        let Some(cidr) = subnet(ip, mask) else {
            continue;
        };
        let interface = unsafe { CStr::from_ptr(entry.ifa_name) }
            .to_string_lossy()
            .into_owned();
        if interface.len() > 64 {
            continue;
        }
        result.push(Subnet { interface, cidr });
    }
    result.sort_by(|a, b| (&a.interface, &a.cidr).cmp(&(&b.interface, &b.cidr)));
    result.dedup_by(|a, b| a.interface == b.interface && a.cidr == b.cidr);
    let unavailable = || "Network interfaces unavailable.".to_string();
    Ok(InterfaceSnapshot {
        subnets: (result.len() <= 64)
            .then_some(result)
            .ok_or_else(unavailable),
        addresses: (addresses.len() <= 128)
            .then_some(addresses)
            .ok_or_else(unavailable),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges_are_bounded_and_cidr_keeps_point_to_point_hosts() {
        let pair = |a: &str, b: &str| {
            (
                u32::from(a.parse::<Ipv4Addr>().unwrap()),
                u32::from(b.parse::<Ipv4Addr>().unwrap()),
            )
        };
        assert_eq!(
            parse_range("192.168.1.42/24").unwrap(),
            pair("192.168.1.1", "192.168.1.254")
        );
        assert_eq!(
            parse_range("192.0.2.0/31").unwrap(),
            pair("192.0.2.0", "192.0.2.1")
        );
        assert_eq!(
            parse_range("127.0.0.1/32").unwrap(),
            pair("127.0.0.1", "127.0.0.1")
        );
        assert_eq!(
            parse_range(" 192.0.2.1 - 192.0.2.4 ").unwrap(),
            pair("192.0.2.1", "192.0.2.4")
        );
        assert!(parse_range("192.168.0.0/22").is_ok());
        for value in [
            "",
            "::1",
            "host.test",
            "192.0.2.1;id",
            "192.0.2.1/33",
            "192.0.2.1/0",
            "10.0.0.0/16",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "192.0.2.4-192.0.2.1",
        ] {
            assert!(parse_range(value).is_err(), "{value}");
        }
    }
    #[test]
    fn masks_and_ports_are_validated() {
        assert_eq!(
            subnet(Ipv4Addr::new(192, 168, 1, 42), 0xffffff00).unwrap(),
            "192.168.1.0/24"
        );
        assert!(subnet(Ipv4Addr::LOCALHOST, 0xff00ff00).is_none());
        assert_eq!(validate_ports(&[443, 22, 443]).unwrap(), [22, 443]);
        assert!(validate_ports(&[]).is_ok());
        assert!(validate_ports(&[0]).is_err());
        assert!(validate_ports(&[22; 17]).is_err());
    }
}
