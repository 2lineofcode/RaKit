use serde::Deserialize;
use std::{ffi::c_int, mem::MaybeUninit, sync::OnceLock};

const PID_UNIQUE_IDENTIFIER: c_int = 17;
const BSD_INFO_WITH_PID_VERSION: c_int = 18;
const UNAVAILABLE: &str = "This process cannot be stopped by RaKit.";
const STALE: &str = "The selected process is no longer running.";

#[repr(C)]
pub(super) struct ProcessInfo {
    pub(super) bsd: libc::proc_bsdinfo,
    unique: ProcessUniqueIdentifier,
}

#[repr(C)]
struct ProcessUniqueIdentifier {
    executable_uuid: [u8; 16],
    unique_ids: [u64; 2],
    pid_version: u32,
    reserved: [u32; 5],
}

pub(super) fn read_process_version(pid: i32) -> Option<u32> {
    let mut value = MaybeUninit::<ProcessUniqueIdentifier>::uninit();
    let size = std::mem::size_of::<ProcessUniqueIdentifier>() as c_int;
    // SAFETY: Flavor 17 fills the standalone 56-byte unique-ID record. Read only
    // after a complete result. This version identifies a row and grants no signal access.
    let version = unsafe {
        (libc::proc_pidinfo(
            pid,
            PID_UNIQUE_IDENTIFIER,
            0,
            value.as_mut_ptr().cast(),
            size,
        ) == size)
            .then(|| value.assume_init().pid_version)?
    };
    (version != 0).then_some(version)
}

type SignalByToken = unsafe extern "C" fn(*mut [u32; 8], c_int) -> c_int;

fn signal_by_token() -> Option<SignalByToken> {
    static SIGNAL: OnceLock<Option<SignalByToken>> = OnceLock::new();
    *SIGNAL.get_or_init(|| {
        // SAFETY: The symbol is from Darwin libSystem and uses the audit_token_t C ABI.
        unsafe {
            let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"proc_signal_with_audittoken".as_ptr());
            (!symbol.is_null())
                .then(|| std::mem::transmute::<*mut libc::c_void, SignalByToken>(symbol))
        }
    })
}

pub(super) fn detailed_process_info(pid: i32) -> Option<ProcessInfo> {
    let mut value = MaybeUninit::<ProcessInfo>::uninit();
    let size = std::mem::size_of::<ProcessInfo>() as c_int;
    // SAFETY: Flavor 18 fills proc_bsdinfo followed by the 56-byte unique-ID record.
    // The buffer is writable for size bytes and is read only on a complete result.
    unsafe {
        (libc::proc_pidinfo(
            pid,
            BSD_INFO_WITH_PID_VERSION,
            0,
            value.as_mut_ptr().cast(),
            size,
        ) == size)
            .then(|| value.assume_init())
    }
}

impl ProcessInfo {
    fn target_version(&self, pid: i32) -> Option<u32> {
        // SAFETY: These accessors read the credentials and PID of the current process.
        let (uid, effective_uid, own_pid) =
            unsafe { (libc::getuid(), libc::geteuid(), libc::getpid()) };
        (pid > 1
            && pid != own_pid
            && uid != 0
            && uid == effective_uid
            && self.bsd.pbi_uid == uid
            && self.bsd.pbi_ruid == uid
            && self.unique.pid_version != 0)
            .then_some(self.unique.pid_version)
    }

    pub(super) fn can_signal(&self, pid: i32) -> bool {
        signal_by_token().is_some() && self.target_version(pid).is_some()
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Terminate,
    ForceQuit,
}

fn signal(pid: i32, start: u64, action: Action) -> Result<(), String> {
    let send = signal_by_token().ok_or(UNAVAILABLE)?;
    let version = detailed_process_info(pid)
        .and_then(|info| info.target_version(pid))
        .ok_or(UNAVAILABLE)?;
    if super::monitor::process_start(pid) != Some(start) {
        return Err(STALE.into());
    }
    let mut token = [0u32; 8];
    token[5] = pid as u32;
    token[7] = version;
    let signal = match action {
        Action::Terminate => libc::SIGTERM,
        Action::ForceQuit => libc::SIGKILL,
    };
    // SAFETY: The kernel selects the process by PID AND version and checks this caller's
    // permissions. Only the selected signal and the valid audit token buffer are passed.
    match unsafe { send(&mut token, signal) } {
        0 => Ok(()),
        libc::ESRCH => Err(STALE.into()),
        libc::EPERM | libc::EACCES => Err(UNAVAILABLE.into()),
        _ => Err("Unable to stop the selected process.".into()),
    }
}

pub fn stop_process(identity: &str, action: Action) -> Result<(), String> {
    let (pid, start) = identity
        .split_once(':')
        .filter(|_| {
            identity.len() <= 32
                && identity
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b':')
        })
        .and_then(|(pid, start)| Some((pid.parse::<i32>().ok()?, start.parse::<u64>().ok()?)))
        .filter(|&(pid, start)| pid > 1 && start > 0)
        .ok_or("Invalid process identity.")?;
    signal(pid, start, action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn refuses_self_and_stale_identity_then_signals_only_disposable_children() {
        let own = std::process::id() as i32;
        assert!(!detailed_process_info(own).unwrap().can_signal(own));
        // SAFETY: getuid returns the current process's real UID.
        if unsafe { libc::getuid() } == 0 || signal_by_token().is_none() {
            return;
        }
        for (action, expected) in [
            (Action::Terminate, libc::SIGTERM),
            (Action::ForceQuit, libc::SIGKILL),
        ] {
            let mut child = std::process::Command::new("/bin/sleep")
                .arg("3")
                .spawn()
                .unwrap();
            let pid = child.id() as i32;
            let start = super::super::monitor::process_start(pid).unwrap();
            assert!(detailed_process_info(pid).unwrap().can_signal(pid));
            assert_eq!(
                signal(pid, start.wrapping_add(1), action),
                Err(STALE.into())
            );
            assert!(child.try_wait().unwrap().is_none());
            signal(pid, start, action).unwrap();
            assert_eq!(child.wait().unwrap().signal(), Some(expected));
        }
    }
}
