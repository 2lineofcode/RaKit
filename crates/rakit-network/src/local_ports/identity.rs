type Identity = (u64, u64);
fn process_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    if pid <= 0 {
        return None;
    }
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if read != size {
        return None;
    }
    let info = unsafe { info.assume_init() };
    if info.pbi_status == 5 || info.pbi_pid != pid as u32 {
        return None;
    }
    Some(info)
}
pub(crate) fn identity(pid: i32) -> Option<Identity> {
    process_info(pid).map(|info| (info.pbi_start_tvsec, info.pbi_start_tvusec))
}
pub(crate) fn verified_executable(pid: i32, started: (u64, u64)) -> Option<String> {
    if identity(pid)? != started {
        return None;
    }
    let mut buffer = vec![0u8; 4096];
    let length =
        unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if length <= 0 || identity(pid)? != started {
        return None;
    }
    let end = buffer.iter().position(|byte| *byte == 0)?;
    let path = std::str::from_utf8(&buffer[..end]).ok()?.to_owned();
    (path.starts_with('/') && !path.chars().any(char::is_control)).then_some(path)
}
