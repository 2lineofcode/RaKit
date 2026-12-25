use super::run_command;
use super::{component_metrics, monitor, smc, traffic};
use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState};
use serde::Serialize;
use std::{
    collections::VecDeque,
    ffi::CStr,
    mem::MaybeUninit,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

const SLOW_SAMPLE_INTERVAL: Duration = Duration::from_secs(8);
const CHART_SAMPLES: usize = 20;
const MAX_GAP: Duration = Duration::from_secs(8);

#[derive(Default)]
pub struct Dashboard {
    sampler: monitor::Sampler,
    session: u32,
    last: Option<Instant>,
    ticks: Option<[u32; 4]>,
    network: Option<traffic::Sample>,
    cpu_history: VecDeque<f64>,
    gpu_history: VecDeque<f64>,
    download_history: VecDeque<f64>,
    battery: Option<(Instant, Option<Battery>)>,
    slow: Option<SlowReadings>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub system: monitor::Snapshot,
    pub thermal: Option<&'static str>,
    pub gpu_history: Vec<f64>,
    pub download_history: Vec<f64>,
    #[serde(flatten)]
    pub hardware: component_metrics::HardwareSnapshot,
    pub disk: Option<Disk>,
    pub battery: Option<Battery>,
    pub fans: Option<smc::Fans>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Battery {
    pub percent: f64,
    pub health: Option<f64>,
    pub cycles: Option<u64>,
    pub charging: Option<bool>,
    pub plugged_in: Option<bool>,
}

#[derive(Clone, Copy)]
struct SlowReadings {
    at: Instant,
    temperatures: [Option<f64>; 2],
    disk: Option<Disk>,
    fans: Option<smc::Fans>,
}

#[derive(Clone, Copy, Serialize)]
pub struct Disk {
    pub available: u64,
    pub total: u64,
}

fn record(history: &mut VecDeque<f64>, value: Option<f64>) -> Vec<f64> {
    if let Some(value) = value {
        if history.len() == CHART_SAMPLES {
            history.pop_front();
        }
        history.push_back(value);
    }
    history.iter().copied().collect()
}

impl Dashboard {
    pub fn sample(&mut self, session: u32) -> Snapshot {
        let now = Instant::now();
        if self.session != session {
            *self = Self {
                session,
                ..Self::default()
            };
        } else if self
            .last
            .is_some_and(|last| now.duration_since(last) > MAX_GAP)
        {
            self.ticks = None;
            self.network = None;
        }
        self.last = Some(now);
        let ticks = monitor::cpu_ticks();
        let cpu = self
            .ticks
            .zip(ticks)
            .and_then(|(before, after)| monitor::cpu_percent(before, after));
        self.ticks = ticks;
        let network = traffic::snapshot();
        let rate = self
            .network
            .as_ref()
            .zip(network.as_ref())
            .and_then(|(before, after)| traffic::rate(before, after, MAX_GAP));
        self.network = network;
        let cpu_history = record(&mut self.cpu_history, cpu);
        let system = self
            .sampler
            .sample_with_processes(u64::from(session), (cpu, cpu_history, rate));
        let slow = match self.slow {
            Some(readings) if now.duration_since(readings.at) < SLOW_SAMPLE_INTERVAL => readings,
            _ => {
                let readings = SlowReadings {
                    at: now,
                    temperatures: component_metrics::temperatures(),
                    disk: disk(c"/System/Volumes/Data").or_else(|| disk(c"/")),
                    fans: smc::fans(),
                };
                self.slow = Some(readings);
                readings
            }
        };
        let hardware = self.sampler.hardware(slow.temperatures);
        if self
            .battery
            .is_none_or(|(last, _)| now.duration_since(last) >= Duration::from_secs(15))
        {
            self.battery = Some((now, battery_registry().as_deref().and_then(battery)));
        }
        Snapshot {
            system,
            thermal: objc2::rc::autoreleasepool(|_| {
                match NSProcessInfo::processInfo().thermalState() {
                    NSProcessInfoThermalState::Nominal => Some("Normal"),
                    NSProcessInfoThermalState::Fair => Some("Fair"),
                    NSProcessInfoThermalState::Serious => Some("Serious"),
                    NSProcessInfoThermalState::Critical => Some("Critical"),
                    _ => None,
                }
            }),
            gpu_history: record(&mut self.gpu_history, hardware.gpu),
            download_history: record(&mut self.download_history, rate.map(|rate| rate.download)),
            hardware,
            disk: slow.disk,
            battery: self.battery.and_then(|(_, battery)| battery),
            fans: slow.fans,
        }
    }
}

// shortcut: driver-specific IORegistry fields can disappear, use a calibrated sensor source if a model needs it.
fn battery_registry() -> Option<String> {
    let args = ["-r", "-c", "AppleSmartBattery", "-d", "1", "-w", "0"].map(str::to_owned);
    let result = run_command(
        "/usr/sbin/ioreg",
        &args,
        &AtomicBool::new(false),
        Duration::from_millis(700),
    )
    .ok()?;
    (result.success && result.stdout_valid_utf8).then_some(result.stdout)
}

fn battery(text: &str) -> Option<Battery> {
    let read = |key: &str| {
        text.lines().find_map(|line| {
            let (name, value) = line.trim().split_once('=')?;
            (name.trim().trim_matches('"') == key).then_some(value.trim())
        })
    };
    let number = |key| read(key)?.parse::<u64>().ok();
    let flag = |key| match read(key) {
        Some("Yes") => Some(true),
        Some("No") => Some(false),
        _ => None,
    };
    let current = number("CurrentCapacity")?;
    let max = number("MaxCapacity")?;
    let health = number("AppleRawMaxCapacity")
        .zip(number("DesignCapacity"))
        .filter(|(full, design)| *full > 0 && *design > 0)
        .map(|(full, design)| full as f64 / design as f64 * 100.)
        .filter(|percent| *percent <= 120.);
    (max > 0 && current <= max && flag("BatteryInstalled") != Some(false)).then_some(Battery {
        percent: current as f64 / max as f64 * 100.,
        health,
        cycles: number("CycleCount"),
        charging: flag("IsCharging"),
        plugged_in: flag("ExternalConnected"),
    })
}

fn disk(path: &CStr) -> Option<Disk> {
    let mut info = MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: statfs fills the writable Darwin statfs buffer on success; path is NUL-terminated.
    let info = unsafe {
        (libc::statfs(path.as_ptr(), info.as_mut_ptr()) == 0).then(|| info.assume_init())?
    };
    let block_size = u64::from(info.f_bsize);
    let total = info.f_blocks.checked_mul(block_size)?;
    let available = info.f_bavail.checked_mul(block_size)?;
    (total > 0 && available <= total).then_some(Disk { available, total })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hardware_readings_and_rejects_invalid_values() {
        let sample =
            battery("\"CurrentCapacity\" = 45\n\"MaxCapacity\" = 60\n\"IsCharging\" = Yes")
                .unwrap();
        assert_eq!(sample.percent, 75.);
        assert_eq!(sample.charging, Some(true));
        assert!(battery("\"CurrentCapacity\" = 45\n\"MaxCapacity\" = 0").is_none());
    }

    #[test]
    fn dashboard_reads_native_metrics_and_resets_deltas_on_open() {
        let mut dashboard = Dashboard::default();
        let first = serde_json::to_value(dashboard.sample(1)).unwrap();
        assert!(
            first["system"]["chip"]
                .as_str()
                .is_some_and(|chip| !chip.is_empty())
        );
        assert!(
            first["system"]["ramTotal"]
                .as_u64()
                .is_some_and(|total| total > 0)
        );
        assert!(
            first["disk"]["total"]
                .as_u64()
                .is_some_and(|total| total > 0)
        );
        assert_eq!(first["system"]["processRatesPending"], true);
        let initial = first["system"]["processes"].as_array().unwrap();
        assert!(!initial.is_empty());
        assert!(
            initial
                .iter()
                .all(|row| row["cpu"].is_null() && row["energyImpact"].is_null())
        );
        let own_pid = std::process::id();
        assert!(
            initial
                .iter()
                .any(|row| row["pid"] == own_pid && row["memoryBytes"].is_u64())
        );
        assert!(first["cpuWatts"].is_null() && first["gpuWatts"].is_null());
        std::thread::sleep(Duration::from_millis(250));
        let cached_at = dashboard.slow.unwrap().at;
        dashboard.slow.as_mut().unwrap().temperatures = [Some(12.), Some(13.)];
        let next = serde_json::to_value(dashboard.sample(1)).unwrap();
        assert_eq!(dashboard.slow.unwrap().at, cached_at);
        assert_eq!(next["cpuCelsius"], 12.);
        assert_eq!(next["gpuCelsius"], 13.);
        assert!(
            next["system"]["cpu"]
                .as_f64()
                .is_some_and(|cpu| (0. ..=100.).contains(&cpu))
        );
        assert!(next["system"]["processRatesPending"].is_null());
        let processes = next["system"]["processes"].as_array().unwrap();
        assert!(!processes.is_empty());
        assert!(processes.iter().all(|row| row["identity"].is_string()));
        assert!(processes.iter().any(|row| row["pid"] == own_pid
            && row["cpu"].is_number()
            && row["energyImpact"].is_number()));
        // When WindowServer is present on this host, it must survive inventory filtering.
        if let Some(pid) = monitor::process_pids()
            .into_iter()
            .flatten()
            .find(|&pid| monitor::short_process_name(pid).as_deref() == Some("WindowServer"))
        {
            assert!(processes.iter().any(|row| row["pid"] == pid
                && row["name"] == "WindowServer"
                && row["canSignal"] == false));
        }
        for row in processes.iter().filter(|row| {
            row["identity"]
                .as_str()
                .is_some_and(|identity| identity.contains(":version:"))
        }) {
            assert_eq!(row["canSignal"], false);
            assert!(row["cpu"].is_null() && row["memoryBytes"].is_null() && row["power"].is_null());
        }
        dashboard.last = Some(Instant::now() - MAX_GAP - Duration::from_secs(1));
        let expired = Instant::now() - SLOW_SAMPLE_INTERVAL;
        dashboard.slow.as_mut().unwrap().at = expired;
        let resumed = serde_json::to_value(dashboard.sample(1)).unwrap();
        let refreshed_at = dashboard.slow.unwrap().at;
        assert!(refreshed_at > expired);
        assert!(resumed["system"]["cpu"].is_null());
        assert_eq!(
            resumed["system"]["cpuHistory"],
            next["system"]["cpuHistory"]
        );
        let reopened = serde_json::to_value(dashboard.sample(2)).unwrap();
        assert!(dashboard.slow.unwrap().at > refreshed_at);
        assert!(reopened["system"]["cpu"].is_null());
        assert!(reopened["cpuWatts"].is_null() && reopened["gpuWatts"].is_null());
        assert!(
            reopened["system"]["processes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["pid"] == own_pid && row["cpu"].is_null())
        );
    }
}
