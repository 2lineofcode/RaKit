use super::{Battery, Fans, HardwareSnapshot, Snapshot};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn paths(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .take(256)
        .map(|e| e.path())
}
fn text(path: &Path) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_owned())
}
fn number(path: &Path) -> Option<u64> {
    text(path)?.parse().ok()
}

fn battery(dir: &Path) -> Option<Battery> {
    let n = |key: &str| number(&dir.join(key));
    let status = text(&dir.join("status"));
    let health = ["energy", "charge"].into_iter().find_map(|kind| {
        let full = n(&format!("{kind}_full"))?;
        let design = n(&format!("{kind}_full_design"))?;
        (design > 0).then(|| 100. * full as f64 / design as f64)
    });
    Some(Battery {
        percent: n("capacity").filter(|v| *v <= 100)? as f64,
        health,
        cycles: n("cycle_count"),
        charging: match status.as_deref() {
            Some("Charging") => Some(true),
            Some("Full" | "Discharging" | "Not charging") => Some(false),
            _ => None,
        },
        plugged_in: None,
    })
}
pub(super) fn sample(root: &Path, out: &mut Snapshot) {
    let mut online = None;
    for dir in paths(&root.join("power_supply")) {
        if text(&dir.join("type")).as_deref() == Some("Battery") {
            if out.battery.is_none() {
                out.battery = battery(&dir);
            }
        } else if let Some(v) = number(&dir.join("online")) {
            online = Some(online.unwrap_or(false) || v == 1);
        }
    }
    if let Some(b) = &mut out.battery {
        b.plugged_in = online;
    }
    for dir in paths(&root.join("drm")) {
        if let Some(load) = number(&dir.join("device/gpu_busy_percent")).filter(|v| *v <= 100) {
            out.hardware.gpu = Some(load as f64);
            break;
        }
    }
    let mut fans = Fans {
        count: 0,
        rpm: None,
    };
    for dir in paths(&root.join("hwmon")) {
        let name = text(&dir.join("name")).unwrap_or_default();
        let gpu = matches!(
            name.as_str(),
            "amdgpu" | "nouveau" | "i915" | "xe" | "nvidia"
        );
        let cpu = matches!(
            name.as_str(),
            "coretemp" | "k10temp" | "zenpower" | "cpu_thermal" | "x86_pkg_temp"
        );
        for path in paths(&dir) {
            let Some(key) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if key.starts_with("fan")
                && key.ends_with("_input")
                && let Some(rpm) = number(&path)
            {
                fans.count = fans.count.saturating_add(1);
                fans.rpm = Some(fans.rpm.unwrap_or(0.).max(rpm as f64));
            }
            if !cpu && !gpu {
                continue;
            }
            let hw = &mut out.hardware;
            if key.starts_with("temp")
                && key.ends_with("_input")
                && let Some(v) = number(&path).filter(|v| *v < 200000)
            {
                let temp = if cpu {
                    &mut hw.cpu_celsius
                } else {
                    &mut hw.gpu_celsius
                };
                *temp = Some(temp.unwrap_or(0.).max(v as f64 / 1000.));
                let base = key.trim_end_matches("_input");
                if let Some(crit) = number(&dir.join(format!("{base}_crit"))).filter(|c| *c > 0) {
                    if v >= crit {
                        out.thermal = Some("Critical");
                    } else {
                        out.thermal.get_or_insert("Normal");
                    }
                }
            }
            if key == "power1_average" || key == "power1_input" {
                let watts = if cpu {
                    &mut hw.cpu_watts
                } else {
                    &mut hw.gpu_watts
                };
                if let Some(v) = number(&path) {
                    *watts = Some(v as f64 / 1e6);
                }
            }
        }
    }
    if fans.count > 0 {
        out.fans = Some(fans);
    }
}

#[test]
fn reads_linux_units_and_missing_sensors() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = Snapshot::default();
    sample(tmp.path(), &mut s);
    assert!(s.battery.is_none() && s.hardware.gpu.is_none());
    for (file, value) in [
        ("power_supply/BAT0/type", "Battery"),
        ("power_supply/BAT0/capacity", "78"),
        ("hwmon/hwmon0/name", "coretemp"),
        ("hwmon/hwmon0/temp1_input", "45300"),
        ("hwmon/hwmon0/fan1_input", "900"),
        ("drm/card0/device/gpu_busy_percent", "23"),
    ] {
        let path = tmp.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value).unwrap();
    }
    sample(tmp.path(), &mut s);
    assert_eq!(s.hardware.cpu_celsius, Some(45.3));
    assert_eq!(s.hardware.gpu, Some(23.));
    assert_eq!(s.battery.unwrap().percent, 78.);
    assert_eq!(s.fans.unwrap().rpm, Some(900.));
}

pub(super) fn package_watts(
    root: &Path,
    previous: &mut std::collections::HashMap<PathBuf, u64>,
    dt: Option<f64>,
) -> Option<f64> {
    let old = std::mem::take(previous);
    for dir in paths(root) {
        if text(&dir.join("name")).is_some_and(|name| name.starts_with("package-"))
            && let Some(uj) = number(&dir.join("energy_uj"))
        {
            previous.insert(dir, uj);
        }
    }
    let seconds = dt?;
    if previous.is_empty() || previous.len() != old.len() {
        return None;
    }
    let delta = previous.iter().try_fold(0u64, |sum, (dir, v)| {
        sum.checked_add(v.checked_sub(*old.get(dir)?)?)
    })?;
    Some(delta as f64 / 1e6 / seconds)
}

#[test]
fn package_energy_requires_two_consistent_samples() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("cpu");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("name"), "package-0").unwrap();
    let mut state = Default::default();
    for (value, watts) in [("10", None), ("2000010", Some(1.)), ("1", None)] {
        fs::write(dir.join("energy_uj"), value).unwrap();
        assert_eq!(package_watts(tmp.path(), &mut state, Some(2.)), watts);
    }
}

// NVIDIA's proprietary driver may expose none of the DRM busy counters.
pub(super) fn nvidia(out: &mut HardwareSnapshot) {
    if out.gpu.is_some() || !Path::new("/usr/bin/nvidia-smi").is_file() {
        return;
    }
    let mut cmd = std::process::Command::new("/usr/bin/nvidia-smi");
    cmd.args([
        "--id=0",
        "--query-gpu=utilization.gpu,temperature.gpu,power.draw",
        "--format=csv,noheader,nounits",
    ]);
    if let Ok(result) = crate::process_wait::run_prepared(
        cmd,
        &std::sync::atomic::AtomicBool::new(false),
        std::time::Duration::from_secs(2),
    ) && result.success
    {
        parse_nvidia(&result.stdout, out);
    }
}

fn parse_nvidia(line: &str, out: &mut HardwareSnapshot) {
    let mut values = line.split(',').map(|s| {
        s.trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.)
    });
    let (Some(load), Some(temp), Some(watts), None) =
        (values.next(), values.next(), values.next(), values.next())
    else {
        return;
    };
    out.gpu = load.filter(|v| *v <= 100.);
    out.gpu_celsius = out.gpu_celsius.or(temp.filter(|v| *v < 200.));
    out.gpu_watts = out.gpu_watts.or(watts);
}
#[test]
fn nvidia_reports_independent_optional_fields() {
    let mut hw = HardwareSnapshot::default();
    parse_nvidia("2, 36, 31.30\n", &mut hw);
    assert_eq!(
        (hw.gpu, hw.gpu_celsius, hw.gpu_watts),
        (Some(2.), Some(36.), Some(31.3))
    );
    parse_nvidia("101, [N/A], NaN", &mut hw);
    assert_eq!(
        (hw.gpu, hw.gpu_celsius, hw.gpu_watts),
        (None, Some(36.), Some(31.3))
    );
}
