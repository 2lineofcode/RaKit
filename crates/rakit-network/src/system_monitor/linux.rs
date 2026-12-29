//! Linux dashboard, sampled on the existing background worker.
pub mod layout;
#[path = "linux_sensors.rs"]
mod sensors;
use rakit_core::linux;
use std::path::PathBuf;
use std::{collections::HashMap, fs, os::unix::fs::MetadataExt, time::Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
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
#[derive(Clone, Default)]
pub struct Process {
    pub pid: i32,
    pub identity: String,
    pub can_signal: bool,
    pub name: String,
    pub cpu: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub power: Option<f64>,
    pub energy_impact: Option<f64>,
    pub status: Option<Status>,
    pub parent_pid: Option<i32>,
    pub is_app: bool,
}
#[derive(Clone, Default)]
pub struct System {
    pub chip: Option<&'static str>,
    pub kernel: Option<&'static str>,
    pub uptime_seconds: Option<u64>,
    pub cpu: Option<f64>,
    pub cpu_history: Vec<f64>,
    pub ram_used: Option<u64>,
    pub ram_total: Option<u64>,
    pub traffic: Option<Rate>,
    pub processes: Option<Vec<Process>>,
    pub process_rates_pending: bool,
    pub omitted_process_pids: Vec<i32>,
}
#[derive(Clone, Default)]
pub struct Snapshot {
    pub system: System,
    pub thermal: Option<&'static str>,
    pub gpu_history: Vec<f64>,
    pub download_history: Vec<f64>,
    pub hardware: HardwareSnapshot,
    pub disk: Option<Disk>,
    pub battery: Option<Battery>,
    pub fans: Option<Fans>,
}
#[derive(Clone, Copy)]
pub struct Battery {
    pub percent: f64,
    pub health: Option<f64>,
    pub cycles: Option<u64>,
    pub charging: Option<bool>,
    pub plugged_in: Option<bool>,
}
#[derive(Clone, Copy)]
pub struct Disk {
    pub available: u64,
    pub total: u64,
}
#[derive(Clone, Copy)]
pub struct Fans {
    pub count: u8,
    pub rpm: Option<f64>,
}
#[derive(Clone, Copy)]
pub struct Rate {
    pub download: f64,
    pub upload: f64,
}
#[derive(Clone, Default)]
pub struct HardwareSnapshot {
    pub gpu: Option<f64>,
    pub swap_used: Option<u64>,
    pub memory_pressure: Option<&'static str>,
    pub cpu_celsius: Option<f64>,
    pub gpu_celsius: Option<f64>,
    pub cpu_watts: Option<f64>,
    pub gpu_watts: Option<f64>,
}
#[derive(Clone, Default)]
pub struct Details {
    pub parent_pid: Option<i32>,
    pub parent_name: Option<String>,
    pub uid: Option<u32>,
    pub executable: Option<String>,
    pub threads: Option<u32>,
    pub open_files: Option<u32>,
    pub started_at: Option<u64>,
    pub working_directory: Option<String>,
    pub listening_ports: Option<Vec<String>>,
    pub disk_read: Option<u64>,
    pub disk_written: Option<u64>,
}
#[derive(Clone, Copy)]
pub enum Action {
    Terminate,
    ForceQuit,
}

#[derive(Default)]
pub struct Dashboard {
    previous: Option<Instant>,
    cpu: Option<(u64, u64)>,
    bytes: Option<(u64, u64)>,
    ticks: HashMap<(i32, u64), u64>,
    cpu_history: Vec<f64>,
    download_history: Vec<f64>,
    gpu_history: Vec<f64>,
    packages: HashMap<PathBuf, u64>,
}

fn cpu_ticks() -> Option<(u64, u64)> {
    let stat = fs::read_to_string("/proc/stat").ok()?;
    let values = stat
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(str::parse::<u64>)
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some((values.iter().sum(), values.get(3)? + values.get(4)?))
}

fn traffic() -> Option<(u64, u64)> {
    let mut totals = (0, 0);
    for line in fs::read_to_string("/proc/net/dev").ok()?.lines().skip(2) {
        let (name, counts) = line.rsplit_once(':')?;
        if name.trim() == "lo" {
            continue;
        }
        let mut fields = counts.split_whitespace();
        totals.0 += fields.next()?.parse::<u64>().ok()?;
        totals.1 += fields.nth(7)?.parse::<u64>().ok()?;
    }
    Some(totals)
}

fn record(history: &mut Vec<f64>, value: Option<f64>) -> Vec<f64> {
    if let Some(value) = value {
        if history.len() == 20 {
            history.remove(0);
        }
        history.push(value);
    }
    history.clone()
}

impl Dashboard {
    pub fn sample(&mut self, _: u32) -> Snapshot {
        self.read(false)
    }
    pub fn tray_sample(&mut self) -> System {
        self.read(true).system
    }
    fn read(&mut self, summary: bool) -> Snapshot {
        let now = Instant::now();
        let dt = self
            .previous
            .replace(now)
            .map(|at| (now - at).as_secs_f64())
            .filter(|dt| *dt > 0. && *dt <= 8.);
        let cpu = std::mem::replace(&mut self.cpu, cpu_ticks())
            .zip(self.cpu)
            .and_then(|((t, i), (total, idle))| {
                let delta = total.checked_sub(t)?;
                let busy = delta.checked_sub(idle.checked_sub(i)?)?;
                (delta > 0 && dt.is_some()).then(|| 100. * busy as f64 / delta as f64)
            });
        let traffic = std::mem::replace(&mut self.bytes, traffic())
            .zip(self.bytes)
            .and_then(|((rx, tx), (r, t))| {
                Some(Rate {
                    download: r.checked_sub(rx)? as f64 / dt?,
                    upload: t.checked_sub(tx)? as f64 / dt?,
                })
            });
        let memory = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let kb = |key: &str| {
            memory
                .lines()
                .find_map(|line| line.strip_prefix(key))?
                .split_whitespace()
                .next()?
                .parse::<u64>()
                .ok()?
                .checked_mul(1024)
        };
        let used = |total: &str, free: &str| kb(total)?.checked_sub(kb(free)?);
        if summary {
            return Snapshot {
                system: System {
                    cpu,
                    traffic,
                    ram_used: used("MemTotal:", "MemAvailable:"),
                    ..Default::default()
                },
                ..Default::default()
            };
        }
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok();
        let previous = std::mem::take(&mut self.ticks);
        let processes = linux::pids().ok().map(|pids| {
            pids.take(65536)
                .filter_map(|pid| {
                    let p = linux::process(pid)?;
                    let key = (pid, p.start);
                    self.ticks.insert(key, p.ticks);
                    let cpu = previous.get(&key).and_then(|ticks| {
                        let diff = p.ticks.checked_sub(*ticks)?;
                        Some(100. * diff as f64 / (hz > 0).then_some(hz)? as f64 / dt?)
                    });
                    Some(Process {
                        pid,
                        name: p.name,
                        identity: format!("{pid}:{}", p.start),
                        parent_pid: Some(p.parent),
                        cpu,
                        status: Some(match p.state {
                            b'R' => Status::Running,
                            b'T' | b't' => Status::Stopped,
                            _ => Status::Sleeping,
                        }),
                        memory_bytes: page.and_then(|size| p.rss_pages.checked_mul(size)),
                        can_signal: can_signal(pid),
                        ..Default::default()
                    })
                })
                .collect()
        });
        static KERNEL: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        let mut space = std::mem::MaybeUninit::uninit();
        let disk = (unsafe { libc::statvfs(c"/".as_ptr(), space.as_mut_ptr()) } == 0).then(|| {
            let v = unsafe { space.assume_init() };
            Disk {
                available: v.f_bavail * v.f_frsize,
                total: v.f_blocks * v.f_frsize,
            }
        });
        let mut result = Snapshot {
            system: System {
                chip: Some(std::env::consts::ARCH),
                kernel: KERNEL
                    .get_or_init(|| fs::read_to_string("/proc/sys/kernel/osrelease").ok())
                    .as_deref()
                    .map(str::trim),
                uptime_seconds: fs::read_to_string("/proc/uptime")
                    .ok()
                    .and_then(|v| v.split('.').next()?.parse().ok()),
                cpu,
                cpu_history: record(&mut self.cpu_history, cpu),
                ram_used: used("MemTotal:", "MemAvailable:"),
                ram_total: kb("MemTotal:"),
                traffic,
                processes,
                process_rates_pending: dt.is_none(),
                ..Default::default()
            },
            disk,
            download_history: record(&mut self.download_history, traffic.map(|r| r.download)),
            hardware: HardwareSnapshot {
                memory_pressure: fs::read_to_string("/proc/pressure/memory")
                    .ok()
                    .and_then(|v| {
                        let stalls = v
                            .lines()
                            .find(|s| s.starts_with("some "))?
                            .split_whitespace()
                            .find_map(|f| f.strip_prefix("avg10="))?
                            .parse::<f64>()
                            .ok()?;
                        // Percentage of time tasks stalled on memory over the last ten seconds.
                        Some(if stalls >= 10. {
                            "Critical"
                        } else if stalls >= 1. {
                            "Warning"
                        } else {
                            "Normal"
                        })
                    }),
                swap_used: used("SwapTotal:", "SwapFree:"),
                ..Default::default()
            },
            ..Default::default()
        };
        sensors::sample(std::path::Path::new("/sys/class"), &mut result);
        sensors::nvidia(&mut result.hardware);
        if result.hardware.cpu_watts.is_none() {
            result.hardware.cpu_watts = sensors::package_watts(
                std::path::Path::new("/sys/class/powercap"),
                &mut self.packages,
                dt,
            );
        }
        if let Some(rows) = &mut result.system.processes {
            let total = rows.iter().filter_map(|p| p.cpu).sum::<f64>();
            if total > 0. {
                for p in rows {
                    let share = p.cpu.map(|v| v / total);
                    p.power = share.map(|v| v * 100.);
                    p.energy_impact = share.zip(result.hardware.cpu_watts).map(|(v, w)| v * w);
                }
            }
        }
        result.gpu_history = record(&mut self.gpu_history, result.hardware.gpu);
        result
    }
}

const STALE: &str = "The selected process is no longer running.";
fn target(identity: &str) -> Result<(i32, linux::Process), String> {
    let (pid, start) = identity.split_once(':').ok_or(STALE)?;
    let pid = pid.parse::<i32>().map_err(|_| STALE)?;
    let p = linux::process(pid).ok_or(STALE)?;
    if start.parse::<u64>().ok() != Some(p.start) {
        return Err(STALE.into());
    }
    Ok((pid, p))
}
fn can_signal(pid: i32) -> bool {
    let uid = unsafe { libc::getuid() };
    uid != 0
        && uid == unsafe { libc::geteuid() }
        && pid > 1
        && pid as u32 != std::process::id()
        && fs::metadata(format!("/proc/{pid}")).is_ok_and(|m| m.uid() == uid)
}
pub(crate) fn signal_identity(pid: i32) -> Option<String> {
    let start = linux::process(pid)?.start;
    can_signal(pid).then(|| format!("{pid}:{start}"))
}

pub fn stop_process(identity: &str, action: Action) -> Result<(), String> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let (pid, _) = target(identity)?;
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return Err(STALE.into());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    if !can_signal(pid) {
        return Err("This process cannot be stopped by RaKit.".into());
    }
    target(identity)?;
    let signal = match action {
        Action::Terminate => libc::SIGTERM,
        Action::ForceQuit => libc::SIGKILL,
    };
    if unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(())
}
pub fn process_details(identity: &str) -> Result<Details, String> {
    let (pid, p) = target(identity)?;
    let dir = std::path::PathBuf::from(format!("/proc/{pid}"));
    let link = |name: &str| {
        fs::read_link(dir.join(name))
            .ok()?
            .into_os_string()
            .into_string()
            .ok()
    };
    let io = fs::read_to_string(dir.join("io")).unwrap_or_default();
    let bytes = |key: &str| {
        io.lines()
            .find_map(|l| l.strip_prefix(key))?
            .trim()
            .parse()
            .ok()
    };
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let started_at = fs::read_to_string("/proc/stat").ok().and_then(|s| {
        let boot = s
            .lines()
            .find_map(|l| l.strip_prefix("btime "))?
            .parse::<u64>()
            .ok()?;
        boot.checked_add(p.start.checked_div(u64::try_from(hz).ok()?)?)
    });
    let details = Details {
        started_at,
        disk_read: bytes("read_bytes:"),
        disk_written: bytes("write_bytes:"),
        parent_pid: Some(p.parent),
        parent_name: linux::process(p.parent).map(|p| p.name),
        uid: fs::metadata(&dir).ok().map(|m| m.uid()),
        threads: Some(p.threads),
        executable: link("exe"),
        working_directory: link("cwd"),
        open_files: fs::read_dir(dir.join("fd"))
            .ok()
            .map(|entries| entries.count() as u32),
        listening_ports: crate::local_ports::listening_for(pid).ok(),
    };
    target(identity)?;
    Ok(details)
}
pub fn reveal_process(identity: &str) -> Result<(), String> {
    let (pid, _) = target(identity)?;
    let path = fs::read_link(format!("/proc/{pid}/exe")).map_err(|_| STALE)?;
    target(identity)?;
    use std::fmt::Write;
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("['file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(b as char);
        } else {
            let _ = write!(uri, "%{b:02X}");
        }
    }
    uri.push_str("']");
    let mut reveal = std::process::Command::new("/usr/bin/gdbus");
    reveal.args([
        "call",
        "--session",
        "--dest",
        "org.freedesktop.FileManager1",
        "--object-path",
        "/org/freedesktop/FileManager1",
        "--method",
        "org.freedesktop.FileManager1.ShowItems",
        &uri,
        "",
    ]);
    if crate::process_wait::run_prepared(
        reveal,
        &std::sync::atomic::AtomicBool::new(false),
        std::time::Duration::from_secs(2),
    )
    .is_ok_and(|o| o.success)
    {
        return Ok(());
    }
    let mut command = std::process::Command::new("/usr/bin/xdg-open");
    command.arg(path.parent().ok_or(STALE)?);
    let output = crate::process_wait::run_prepared(
        command,
        &std::sync::atomic::AtomicBool::new(false),
        std::time::Duration::from_secs(5),
    )?;
    if output.success {
        Ok(())
    } else {
        Err("Unable to reveal executable.".into())
    }
}

#[test]
fn dashboard_tracks_this_process_and_rejects_stale_ids() {
    let snapshot = Dashboard::default().sample(0);
    let rows = snapshot.system.processes.unwrap();
    let p = rows
        .iter()
        .find(|p| p.pid as u32 == std::process::id())
        .unwrap();
    assert!(!p.can_signal);
    assert!(target(&p.identity).is_ok());
    let info = process_details(&p.identity).unwrap();
    assert!(info.started_at.is_some_and(|t| t > 0));
    assert!(info.disk_read.is_some() && info.disk_written.is_some());
    assert!(target(&format!("{}:0", p.pid)).is_err());
    assert!(snapshot.system.ram_total.unwrap() > 0);
}
