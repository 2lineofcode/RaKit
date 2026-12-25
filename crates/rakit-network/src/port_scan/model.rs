use std::net::Ipv4Addr;

#[derive(Clone)]
pub struct Snapshot {
    pub status: String,
    pub host: String,
    pub address: Option<Ipv4Addr>,
    pub total: usize,
    pub timeout_ms: u64,
    pub concurrency: usize,
    pub tested: usize,
    pub closed: usize,
    pub timeouts: usize,
    pub errors: usize,
    pub last_error: Option<String>,
    pub results: Vec<PortResult>,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct PortResult {
    pub port: u16,
    pub status: String,
    pub connect_ms: Option<f64>,
    pub message: String,
}
