mod identity;
mod mdns;
mod model;
mod probe;
mod range;
pub(crate) mod tcp;
pub use model::{Host, Snapshot, Subnet};
pub use range::local_subnets;
use std::{
    net::Ipv4Addr,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};

fn scan(
    first: u32,
    last: u32,
    cancel: &AtomicBool,
    data: &Mutex<Snapshot>,
    check: impl Fn(Ipv4Addr) -> model::Host + Sync,
) -> Result<(), String> {
    let next = AtomicUsize::new(0);
    let total = (last - first + 1) as usize;
    thread::scope(|scope| {
        for _ in 0..32.min(total) {
            let next = &next;
            let check = &check;
            thread::Builder::new()
                .name("ip-probe".into())
                .spawn_scoped(scope, move || {
                    while !cancel.load(Ordering::Acquire) {
                        let offset = next.fetch_add(1, Ordering::Relaxed);
                        if offset >= total {
                            break;
                        }
                        let result = check(Ipv4Addr::from(first + offset as u32));
                        if cancel.load(Ordering::Acquire) {
                            break;
                        }
                        let Ok(mut state) = data.lock() else {
                            break;
                        };
                        state.tested += 1;
                        state.responding += usize::from(result.status == "responded");
                        state.results.push(result);
                    }
                })
                .map_err(|_| {
                    cancel.store(true, Ordering::Release);
                    "Unable to start IP scan worker.".to_string()
                })?;
        }
        Ok(())
    })
}

pub fn initial(target: &str, ports: &str) -> Result<Snapshot, String> {
    let (first, last) = range::parse_range(target)?;
    if ports.len() > 256 {
        return Err("Enter up to 16 TCP ports.".into());
    }
    let ports = if ports.trim().is_empty() {
        Vec::new()
    } else {
        ports
            .split(',')
            .map(|port| {
                port.trim()
                    .parse::<u16>()
                    .map_err(|_| "Enter comma-separated TCP ports.".to_string())
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    Ok(Snapshot {
        status: "running",
        target: target.trim().into(),
        ports: range::validate_ports(&ports)?,
        total: (last - first + 1) as usize,
        ..Snapshot::default()
    })
}

pub fn run(
    target: &str,
    ports: &[u16],
    cancel: &AtomicBool,
    data: &Mutex<Snapshot>,
) -> Result<(), String> {
    let (first, last) = range::parse_range(target)?;
    let ports = range::validate_ports(ports)?;
    let identity = identity::Identity::load();
    let result = scan(first, last, cancel, data, |ip| {
        probe::probe(ip, &ports, cancel, &identity)
    });
    let mut state = data.lock().map_err(|_| "IP scan state lock failed.")?;
    state.status = if result.is_err() {
        "error"
    } else if cancel.load(Ordering::Acquire) {
        "cancelled"
    } else {
        "completed"
    };
    state.error = result.err();
    Ok(())
}

#[cfg(test)]
mod tests;
