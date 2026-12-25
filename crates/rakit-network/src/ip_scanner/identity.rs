use super::{mdns, model::Host, range};
use std::{
    collections::HashSet,
    ffi::CString,
    net::{IpAddr, Ipv4Addr},
    time::Duration,
};

#[derive(Default)]
pub(super) struct Identity {
    local: HashSet<IpAddr>,
    name: Option<String>,
    model: Option<String>,
    interfaces: Vec<(u32, u32, u32)>,
}

impl Identity {
    pub(super) fn load() -> Self {
        let snapshot = range::interface_snapshot().ok();
        let interfaces = snapshot
            .as_ref()
            .and_then(|state| state.subnets.as_ref().ok())
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|subnet| {
                let (network, prefix) = subnet.cidr.split_once('/')?;
                let network = u32::from(network.parse::<Ipv4Addr>().ok()?);
                let prefix = prefix.parse::<u32>().ok()?;
                let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
                let name = CString::new(subnet.interface.as_str()).ok()?;
                let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
                (index != 0).then_some((network, mask, index))
            })
            .collect();
        Self {
            local: snapshot
                .and_then(|state| state.addresses.ok())
                .unwrap_or_default(),
            name: hostname(),
            model: hardware_model(),
            interfaces,
        }
    }
    pub(super) fn local_host(&self, ip: Ipv4Addr, host: &mut Host) -> bool {
        if !self.local.contains(&IpAddr::V4(ip)) {
            return false;
        }
        host.hostname = self.name.clone();
        host.name_source = Some("local");
        host.device_model = self.model.clone();
        true
    }
    pub(super) fn mdns_interface(&self, ip: Ipv4Addr) -> Option<u32> {
        self.interfaces
            .iter()
            .filter(|(network, mask, _)| u32::from(ip) & mask == *network)
            .max_by_key(|(_, mask, _)| mask.count_ones())
            .map(|(_, _, index)| *index)
    }
}

fn hardware_model() -> Option<String> {
    let mut bytes = [0u8; 128];
    let mut size = bytes.len();
    if unsafe {
        libc::sysctlbyname(
            c"hw.model".as_ptr(),
            bytes.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || size > bytes.len()
    {
        return None;
    }
    let value = std::str::from_utf8(bytes.get(..size)?.strip_suffix(&[0])?).ok()?;
    (!value.is_empty() && !value.chars().any(char::is_control)).then(|| value.to_string())
}

pub(super) fn mdns_name(
    identity: &Identity,
    ip: Ipv4Addr,
    cancel: &std::sync::atomic::AtomicBool,
) -> Option<String> {
    mdns::lookup(
        ip,
        identity.mdns_interface(ip)?,
        cancel,
        Duration::from_millis(500),
    )
}

fn hostname() -> Option<String> {
    let mut buffer = [0u8; 256];
    if unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } != 0 {
        return None;
    }
    let end = buffer.iter().position(|byte| *byte == 0)?;
    String::from_utf8(buffer[..end].to_vec())
        .ok()
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_addresses_include_loopback() {
        assert!(
            range::interface_snapshot()
                .unwrap()
                .addresses
                .unwrap()
                .contains(&IpAddr::V4(Ipv4Addr::LOCALHOST))
        );
    }
    #[test]
    fn local_identity_is_based_on_addresses_not_names_or_latency() {
        let ip = Ipv4Addr::new(192, 0, 2, 10);
        let identity = Identity {
            local: HashSet::from([IpAddr::V4(ip)]),
            name: Some("My-Mac.local".into()),
            model: Some("Mac-test".into()),
            interfaces: vec![],
        };
        let mut host = super::super::tests::row(ip);
        assert!(!identity.local_host(Ipv4Addr::new(192, 0, 2, 11), &mut host));
        assert_eq!(host.name_source, None);
        assert!(identity.local_host(ip, &mut host));
        assert_eq!(host.name_source, Some("local"));
        assert_eq!(host.hostname.as_deref(), Some("My-Mac.local"));
        assert_eq!(host.device_model.as_deref(), Some("Mac-test"));
    }
    #[test]
    fn mdns_uses_only_a_matching_connected_subnet_and_most_specific_interface() {
        let identity = Identity {
            interfaces: vec![(0xc0000200, 0xffffff00, 4), (0xc0000208, 0xfffffff8, 7)],
            ..Identity::default()
        };
        assert_eq!(
            identity.mdns_interface(Ipv4Addr::new(192, 0, 2, 10)),
            Some(7)
        );
        assert_eq!(
            identity.mdns_interface(Ipv4Addr::new(192, 0, 2, 20)),
            Some(4)
        );
        assert_eq!(
            identity.mdns_interface(Ipv4Addr::new(198, 51, 100, 1)),
            None
        );
    }
    #[test]
    fn native_local_identity_reads_are_optional_and_bounded() {
        let identity = Identity::load();
        assert!(identity.local.contains(&IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(
            identity
                .model
                .as_ref()
                .is_some_and(|model| model.len() < 128)
        );
    }
}
