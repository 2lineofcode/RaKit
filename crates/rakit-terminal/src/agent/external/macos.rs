use super::{Process, Source};
use objc2::rc::autoreleasepool;
use objc2_app_kit::{
    NSApplicationActivationOptions, NSApplicationActivationPolicy, NSRunningApplication,
};
use std::mem::{MaybeUninit, size_of};

unsafe fn info<T>(pid: i32, flavor: i32) -> Option<T> {
    let mut value = MaybeUninit::<T>::uninit();
    let size = size_of::<T>() as i32;
    // SAFETY: Each caller supplies the fixed-size record matching the requested flavor.
    unsafe {
        (libc::proc_pidinfo(pid, flavor, 0, value.as_mut_ptr().cast(), size) == size)
            .then(|| value.assume_init())
    }
}

impl Process {
    pub(in crate::agent::external) fn read(pid: i32) -> Option<Self> {
        if pid <= 1 {
            return None;
        }
        let p = unsafe { info::<libc::proc_bsdinfo>(pid, libc::PROC_PIDTBSDINFO)? };
        if p.pbi_status == 5 || p.pbi_uid != unsafe { libc::geteuid() } {
            return None;
        }
        let name: &[libc::c_char] = if p.pbi_name[0] == 0 {
            &p.pbi_comm
        } else {
            &p.pbi_name
        };
        let bytes: Vec<_> = name
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| b as u8)
            .collect();
        Some(Self {
            pid,
            parent: p.pbi_ppid as i32,
            started: p.pbi_start_tvsec * 1_000_000 + p.pbi_start_tvusec,
            name: String::from_utf8(bytes).ok()?,
        })
    }

    pub(super) fn app_name(&self) -> Option<String> {
        autoreleasepool(|_| {
            let app = NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)?;
            if app.activationPolicy() != NSApplicationActivationPolicy::Regular {
                return None;
            }
            let name = app.localizedName()?.to_string();
            (!name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control))
                .then_some(name)
        })
    }
}

pub(super) fn cwd(pid: i32) -> Option<String> {
    let paths = unsafe { info::<libc::proc_vnodepathinfo>(pid, libc::PROC_PIDVNODEPATHINFO)? };
    let bytes = paths
        .pvi_cdir
        .vip_path
        .iter()
        .flatten()
        .take_while(|&&b| b != 0)
        .map(|&b| b as u8)
        .collect();
    String::from_utf8(bytes).ok()
}

pub(super) fn script(pid: i32) -> Option<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut bytes = zeroize::Zeroizing::new(vec![0u8; 256 * 1024]);
    let mut size = bytes.len();
    // SAFETY: sysctl receives the actual byte capacity, and only the returned prefix is read.
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            bytes.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    let data = bytes.get(..size)?;
    let argc = i32::from_ne_bytes(data.get(..4)?.try_into().ok()?);
    if argc < 2 {
        return None;
    }
    let data = &data[4..];
    let padding = &data[data.iter().position(|&b| b == 0)?..];
    let argv = &padding[padding.iter().position(|&b| b != 0)?..];
    let end = argv
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == 0)
        .nth(argc as usize - 1)?
        .0;
    super::script_path(&argv[..end])
}

pub(super) fn can_activate() -> bool {
    true
}

impl Source {
    pub(in crate::agent::external) fn activate(self) -> bool {
        autoreleasepool(|_| {
            let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)
            else {
                return false;
            };
            Process::read(self.pid).is_some_and(|p| p.started == self.started)
                && app.activateWithOptions(NSApplicationActivationOptions::empty())
        })
    }
}
