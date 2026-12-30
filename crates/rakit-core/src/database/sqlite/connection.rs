use super::{DEADLINE, UNREADABLE};
use rusqlite::{Connection, OpenFlags, limits::Limit};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const MAX_VALUE_BYTES: i32 = 8 * 1024 * 1024;

pub(super) fn open(path: &Path, flags: OpenFlags) -> Result<Connection, &'static str> {
    if !path.metadata().is_ok_and(|entry| entry.is_file()) {
        return Err("SQLite file is unavailable. Locate it again.");
    }
    let connection = Connection::open_with_flags(path, flags).map_err(|_| UNREADABLE)?;
    connection
        .busy_timeout(Duration::from_secs(2))
        .and_then(|()| connection.pragma_update(None, "trusted_schema", false))
        .and_then(|()| {
            connection
                .set_limit(Limit::SQLITE_LIMIT_LENGTH, MAX_VALUE_BYTES)
                .map(drop)
        })
        .map_err(|_| UNREADABLE)?;
    Ok(connection)
}

pub(super) fn read_only(path: &Path) -> Result<Connection, &'static str> {
    let mut connection = open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let end = Instant::now() + DEADLINE;
    connection
        .progress_handler(1000, Some(move || Instant::now() >= end))
        .map_err(|_| UNREADABLE)?;
    Ok(connection)
}

pub(super) fn same_file(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let identity = |path: &Path| path.metadata().ok().map(|m| (m.dev(), m.ino()));
    a == b || identity(a).is_some_and(|a| Some(a) == identity(b))
}
