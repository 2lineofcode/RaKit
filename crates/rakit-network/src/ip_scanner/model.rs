#[derive(Clone, Debug)]
pub struct Host {
    pub address: String,
    pub hostname: Option<String>,
    pub name_source: Option<&'static str>,
    pub device_model: Option<String>,
    pub latency_ms: Option<f64>,
    pub open_ports: Vec<u16>,
    pub refused: usize,
    pub status: &'static str,
    pub error: Option<String>,
}

#[derive(Clone, Default)]
pub struct Snapshot {
    pub status: &'static str,
    pub target: String,
    pub ports: Vec<u16>,
    pub total: usize,
    pub tested: usize,
    pub responding: usize,
    pub results: Vec<Host>,
    pub error: Option<String>,
}

#[derive(Debug)]
pub struct Subnet {
    pub interface: String,
    pub cidr: String,
}
