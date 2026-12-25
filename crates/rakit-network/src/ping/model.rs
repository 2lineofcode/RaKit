use std::collections::VecDeque;
#[derive(Clone)]
pub struct Snapshot {
    pub status: String,
    pub host: String,
    pub message: String,
    pub completed: u64,
    pub received: u64,
    pub average_ms: Option<f64>,
    pub min_ms: Option<f64>,
    pub max_ms: Option<f64>,
    pub samples: VecDeque<Probe>,
    pub probe_error: Option<String>,
    pub history_error: Option<String>,
    pub notification_error: Option<String>,
}

#[derive(Clone)]
pub struct HostSnapshot {
    pub id: i64,
    pub alias: String,
    pub snapshot: Snapshot,
}

impl Snapshot {
    pub fn running_latency(&self) -> Option<f64> {
        if self.status == "running" && self.probe_error.is_none() && self.completed > 0 {
            self.samples.back().and_then(|sample| sample.latency_ms)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct Probe {
    pub sequence: u64,
    pub at: u64,
    pub latency_ms: Option<f64>,
}

#[derive(Debug)]
pub struct Incident {
    pub id: i64,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub duration_ms: Option<i64>,
    pub outcome: String,
}

pub struct TrayHost {
    pub name: String,
    pub status: &'static str,
    pub latency: Option<f64>,
}
