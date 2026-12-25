use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub status: String,
    pub host: String,
    pub address: Option<Ipv4Addr>,
    pub hops: Vec<Hop>,
    pub error: Option<String>,
    pub max_hops: u8,
    pub wait_seconds: u8,
    pub save_history: bool,
    pub history_id: Option<i64>,
    pub history_error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: i64,
    pub completed_at: u64,
    #[serde(skip)]
    pub completed_label: String,
    pub result: Snapshot,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub address: Option<Ipv4Addr>,
    pub rtt_ms: Option<f64>,
    pub annotation: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hop {
    pub ttl: u8,
    pub probes: Vec<Probe>,
}
