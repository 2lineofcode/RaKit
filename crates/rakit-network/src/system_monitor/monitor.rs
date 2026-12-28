use super::{
    component_metrics::{HardwareSnapshot, PowerSampler},
    traffic,
};
mod process_inventory;
pub use process_inventory::Status;
pub(super) use process_inventory::{process_path, short_process_info, short_process_name};
use serde::Serialize;
use std::{
    collections::HashMap,
    ffi::CStr,
    mem::size_of,
    sync::OnceLock,
    time::{Duration, Instant},
};

const MAX_PIDS: usize = 8192;
const MAX_INTERVAL: Duration = Duration::from_secs(8);

unsafe extern "C" {
    fn mach_port_deallocate(
        task: libc::mach_port_t,
        name: libc::mach_port_t,
    ) -> libc::kern_return_t;
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub chip: Option<&'static str>,
    pub macos_version: Option<&'static str>,
    pub uptime_seconds: Option<u64>,
    pub cpu: Option<f64>,
    pub cpu_history: Vec<f64>,
    pub ram_used: Option<u64>,
    pub ram_total: Option<u64>,
    pub traffic: Option<traffic::Rate>,
    pub processes: Option<Vec<Process>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub process_rates_pending: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub omitted_process_pids: Vec<i32>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Process {
    pub pid: i32,
    pub identity: String,
    pub can_signal: bool,
    pub name: String,
    pub cpu: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub power: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub energy_impact: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<process_inventory::Status>,
    pub icon: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_pid: Option<i32>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub is_app: bool,
}

pub(super) enum ProcessList {
    Hidden,
    Tray,
    Dashboard,
}

#[derive(Default)]
pub(super) struct Sampler {
    generation: u64,
    processes: Option<(Instant, HashMap<i32, Usage>)>,
    icons: HashMap<(i32, u64), Option<String>>,
    at: Option<Instant>,
    pub power: PowerSampler,
}

impl Sampler {
    pub(super) fn hardware(&mut self, temperatures: [Option<f64>; 2]) -> HardwareSnapshot {
        HardwareSnapshot::sample(&mut self.power, temperatures)
    }

    pub(super) fn sample_with_processes(
        &mut self,
        generation: u64,
        (cpu, cpu_history, traffic): (Option<f64>, Vec<f64>, Option<traffic::Rate>),
    ) -> Snapshot {
        let now = Instant::now();
        if self.generation != generation
            || self
                .at
                .is_some_and(|at| now.duration_since(at) > MAX_INTERVAL)
        {
            *self = Self {
                generation,
                ..Self::default()
            };
        }
        self.at = Some(now);
        self.summary(cpu, cpu_history, traffic, ProcessList::Dashboard)
    }

    pub(super) fn summary(
        &mut self,
        cpu: Option<f64>,
        cpu_history: Vec<f64>,
        traffic: Option<traffic::Rate>,
        processes: ProcessList,
    ) -> Snapshot {
        static CHIP: OnceLock<Option<String>> = OnceLock::new();
        static MACOS_VERSION: OnceLock<Option<String>> = OnceLock::new();
        let (ram_used, ram_total) = memory();

        let (processes, process_rates_pending, omitted_process_pids) = match processes {
            ProcessList::Hidden => {
                self.processes = None;
                self.icons.clear();
                (None, false, Vec::new())
            }
            list => self
                .sample_processes(Instant::now(), matches!(list, ProcessList::Dashboard))
                .map_or_else(
                    || (None, false, Vec::new()),
                    |(rows, pending, omitted)| (Some(rows), pending, omitted),
                ),
        };
        Snapshot {
            chip: CHIP
                .get_or_init(|| sysctl_text(c"machdep.cpu.brand_string"))
                .as_deref(),
            macos_version: MACOS_VERSION
                .get_or_init(|| sysctl_text(c"kern.osproductversion"))
                .as_deref(),
            uptime_seconds: uptime_seconds(),
            cpu,
            cpu_history,
            ram_used,
            ram_total,
            traffic,
            processes,
            process_rates_pending,
            omitted_process_pids,
        }
    }

    fn sample_processes(
        &mut self,
        now: Instant,
        dashboard: bool,
    ) -> Option<(Vec<Process>, bool, Vec<i32>)> {
        let previous = self.processes.take();
        let pids = process_pids()?;
        let current = pids
            .iter()
            .filter_map(|&pid| usage(pid, dashboard).map(|usage| (pid, usage)))
            .collect();
        let baseline = previous.filter(|(at, _)| {
            let elapsed = now.duration_since(*at);
            !elapsed.is_zero() && elapsed <= MAX_INTERVAL
        });
        let (at, before) = baseline.unwrap_or_else(|| (now, HashMap::new()));
        let elapsed = now.duration_since(at);
        let mut rows = process_deltas(&before, &current, elapsed);
        let mut icons = HashMap::new();
        let mut icon_for = |pid, start| {
            let key = (pid, start);
            let icon = self.icons.get(&key).cloned().unwrap_or_else(|| {
                let icon = process_icon(pid)?;
                (process_start(pid) == Some(start)).then_some(icon)
            });
            icons.insert(key, icon.clone());
            icon
        };
        let (result, omitted) = if dashboard {
            process_inventory::collect(&pids, rows, elapsed, icon_for)
        } else {
            let pending = elapsed.is_zero();
            rows.sort_unstable_by_key(|row| {
                let rank = if pending {
                    Some(row.usage.footprint)
                } else {
                    row.cpu
                };
                (std::cmp::Reverse(rank), row.pid)
            });
            let result = rows
                .into_iter()
                .filter_map(
                    |ProcessDelta {
                         pid, usage, cpu, ..
                     }| {
                        if !pending && cpu.is_none() {
                            return None;
                        }
                        let name = process_name(pid, usage.start)?;
                        Some(Process {
                            pid,
                            identity: format!("{pid}:{}", usage.start),
                            can_signal: false,
                            name,
                            cpu: cpu.map(|cpu| process_cpu_percent(cpu, elapsed)),
                            memory_bytes: Some(usage.footprint),
                            power: None,
                            energy_impact: None,
                            status: None,
                            icon: icon_for(pid, usage.start),
                            parent_pid: None,
                            is_app: false,
                        })
                    },
                )
                .take(8)
                .collect();
            (result, Vec::new())
        };
        self.icons = icons;
        self.processes = Some((now, current));
        Some((result, elapsed.is_zero(), omitted))
    }
}

fn process_cpu_percent(cpu: u64, elapsed: Duration) -> f64 {
    cpu as f64 / elapsed.as_nanos() as f64 * 100.
}

fn process_name(pid: i32, start: u64) -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: proc_name receives a live writable buffer of the advertised size.
    if unsafe { libc::proc_name(pid, name.as_mut_ptr().cast(), name.len() as u32) } <= 0 {
        return None;
    }
    // Recheck the identity after reading the display name. PIDs can be reused during sampling.
    if process_start(pid) != Some(start) {
        return None;
    }
    Some(
        CStr::from_bytes_until_nul(&name)
            .ok()?
            .to_string_lossy()
            .into_owned(),
    )
}

fn sysctl_text(name: &CStr) -> Option<String> {
    let mut bytes = [0u8; 128];
    let mut len = bytes.len();
    // SAFETY: The name is NUL-terminated, the output buffer has len writable bytes,
    // and no new value is supplied.
    if unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            bytes.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    let value = CStr::from_bytes_with_nul(bytes.get(..len)?)
        .ok()?
        .to_str()
        .ok()?
        .trim();
    (!value.is_empty() && !value.chars().any(char::is_control)).then(|| value.to_owned())
}

fn uptime_seconds() -> Option<u64> {
    let mut elapsed = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: elapsed is writable as a timespec. On macOS this clock includes sleep time.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC_RAW, &mut elapsed) } != 0 {
        return None;
    }
    u64::try_from(elapsed.tv_sec).ok()
}

#[allow(deprecated)] // Reuse libc's Mach port accessors.
pub(super) fn cpu_ticks() -> Option<[u32; 4]> {
    let mut ticks: libc::host_cpu_load_info = unsafe { std::mem::zeroed() };
    let mut tick_count = libc::HOST_CPU_LOAD_INFO_COUNT;
    // SAFETY: ticks has the writable size for this Mach flavor. Release the returned send right.
    let ok = unsafe {
        let host = libc::mach_host_self();
        let ok = libc::host_statistics(
            host,
            libc::HOST_CPU_LOAD_INFO,
            (&mut ticks as *mut libc::host_cpu_load_info).cast(),
            &mut tick_count,
        ) == 0;
        mach_port_deallocate(libc::mach_task_self(), host);
        ok
    };
    (ok && tick_count == libc::HOST_CPU_LOAD_INFO_COUNT).then_some(ticks.cpu_ticks)
}

#[allow(deprecated)] // Reuse libc's Mach port accessors.
fn memory() -> (Option<u64>, Option<u64>) {
    let mut vm: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut vm_count = libc::HOST_VM_INFO64_COUNT;
    let mut total = 0u64;
    let mut total_size = size_of::<u64>();
    let mut mib = [libc::CTL_HW, libc::HW_MEMSIZE];
    // SAFETY: Both output buffers match their Mach and sysctl flavors. Release the returned send right.
    let (vm_ok, total_ok, page_size) = unsafe {
        let host = libc::mach_host_self();
        let vm_ok = libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            (&mut vm as *mut libc::vm_statistics64).cast(),
            &mut vm_count,
        ) == 0;
        mach_port_deallocate(libc::mach_task_self(), host);
        let total_ok = libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as _,
            (&mut total as *mut u64).cast(),
            &mut total_size,
            std::ptr::null_mut(),
            0,
        ) == 0;
        (vm_ok, total_ok, libc::sysconf(libc::_SC_PAGESIZE))
    };
    let total = (total_ok && total_size == size_of::<u64>() && total > 0).then_some(total);
    let used = total.filter(|_| vm_ok && page_size > 0).map(|total| {
        let used_pages = u64::from(vm.internal_page_count)
            .saturating_sub(u64::from(vm.purgeable_count))
            + u64::from(vm.wire_count)
            + u64::from(vm.compressor_page_count);
        (used_pages * page_size as u64).min(total)
    });
    (used, total)
}

pub(super) fn cpu_percent(before: [u32; 4], after: [u32; 4]) -> Option<f64> {
    let ticks =
        std::array::from_fn::<_, 4, _>(|index| u64::from(after[index].wrapping_sub(before[index])));
    let total: u64 = ticks.iter().sum();
    (total != 0)
        .then(|| (total - ticks[libc::CPU_STATE_IDLE as usize]) as f64 / total as f64 * 100.)
}

#[derive(Clone, Copy)]
struct Usage {
    start: u64,
    pub cpu: u64,
    footprint: u64,
    disk_read: u64,
    disk_written: u64,
    context_switches: Option<u32>,
    running: Option<bool>,
    energy: Option<u64>,
}

#[repr(C)]
struct RusageV6 {
    v4: libc::rusage_info_v4,
    v5_flags: u64,
    perf_counters: [u64; 4],
    energy_nj: u64,
    tail: [u64; 15],
}
const RUSAGE_INFO_V6: i32 = 6;

fn usage(pid: i32, dashboard: bool) -> Option<Usage> {
    // SAFETY: rusage_info_v6 in Darwin's sys/resource.h is the v4 prefix, flags,
    // four counters, energy_nj, then 15 more u64 fields. Both requested flavors
    // fit the writable buffer. Only integer fields are read after the call succeeds.
    unsafe {
        let mut raw: RusageV6 = std::mem::zeroed();
        let buffer = (&mut raw as *mut RusageV6).cast();
        let has_energy = libc::proc_pid_rusage(pid, RUSAGE_INFO_V6, buffer) == 0;
        if !has_energy
            && (std::io::Error::last_os_error().raw_os_error() != Some(libc::EINVAL)
                || libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, buffer) != 0)
        {
            return None;
        }
        let task = dashboard.then(|| task_info(pid)).flatten();
        Some(Usage {
            start: raw.v4.ri_proc_start_abstime,
            cpu: cpu_time_ns(raw.v4.ri_user_time.checked_add(raw.v4.ri_system_time)?)?,
            footprint: raw.v4.ri_phys_footprint,
            disk_read: raw.v4.ri_diskio_bytesread,
            disk_written: raw.v4.ri_diskio_byteswritten,
            context_switches: task.as_ref().map(|info| info.pti_csw as u32),
            running: task.map(|info| info.pti_numrunning > 0),
            energy: has_energy.then_some(raw.energy_nj),
        })
    }
}

#[allow(deprecated)] // Reuse libc's Mach timebase accessor.
fn cpu_time_ns(ticks: u64) -> Option<u64> {
    static TIMEBASE: OnceLock<Option<(u32, u32)>> = OnceLock::new();
    let (numer, denom) = (*TIMEBASE.get_or_init(|| {
        let mut info = std::mem::MaybeUninit::<libc::mach_timebase_info_data_t>::uninit();
        // SAFETY: mach_timebase_info initializes this exact record on success.
        let info = unsafe {
            (libc::mach_timebase_info(info.as_mut_ptr()) == 0).then(|| info.assume_init())?
        };
        (info.numer != 0 && info.denom != 0).then_some((info.numer, info.denom))
    }))?;

    // The rusage CPU counters are Mach ticks. Widen before scaling cumulative values.
    u64::try_from(u128::from(ticks) * u128::from(numer) / u128::from(denom)).ok()
}

fn task_info(pid: i32) -> Option<libc::proc_taskinfo> {
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let size = size_of::<libc::proc_taskinfo>() as i32;
    // SAFETY: PROC_PIDTASKINFO writes this exact record, which is read only on a complete result.
    unsafe {
        (libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        ) == size)
            .then(|| info.assume_init())
    }
}

pub(super) fn process_start(pid: i32) -> Option<u64> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage_info_v0>::uninit();
    // SAFETY: V0 writes this exact buffer layout, which is read only on success.
    unsafe {
        (libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V0, usage.as_mut_ptr().cast()) == 0)
            .then(|| usage.assume_init().ri_proc_start_abstime)
    }
}

fn energy_impact(before: Usage, after: Usage, cpu: u64, elapsed: Duration) -> Option<f64> {
    if elapsed.is_zero() {
        return None;
    }
    let disk_bytes = after.disk_read.checked_sub(before.disk_read)? as f64
        + after.disk_written.checked_sub(before.disk_written)? as f64;
    let switches = f64::from(
        after
            .context_switches?
            .checked_sub(before.context_switches?)?,
    );
    let seconds = elapsed.as_secs_f64();
    Some(
        process_cpu_percent(cpu, elapsed)
            + disk_bytes / seconds / 1_000_000. * 0.4
            + switches / seconds / 1_000. * 0.3,
    )
}

pub(super) fn process_pids() -> Option<Vec<i32>> {
    let mut pids = vec![0i32; MAX_PIDS];
    let bytes = (pids.len() * size_of::<i32>()) as i32;
    // SAFETY: proc_listallpids writes only within the supplied buffer, measured in bytes.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    let size = usize::try_from(count)
        .ok()
        .filter(|count| (1..=MAX_PIDS).contains(count))?;
    pids.truncate(size);
    pids.retain(|pid| *pid > 0);
    Some(pids)
}

struct ProcessDelta {
    pid: i32,
    usage: Usage,
    pub cpu: Option<u64>,
    energy: Option<u64>,
    pub energy_impact: Option<f64>,
}

fn process_deltas(
    before: &HashMap<i32, Usage>,
    after: &HashMap<i32, Usage>,
    elapsed: Duration,
) -> Vec<ProcessDelta> {
    after
        .iter()
        .map(|(&pid, &next)| {
            let prior = before.get(&pid).filter(|prior| prior.start == next.start);
            let cpu = prior.and_then(|prior| next.cpu.checked_sub(prior.cpu));
            let energy = prior
                .and_then(|prior| prior.energy)
                .zip(next.energy)
                .and_then(|(prior, next)| next.checked_sub(prior));
            let energy_impact = prior
                .zip(cpu)
                .and_then(|(&prior, cpu)| energy_impact(prior, next, cpu, elapsed));
            ProcessDelta {
                pid,
                usage: next,
                cpu,
                energy,
                energy_impact,
            }
        })
        .collect()
}

fn process_icon(pid: i32) -> Option<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use objc2::{AnyThread, rc::autoreleasepool};
    use objc2_app_kit::{
        NSBitmapImageFileType, NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext,
        NSImageInterpolation, NSRunningApplication,
    };
    use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize};

    autoreleasepool(|_| {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        let image = app.icon()?;
        // SAFETY: A null planes pointer asks AppKit to allocate a 32×32 RGBA bitmap.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(), std::ptr::null_mut(), 32, 32, 8, 4, true, false,
                NSDeviceRGBColorSpace, 0, 0,
            )
        }?;
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap)?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        context.setImageInterpolation(NSImageInterpolation::High);
        image.drawInRect(NSRect::new(NSPoint::ZERO, NSSize::new(32., 32.)));
        NSGraphicsContext::restoreGraphicsState_class();
        // SAFETY: An empty properties dictionary is valid for PNG encoding.
        let data = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &NSDictionary::new(),
            )
        }?;
        if data.len() > 8 * 1024 {
            return None;
        }
        Some(format!(
            "data:image/png;base64,{}",
            STANDARD.encode(data.to_vec())
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_sampling_reads_identity_and_optional_context_switches() {
        let pid = std::process::id() as i32;
        let sample = usage(pid, true).unwrap();
        assert_eq!(process_start(pid), Some(sample.start));
        assert!(sample.context_switches.is_some());
        assert_eq!(usage(pid, false).unwrap().context_switches, None);
    }

    #[test]
    fn cpu_tracks_busy_ticks_and_handles_tick_wrap() {
        assert_eq!(cpu_percent([0; 4], [10, 5, 10, 0]), Some(60.));
        assert_eq!(cpu_percent([u32::MAX, 0, 4, 0], [0, 0, 5, 0]), Some(50.));
        assert_eq!(cpu_percent([0; 4], [0; 4]), None);
    }

    #[test]
    fn process_deltas_distinguish_unavailable_counters_from_zero() {
        let sample = |start, cpu, energy| Usage {
            start,
            cpu,
            energy,
            footprint: 100,
            disk_read: cpu,
            disk_written: 0,
            context_switches: Some(0),
            running: None,
        };
        let before = HashMap::from([
            (1, sample(1, 100, Some(200))),
            (2, sample(2, 300, Some(400))),
            (3, sample(3, 500, Some(600))),
            (4, sample(4, 700, None)),
        ]);
        let after = HashMap::from([
            (1, sample(1, 150, Some(300))),
            (2, sample(5, 350, Some(500))),
            (3, sample(3, 550, Some(500))),
            (4, sample(4, 750, Some(800))),
        ]);
        let mut actual = process_deltas(&before, &after, Duration::from_secs(2))
            .into_iter()
            .map(|row| (row.pid, row.cpu, row.energy))
            .collect::<Vec<_>>();
        actual.sort_unstable();
        assert_eq!(
            actual,
            [
                (1, Some(50), Some(100)),
                (2, None, None),
                (3, Some(50), None),
                (4, Some(50), None)
            ]
        );
    }

    #[test]
    fn energy_impact_uses_rates_and_rejects_reset_or_reused_pids() {
        let before = Usage {
            start: 1,
            cpu: 0,
            footprint: 0,
            energy: None,
            disk_read: 100,
            disk_written: 200,
            context_switches: Some(1),
            running: None,
        };
        let after = Usage {
            cpu: 600_000_000,
            disk_read: 1_000_100,
            disk_written: 1_000_200,
            context_switches: Some(2001),
            ..before
        };
        let impact = |after, elapsed| {
            process_deltas(
                &HashMap::from([(1, before)]),
                &HashMap::from([(1, after)]),
                elapsed,
            )[0]
            .energy_impact
        };
        let elapsed = Duration::from_secs(2);
        assert_eq!(impact(after, elapsed), Some(30.7));
        assert_eq!(impact(before, elapsed), Some(0.));
        assert_eq!(impact(after, Duration::ZERO), None);
        assert_eq!(impact(Usage { start: 2, ..after }, elapsed), None);
        assert_eq!(
            impact(
                Usage {
                    context_switches: None,
                    ..after
                },
                elapsed
            ),
            None
        );
        assert_eq!(
            impact(
                Usage {
                    disk_written: 199,
                    ..after
                },
                elapsed
            ),
            None
        );
        assert_eq!(
            impact(
                Usage {
                    context_switches: Some(0),
                    ..after
                },
                elapsed
            ),
            None
        );
    }

    #[test]
    fn extracts_a_small_icon_when_finder_is_running() {
        use objc2_app_kit::NSRunningApplication;
        use objc2_foundation::NSString;
        let finder = NSRunningApplication::runningApplicationsWithBundleIdentifier(
            &NSString::from_str("com.apple.finder"),
        )
        .firstObject();
        if let Some(finder) = finder {
            let icon = process_icon(finder.processIdentifier()).unwrap();
            assert!(icon.starts_with("data:image/png;base64,iVBOR"));
            assert!(icon.len() < 12 * 1024);
        }
    }
}
