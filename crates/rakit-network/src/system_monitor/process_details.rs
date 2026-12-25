use super::run_command;
use super::{monitor, process_actions::read_process_version};
use crate::local_ports;
use serde::Serialize;
use std::{
    mem::{MaybeUninit, size_of},
    path::Path,
    sync::atomic::AtomicBool,
    time::Duration,
};

const STALE: &str = "The selected process is no longer running.";
const REVEAL_FAILED: &str = "Unable to show the executable in Finder.";

enum Lifetime {
    Started(u64),
    Version(u32),
}

struct Identity {
    pid: i32,
    lifetime: Lifetime,
}

impl Identity {
    fn parse(value: &str) -> Option<Self> {
        if value.len() > 32 {
            return None;
        }
        let positive =
            |digits: &str| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
        let (pid, lifetime) = value.split_once(':')?;
        if !positive(pid) {
            return None;
        }
        let pid = pid.parse().ok().filter(|&pid| pid > 0)?;
        let lifetime = if let Some(version) = lifetime.strip_prefix("version:") {
            if !positive(version) {
                return None;
            }
            Lifetime::Version(version.parse().ok().filter(|&version| version > 0)?)
        } else {
            if !positive(lifetime) {
                return None;
            }
            Lifetime::Started(lifetime.parse().ok().filter(|&start| start > 0)?)
        };
        Some(Self { pid, lifetime })
    }

    fn check(&self) -> Result<(), String> {
        let matches = match self.lifetime {
            Lifetime::Started(start) => monitor::process_start(self.pid) == Some(start),
            Lifetime::Version(version) => read_process_version(self.pid) == Some(version),
        };
        matches.then_some(()).ok_or_else(|| STALE.into())
    }

    fn executable(&self) -> Option<String> {
        let mut buffer = [0; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        monitor::process_path(self.pid, &mut buffer)
            .filter(|path| path.is_absolute())?
            .to_str()
            .map(str::to_owned)
    }

    fn details(&self) -> Result<Details, String> {
        self.check()?;
        // SAFETY: Each flavor uses the corresponding fixed-size Darwin record.
        let (info, directory) = unsafe {
            (
                pid_info::<libc::proc_taskallinfo>(self.pid, libc::PROC_PIDTASKALLINFO),
                pid_info::<libc::proc_vnodepathinfo>(self.pid, libc::PROC_PIDVNODEPATHINFO),
            )
        };
        let short = monitor::short_process_info(self.pid);
        let parent_pid = short
            .map(|value| value.pbsi_ppid as i32)
            .filter(|&pid| pid > 0);
        let io = disk_io(self.pid);
        let details = Details {
            parent_pid,
            parent_name: parent_pid.and_then(monitor::short_process_name),
            uid: short.map(|value| value.pbsi_uid),
            executable: self.executable(),
            threads: info
                .as_ref()
                .and_then(|info| u32::try_from(info.ptinfo.pti_threadnum).ok()),
            open_files: info
                .as_ref()
                .and_then(|info| open_files(self.pid, info.pbsd.pbi_nfiles)),
            started_at: info
                .as_ref()
                .map(|info| info.pbsd.pbi_start_tvsec)
                .filter(|&seconds| seconds > 0),
            working_directory: directory.and_then(|info| {
                let bytes: Vec<_> = info
                    .pvi_cdir
                    .vip_path
                    .iter()
                    .flatten()
                    .take_while(|&&byte| byte != 0)
                    .map(|&byte| byte as u8)
                    .collect();
                String::from_utf8(bytes)
                    .ok()
                    .filter(|path| Path::new(path).is_absolute())
            }),
            listening_ports: local_ports::listening_for(self.pid)
                .ok()
                .filter(|ports| !ports.is_empty() || info.is_some()),
            disk_read: io.map(|(read, _)| read),
            disk_written: io.map(|(_, written)| written),
        };
        self.check()?;
        Ok(details)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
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

// SAFETY: T must be the exact C record written by the requested flavor.
unsafe fn pid_info<T>(pid: i32, flavor: i32) -> Option<T> {
    let mut info = MaybeUninit::<T>::uninit();
    let size = size_of::<T>() as i32;
    unsafe {
        (libc::proc_pidinfo(pid, flavor, 0, info.as_mut_ptr().cast(), size) == size)
            .then(|| info.assume_init())
    }
}

fn open_files(pid: i32, allocated: u32) -> Option<u32> {
    // shortcut: cap the descriptor buffer at 16,384 entries; page the list if macOS adds a paginated API.
    let count = (allocated as usize).saturating_add(20).min(16_384);
    let mut entries = vec![MaybeUninit::<libc::proc_fdinfo>::uninit(); count];
    let entry_size = size_of::<libc::proc_fdinfo>() as i32;
    let capacity = count as i32 * entry_size;
    // SAFETY: The buffer fits capacity bytes. Only the returned length is used.
    let bytes = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDLISTFDS,
            0,
            entries.as_mut_ptr().cast(),
            capacity,
        )
    };
    (bytes > 0 && bytes < capacity && bytes % entry_size == 0)
        .then_some((bytes / entry_size) as u32)
}

fn disk_io(pid: i32) -> Option<(u64, u64)> {
    let mut usage = MaybeUninit::<libc::rusage_info_v4>::uninit();
    // SAFETY: RUSAGE_INFO_V4 writes exactly rusage_info_v4 on success.
    let usage = unsafe {
        (libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, usage.as_mut_ptr().cast()) == 0)
            .then(|| usage.assume_init())?
    };
    Some((usage.ri_diskio_bytesread, usage.ri_diskio_byteswritten))
}

pub fn process_details(identity: &str) -> Result<Details, String> {
    Identity::parse(identity)
        .ok_or("Invalid process identity.")?
        .details()
}

pub fn reveal_process(identity: &str) -> Result<(), String> {
    let target = Identity::parse(identity).ok_or("Invalid process identity.")?;
    target.check()?;
    let path = target
        .executable()
        .filter(|path| Path::new(path).is_file())
        .ok_or(REVEAL_FAILED)?;
    target.check()?;
    let result = run_command(
        "/usr/bin/open",
        &["-R".into(), path],
        &AtomicBool::new(false),
        Duration::from_secs(2),
    )
    .map_err(|_| REVEAL_FAILED)?;
    result
        .success
        .then_some(())
        .ok_or_else(|| REVEAL_FAILED.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_details_validate_both_identity_formats_and_read_current_process() {
        for invalid in [
            "0:1",
            "-2:1",
            "2:+1",
            "2:version:0",
            "2:version:version:1",
            "2:3:4",
        ] {
            assert!(Identity::parse(invalid).is_none(), "{invalid}");
        }
        let pid = std::process::id() as i32;
        let version = read_process_version(pid).unwrap();
        let current = Identity::parse(&format!("{pid}:version:{version}")).unwrap();
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let details = current.details().unwrap();
        assert!(
            details
                .listening_ports
                .as_ref()
                .is_some_and(|ports| ports.iter().any(|endpoint| endpoint == &address))
        );
        assert!(details.executable.is_some());
        assert!(details.working_directory.is_some());
        assert!(details.threads.is_some_and(|threads| threads > 0));
        assert!(details.open_files.is_some_and(|count| count > 0));
        assert!(details.disk_read.is_some() && details.disk_written.is_some());
        let start = monitor::process_start(pid).unwrap();
        assert!(
            Identity::parse(&format!("{pid}:{start}"))
                .unwrap()
                .details()
                .is_ok()
        );
        let stale = Identity::parse(&format!("{pid}:version:{}", version + 1)).unwrap();
        assert!(matches!(stale.details(), Err(error) if error == STALE));
    }
}
