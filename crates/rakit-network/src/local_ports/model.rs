#[derive(Clone, Debug)]
pub struct Entry {
    pub signal_identity: Option<String>,
    pub pid: i32,
    pub process: String,
    pub executable: Option<String>,
    pub fd: String,
    pub protocol: String,
    pub family: String,
    pub address: String,
    pub port: u16,
    pub state: String,
}

#[derive(Debug)]
pub struct Snapshot {
    pub entries: Vec<Entry>,
    pub captured_at: u64,
    pub truncated: bool,
    pub restricted: bool,
}
