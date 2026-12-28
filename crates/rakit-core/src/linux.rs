//! Linux process identities use clock ticks since boot, independent of wall time.
use std::{fs, io};

pub fn pids() -> io::Result<impl Iterator<Item = i32>> {
    Ok(fs::read_dir("/proc")?.filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok()))
}

pub struct Process {
    pub parent: i32,
    pub state: u8,
    pub start: u64,
    pub name: String,
    pub ticks: u64,
    pub rss_pages: u64,
    pub threads: u32,
}

pub fn process(pid: i32) -> Option<Process> {
    let bytes = fs::read(format!("/proc/{pid}/stat")).ok()?;
    let stat = String::from_utf8_lossy(&bytes);
    // comm may contain spaces, parentheses and newlines.
    let (prefix, rest) = stat.rsplit_once(") ")?;
    let mut fields = rest.split_ascii_whitespace();
    let state = *fields.next()?.as_bytes().first()?;
    if matches!(state, b'Z' | b'X') {
        return None;
    }
    let parent = fields.next()?.parse().ok()?;
    let user: u64 = fields.nth(9)?.parse().ok()?;
    let kernel = fields.next()?.parse().ok()?;
    Some(Process {
        parent,
        state,
        name: prefix
            .split_once('(')?
            .1
            .chars()
            .filter(|c| !c.is_control())
            .collect(),
        ticks: user.checked_add(kernel)?,
        threads: fields.nth(4)?.parse().ok()?,
        start: fields.nth(1)?.parse().ok()?,
        rss_pages: fields.nth(1)?.parse().ok()?,
    })
}

#[test]
fn current_process_has_stable_identity() {
    let pid = std::process::id() as i32;
    let current = process(pid).unwrap();
    assert_eq!(current.parent, unsafe { libc::getppid() });
    assert_eq!(current.start, process(pid).unwrap().start);
    assert!(pids().unwrap().any(|id| id == pid));
}
