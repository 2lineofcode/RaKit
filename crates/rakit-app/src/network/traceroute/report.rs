use super::*;

pub(super) fn date(ms: u64) -> String {
    let text = timestamp(i64::try_from(ms).ok());
    // Seconds are noise in a list of traces.
    text.get(..16).map(str::to_owned).unwrap_or(text)
}

pub(super) fn target_reply(probe: &traceroute::Probe, snapshot: &Snapshot) -> bool {
    probe.rtt_ms.is_some()
        && probe.address == snapshot.address
        && probe.annotation.as_deref().is_none_or(|code| code == "!")
}

pub(super) fn average(mut values: impl Iterator<Item = f64>) -> Option<f64> {
    let first = values.next()?;
    Some(values.enumerate().fold(first, |mean, (index, value)| {
        mean + (value - mean) / (index + 2) as f64
    }))
}

pub(super) fn latency(value: Option<f64>) -> String {
    ui::milliseconds(value)
}

pub(super) fn outcome(snapshot: &Snapshot) -> &'static str {
    t(match snapshot.status.as_str() {
        "resolving" => "Resolving…",
        "running" => "Tracing…",
        "reached" => "Target replied",
        "incomplete"
            if snapshot
                .hops
                .iter()
                .all(|hop| hop.probes.iter().all(|probe| probe.rtt_ms.is_none())) =>
        {
            "No replies"
        }
        "incomplete" => "Trace incomplete",
        "cancelled" => "Stopped",
        "error" => "Trace failed",
        _ => "Ready",
    })
}

pub(super) fn router(hop: &Hop) -> String {
    let mut addresses = hop.probes.iter().filter_map(|probe| probe.address);
    let Some(first) = addresses.next() else {
        return t("No response").into();
    };
    let extra = addresses
        .filter(|address| *address != first)
        .collect::<BTreeSet<_>>()
        .len();
    if extra == 0 {
        first.to_string()
    } else {
        format!("{first} +{extra}")
    }
}

pub(super) fn annotation(code: &str) -> Option<&'static str> {
    match code {
        "!H" => Some(t("Host unreachable")),
        "!N" => Some(t("Network unreachable")),
        "!P" => Some(t("Protocol unreachable")),
        "!X" => Some(t("Probe blocked")),
        code if code.starts_with("!F") => Some(t("Fragmentation needed")),
        "!" => None,
        _ => Some(t("Response code")),
    }
}

/// The hop that answered as the target, or the last one listed.
pub(super) fn route_length(snapshot: &Snapshot) -> usize {
    snapshot
        .hops
        .iter()
        .find(|hop| hop.probes.iter().any(|probe| target_reply(probe, snapshot)))
        .map_or(snapshot.hops.len(), |hop| usize::from(hop.ttl))
}

pub(super) fn hop_count(count: usize) -> String {
    tf(
        if count == 1 { "{0} hop" } else { "{0} hops" },
        &[&count.to_string()],
    )
}

fn report_text(snapshot: &Snapshot, recorded: Option<String>) -> String {
    use std::fmt::Write;
    let target = average(
        snapshot
            .hops
            .iter()
            .flat_map(|hop| &hop.probes)
            .filter(|probe| target_reply(probe, snapshot))
            .filter_map(|probe| probe.rtt_ms),
    );
    let mut text = format!("RaKit · Traceroute · {}", snapshot.host);
    if let Some(address) = snapshot.address {
        let _ = write!(text, " ({address})");
    }
    let _ = write!(
        text,
        "\n{} · {} · {}: {}\n",
        outcome(snapshot),
        hop_count(route_length(snapshot)),
        t("Target RTT"),
        latency(target)
    );
    if let Some(recorded) = recorded {
        let _ = writeln!(text, "{}: {recorded}", t("Date"));
    }
    let _ = writeln!(
        text,
        "UDP · IPv4 · {}: {} · {}: {} s",
        t("Maximum hops"),
        snapshot.max_hops,
        t("Probe timeout"),
        snapshot.wait_seconds
    );
    let _ = write!(
        text,
        "{}\t{}\t{}\t{}",
        t("Hop"),
        t("Router"),
        t("Average RTT"),
        t("Replies")
    );
    for hop in &snapshot.hops {
        let mut addresses: Vec<String> = Vec::new();
        for address in hop.probes.iter().filter_map(|probe| probe.address) {
            if !addresses.contains(&address.to_string()) {
                addresses.push(address.to_string());
            }
        }
        let addresses = if addresses.is_empty() {
            t("No response").into()
        } else {
            addresses.join(", ")
        };
        let replies = hop
            .probes
            .iter()
            .filter(|probe| probe.rtt_ms.is_some())
            .count();
        let _ = write!(
            text,
            "\n{}\t{addresses}\t{}\t{replies}/{}",
            hop.ttl,
            latency(average(hop.probes.iter().filter_map(|probe| probe.rtt_ms))),
            hop.probes.len()
        );
        for (index, probe) in hop.probes.iter().enumerate() {
            let address = probe
                .address
                .map_or_else(|| "—".into(), |ip| ip.to_string());
            let _ = write!(
                text,
                "\n  {}: {address} · {}",
                tf("Probe {0}", &[&(index + 1).to_string()]),
                latency(probe.rtt_ms)
            );
            if let Some(code) = &probe.annotation {
                let _ = write!(text, " {code}");
            }
        }
    }
    let _ = write!(
        text,
        "\n{}",
        t("RTT is round-trip time, not added delay. Missing replies may be filtered.")
    );
    text
}

pub(super) fn copy_report(
    snapshot: &Snapshot,
    recorded: Option<String>,
    previous: Option<&str>,
) -> (String, bool) {
    let text = report_text(snapshot, recorded);
    let copied = previous == Some(text.as_str());
    (text, copied)
}

#[cfg(test)]
mod tests {
    use super::{Hop, Snapshot, copy_report};

    #[test]
    fn copied_indicator_tracks_the_displayed_trace() {
        let mut trace = Snapshot {
            host: "example.test".into(),
            status: "running".into(),
            hops: vec![Hop {
                ttl: 1,
                probes: vec![],
            }],
            ..Snapshot::default()
        };
        let (text, copied) = copy_report(&trace, None, None);
        assert!(!copied);
        assert!(copy_report(&trace, None, Some(&text)).1);
        trace.hops.push(Hop {
            ttl: 2,
            probes: vec![],
        });
        let (next, copied) = copy_report(&trace, None, Some(&text));
        assert!(!copied);
        trace.status = "reached".into();
        assert!(!copy_report(&trace, None, Some(&next)).1);
        let (finished, _) = copy_report(&trace, None, None);
        assert!(!copy_report(&trace, Some("2026-12-30".into()), Some(&finished)).1);
    }
}
