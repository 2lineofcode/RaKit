pub(super) fn timestamp(ms: Option<i64>) -> String {
    let Some(ms) = ms else {
        return "—".into();
    };
    let seconds = ms.div_euclid(1000);
    let mut text = [0u8; 32];
    // Both buffers live across the calls and the format is NUL terminated.
    let len = unsafe {
        let mut local = std::mem::zeroed();
        if libc::localtime_r(&seconds, &mut local).is_null() {
            return "—".into();
        }
        libc::strftime(
            text.as_mut_ptr().cast(),
            text.len(),
            c"%Y-%m-%d %H:%M:%S".as_ptr(),
            &local,
        )
    };
    if len == 0 {
        return "—".into();
    }
    String::from_utf8_lossy(&text[..len]).into_owned()
}
