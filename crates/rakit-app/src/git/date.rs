//! Commit times in the local time zone, worded as RaKit's en-US locale does.

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

fn local(timestamp: i64) -> libc::tm {
    let time = timestamp as libc::time_t;
    // SAFETY: both pointers are valid for the call, and `tm` is plain data.
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r(&time, &mut parts);
        parts
    }
}

fn month(parts: &libc::tm) -> &'static str {
    MONTHS[(parts.tm_mon as usize).min(11)]
}

/// "December 2026", the history's section heading.
pub fn heading(timestamp: i64) -> String {
    let parts = local(timestamp);
    format!("{} {}", month(&parts), parts.tm_year + 1900)
}

/// "12/24/26".
pub fn short(timestamp: i64) -> String {
    let parts = local(timestamp);
    format!(
        "{}/{}/{:02}",
        parts.tm_mon + 1,
        parts.tm_mday,
        (parts.tm_year + 1900) % 100
    )
}

/// "Dec 24, 2026, 4:05 PM".
pub fn long(timestamp: i64) -> String {
    let parts = local(timestamp);
    let hour = (parts.tm_hour + 11) % 12 + 1;
    let half = if parts.tm_hour < 12 { "AM" } else { "PM" };
    format!(
        "{} {}, {}, {hour}:{:02} {half}",
        &month(&parts)[..3],
        parts.tm_mday,
        parts.tm_year + 1900,
        parts.tm_min
    )
}
