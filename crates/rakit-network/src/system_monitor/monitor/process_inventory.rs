use super::{Process, ProcessDelta, process_start};
use crate::system_monitor::process_actions::{detailed_process_info, read_process_version};
use objc2_app_kit::{NSApplicationActivationPolicy, NSWorkspace};
use std::{
    collections::HashMap,
    ffi::CStr,
    mem::{MaybeUninit, size_of},
    path::Path,
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub enum Status {
    Starting,
    Running,
    Sleeping,
    Stopped,
    Zombie,
    Exited,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Starting => "Starting",
            Self::Running => "Running",
            Self::Sleeping => "Sleeping",
            Self::Stopped => "Stopped",
            Self::Zombie => "Zombie",
            Self::Exited => "Exited",
        }
    }
}

fn process_status(status: u32, running: Option<bool>) -> Option<Status> {
    match status {
        libc::SIDL => Some(Status::Starting),
        libc::SSTOP => Some(Status::Stopped),
        libc::SZOMB => Some(Status::Zombie),
        libc::SRUN | libc::SSLEEP => Some(if running.unwrap_or(status == libc::SRUN) {
            Status::Running
        } else {
            Status::Sleeping
        }),
        _ => None,
    }
}

struct Metadata {
    status: u32,
    parent_pid: Option<i32>,
    started: Option<(u64, u64)>,
    identity: String,
    can_signal: bool,
    name: String,
}

pub(super) fn collect(
    pids: &[i32],
    rows: Vec<ProcessDelta>,
    elapsed: Duration,
    mut icon_for: impl FnMut(i32, u64) -> Option<String>,
) -> (Vec<Process>, Vec<i32>) {
    let apps: HashMap<_, _> = objc2::rc::autoreleasepool(|_| {
        NSWorkspace::sharedWorkspace()
            .runningApplications()
            .iter()
            .filter(|app| app.activationPolicy() == NSApplicationActivationPolicy::Regular)
            .map(|app| {
                (
                    app.processIdentifier(),
                    app.localizedName().map(|name| name.to_string()),
                )
            })
            .collect()
    });
    let energy_total: f64 = rows
        .iter()
        .filter_map(|row| row.energy)
        .map(|energy| energy as f64)
        .sum();
    let measured: HashMap<_, _> = rows.into_iter().map(|row| (row.pid, row)).collect();
    let inventory: HashMap<_, _> = pids
        .iter()
        .filter_map(|&pid| {
            let start = measured.get(&pid).map(|row| row.usage.start);
            Some((pid, metadata(pid, start)?))
        })
        .collect();

    let mut omitted = Vec::new();
    let processes = pids
        .iter()
        .filter_map(|pid| {
            let Some(row) = inventory.get(pid) else {
                omitted.push(*pid);
                return None;
            };
            let app = apps.get(pid);
            let sample = measured.get(pid);
            let energy = sample.and_then(|row| row.energy);
            let parent_pid = row.parent_pid.filter(|parent_pid| {
                app.is_none()
                    && inventory.get(parent_pid).is_some_and(|parent| {
                        valid_parent(*pid, row.started, *parent_pid, parent.started)
                    })
            });
            Some(Process {
                pid: *pid,
                parent_pid,
                is_app: app.is_some(),
                identity: row.identity.clone(),
                can_signal: row.can_signal,
                name: app
                    .and_then(Option::as_ref)
                    .cloned()
                    .unwrap_or_else(|| row.name.clone()),
                cpu: sample
                    .and_then(|row| row.cpu)
                    .map(|cpu| super::process_cpu_percent(cpu, elapsed)),
                memory_bytes: sample.map(|row| row.usage.footprint),
                power: energy
                    .filter(|_| energy_total > 0.)
                    .map(|value| value as f64 / energy_total * 100.),
                energy_impact: sample.and_then(|row| row.energy_impact),
                status: process_status(row.status, sample.and_then(|row| row.usage.running)),
                icon: sample
                    .filter(|_| app.is_some())
                    .and_then(|row| icon_for(*pid, row.usage.start)),
            })
        })
        .collect();
    (processes, omitted)
}

fn valid_parent(
    pid: i32,
    started: Option<(u64, u64)>,
    parent: i32,
    parent_started: Option<(u64, u64)>,
) -> bool {
    // PID 1 lives for the boot. Other links require birth times to reject a reused parent PID.
    parent > 0
        && parent != pid
        && (parent == 1
            || started
                .zip(parent_started)
                .is_some_and(|(child, birth)| (birth, parent) < (child, pid)))
}

fn metadata(pid: i32, start: Option<u64>) -> Option<Metadata> {
    let version = if start.is_none() {
        Some(read_process_version(pid)?)
    } else {
        None
    };
    let detailed = start.and_then(|_| detailed_process_info(pid));
    let can_signal = detailed.as_ref().is_some_and(|info| info.can_signal(pid));
    let full = detailed.map(|info| info.bsd).or_else(|| {
        let mut info = MaybeUninit::<libc::proc_bsdinfo>::uninit();
        let size = size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: Full BSD info writes this exact record, read only after a complete result.
        unsafe {
            (libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                size,
            ) == size)
                .then(|| info.assume_init())
        }
    });
    let (parent_pid, started, name, status) = if let Some(info) = full {
        (
            info.pbi_ppid,
            Some((info.pbi_start_tvsec, info.pbi_start_tvusec)),
            process_label(info.pbi_name).or_else(|| process_label(info.pbi_comm)),
            info.pbi_status,
        )
    } else {
        let info = short_process_info(pid)?;
        (
            info.pbsi_ppid,
            None,
            process_label(info.pbsi_comm),
            info.pbsi_status,
        )
    };
    let name = if name.as_ref().is_none_or(|label| label.len() >= 15) {
        let mut path = [0; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        process_path(pid, &mut path)
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .filter(|name| !name.chars().any(char::is_control))
            .map(str::to_owned)
            .or(name)?
    } else {
        name?
    };
    let identity = if let Some(start) = start {
        (process_start(pid) == Some(start)).then(|| format!("{pid}:{start}"))?
    } else {
        let version = version?;
        (read_process_version(pid) == Some(version)).then(|| format!("{pid}:version:{version}"))?
    };
    Some(Metadata {
        status,
        parent_pid: i32::try_from(parent_pid).ok().filter(|&pid| pid > 0),
        started,
        name,
        identity,
        can_signal,
    })
}

fn process_label<const N: usize>(bytes: [libc::c_char; N]) -> Option<String> {
    let bytes = bytes.map(|byte| byte as u8);
    let end = bytes.iter().position(|&byte| byte == 0).unwrap_or(N);
    let name = String::from_utf8_lossy(&bytes[..end]);
    (!name.is_empty() && !name.chars().any(char::is_control)).then(|| name.into_owned())
}

pub(in crate::system_monitor) fn process_path(pid: i32, path: &mut [u8]) -> Option<&Path> {
    // SAFETY: proc_pidpath receives a writable buffer of the advertised size.
    if unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) } <= 0 {
        return None;
    }
    CStr::from_bytes_until_nul(path)
        .ok()?
        .to_str()
        .ok()
        .map(Path::new)
}

pub(in crate::system_monitor) fn short_process_name(pid: i32) -> Option<String> {
    let info = short_process_info(pid)?;
    process_label(info.pbsi_comm)
}

pub(in crate::system_monitor) fn short_process_info(pid: i32) -> Option<libc::proc_bsdshortinfo> {
    let mut info = MaybeUninit::<libc::proc_bsdshortinfo>::uninit();
    let size = size_of::<libc::proc_bsdshortinfo>() as i32;
    // SAFETY: This flavor writes the short BSD record. Read only after a complete result.
    unsafe {
        (libc::proc_pidinfo(
            pid,
            libc::PROC_PIDT_SHORTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        ) == size)
            .then(|| info.assume_init())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_preserves_kernel_lifecycle_and_uses_running_threads_when_available() {
        assert_eq!(
            process_status(libc::SRUN, Some(false)),
            Some(Status::Sleeping)
        );
        assert_eq!(
            process_status(libc::SSLEEP, Some(true)),
            Some(Status::Running)
        );
        assert_eq!(process_status(libc::SRUN, None), Some(Status::Running));
        assert_eq!(
            process_status(libc::SSTOP, Some(true)),
            Some(Status::Stopped)
        );
        assert_eq!(
            process_status(libc::SZOMB, Some(true)),
            Some(Status::Zombie)
        );
        assert_eq!(process_status(0, None), None);
    }

    #[test]
    fn parent_links_reject_pid_reuse_and_cycles_at_equal_birth_times() {
        assert!(valid_parent(20, Some((10, 0)), 10, Some((9, 0))));
        assert!(!valid_parent(20, Some((10, 0)), 10, Some((11, 0))));
        assert!(!valid_parent(20, Some((10, 0)), 20, Some((10, 0))));
        assert!(valid_parent(20, Some((10, 0)), 10, Some((10, 0))));
        assert!(!valid_parent(10, Some((10, 0)), 20, Some((10, 0))));
        assert!(valid_parent(408, None, 1, None));
        assert!(!valid_parent(20, None, 10, None));
    }
}
