// Enumerate only PIDs, then kill members of this PTY's POSIX session, including
// foreground/background job groups. Never signal the application's own session.
// shortcut: deliberately detached sessions escape cleanup, add explicit task supervision if needed.
#[cfg(target_os = "macos")]
#[link(name = "proc")]
unsafe extern "C" {
    fn proc_listallpids(buffer: *mut libc::c_void, buffersize: libc::c_int) -> libc::c_int;
}

pub fn kill_session(sid: u32) -> Result<(), String> {
    let sid = sid as libc::pid_t;
    if sid <= 1 || sid == unsafe { libc::getsid(0) } {
        return Err("Unsafe process session identity.".into());
    }
    #[cfg(target_os = "linux")]
    let pids = rakit_core::linux::pids().map_err(|_| "Unable to inspect session processes.")?;
    #[cfg(target_os = "macos")]
    let pids = {
        let count = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
        if count <= 0 {
            return Err("Unable to inspect session processes.".into());
        }
        let mut pids = vec![0 as libc::pid_t; count as usize + 1024];
        let count = unsafe {
            proc_listallpids(
                pids.as_mut_ptr().cast(),
                std::mem::size_of_val(pids.as_slice()) as i32,
            )
        };
        if count <= 0 || count as usize >= pids.len() {
            return Err("The session process list is incomplete.".into());
        }
        pids.into_iter().take(count as usize)
    };
    let mut failed = false;
    for pid in pids {
        if pid > 1 && pid != sid && unsafe { libc::getsid(pid) } == sid {
            let result = unsafe { libc::kill(pid, libc::SIGKILL) };
            failed |=
                result != 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH);
        }
    }
    if unsafe { libc::getsid(sid) } == sid {
        let result = unsafe { libc::kill(sid, libc::SIGKILL) };
        failed |=
            result != 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH);
    }
    if failed {
        Err("Failed to stop some session processes.".into())
    } else {
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct ChildState {
    pub(super) reaped: bool,
    cleaned: bool,
}

impl ChildState {
    fn cleanup(&mut self, pid: u32) -> Result<(), String> {
        if self.cleaned || self.reaped {
            return Ok(());
        }
        let sid = pid as libc::pid_t;
        if sid <= 1 || sid == unsafe { libc::getsid(0) } {
            return Err("Unsafe process session identity.".into());
        }
        // SAFETY: The worker owns the child and has not reaped its PID.
        let killed = unsafe { libc::kill(sid, libc::SIGKILL) };
        if killed != 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
            return Err("Failed to stop the terminal shell.".into());
        }
        self.sweep(|| kill_session(pid))
    }

    fn sweep(&mut self, mut scan: impl FnMut() -> Result<(), String>) -> Result<(), String> {
        // A second sweep catches forks made by descendants during the first PID snapshot.
        let mut successful = 0;
        let mut last_error = None;
        for _ in 0..3 {
            match scan() {
                Ok(()) => {
                    successful += 1;
                    if successful == 2 {
                        self.cleaned = true;
                        return Ok(());
                    }
                }
                Err(error) => last_error = Some(error),
            }
        }
        Err(last_error.unwrap_or_else(|| "Unable to clean up terminal descendants.".into()))
    }
}

/// Owns a PTY child and cleans its POSIX session before releasing the child's PID.
pub struct ChildGuard(Box<dyn portable_pty::Child + Send + Sync>, u32, ChildState);

impl ChildGuard {
    pub fn new(child: Box<dyn portable_pty::Child + Send + Sync>, pid: u32) -> Self {
        Self(child, pid, ChildState::default())
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        if self.2.reaped {
            return Ok(());
        }
        let cleanup = self.2.cleanup(self.1);
        let _ = self.0.kill();
        let waited = self
            .0
            .wait()
            .map_err(|_| "Failed to reap the terminal shell.".to_owned());
        self.2.reaped = waited.is_ok();
        cleanup.and(waited.map(|_| ()))
    }

    pub fn exited(&self) -> Result<bool, String> {
        // Observe the exit without releasing the PID for reuse before descendant cleanup.
        // SAFETY: waitid writes to a valid siginfo_t. The worker still owns the child's PID.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        loop {
            let result = unsafe {
                libc::waitid(
                    libc::P_PID,
                    self.1,
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                )
            };
            if result == 0 {
                break;
            }
            if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
                return Err("Failed to inspect the shell.".into());
            }
        }
        #[cfg(target_os = "linux")]
        let pid = unsafe { info.si_pid() };
        #[cfg(target_os = "macos")]
        let pid = info.si_pid;
        Ok(pid != 0)
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[cfg(test)]
#[test]
fn descendant_cleanup_retries_without_marking_the_child_reaped() {
    let mut state = ChildState::default();
    assert!(
        state
            .sweep(|| Err("incomplete PID snapshot".into()))
            .is_err()
    );
    assert!(!state.cleaned && !state.reaped);
    let mut scans = 0;
    state
        .sweep(|| {
            scans += 1;
            if scans == 1 {
                Err("incomplete PID snapshot".into())
            } else {
                Ok(())
            }
        })
        .unwrap();
    assert_eq!(scans, 3);
    assert!(state.cleaned && !state.reaped);
}
