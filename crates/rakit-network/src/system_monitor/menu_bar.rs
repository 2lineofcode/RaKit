//! Samples used by the menu bar. The popup and title share one counter read.
use super::{component_metrics, monitor, traffic};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Chart slots while the popup is open.
const SLOTS: usize = 8;
/// Readings the charts keep while it is closed.
const KEPT: usize = 6;

fn push(history: &mut VecDeque<f64>, value: f64) {
    if history.len() == SLOTS {
        history.pop_front();
    }
    history.push_back(value);
}

fn keep_last(history: &mut VecDeque<f64>) {
    history.drain(..history.len().saturating_sub(KEPT));
}

#[derive(Default)]
pub struct Sampler {
    monitor: monitor::Sampler,
    network: Option<traffic::Sample>,
    title_network: Option<traffic::Sample>,
    traffic_at: Option<Instant>,
    title_at: Option<Instant>,
    popup_rate: Option<traffic::Rate>,
    title_rate: Option<traffic::Rate>,
    popup_at: Option<Instant>,
    ticks: Option<[u32; 4]>,
    history: VecDeque<f64>,
    gpu_history: VecDeque<f64>,
}

#[derive(Clone)]
pub struct Popup {
    pub system: monitor::Snapshot,
    pub hardware: component_metrics::HardwareSnapshot,
    pub gpu_history: Vec<f64>,
}

impl Sampler {
    /// Start over with nothing to measure, keeping the last chart readings.
    pub fn idle(mut self) -> Self {
        keep_last(&mut self.history);
        keep_last(&mut self.gpu_history);
        Self {
            history: self.history,
            gpu_history: self.gpu_history,
            ..Self::default()
        }
    }

    pub fn reset_speed(&mut self) {
        self.title_at = None;
        self.title_network = None;
        self.title_rate = None;
    }

    pub fn sample(
        &mut self,
        speed_interval: Option<Duration>,
        popup: bool,
        processes: bool,
        force_popup: bool,
    ) -> (Option<traffic::Rate>, Option<Popup>) {
        let now = Instant::now();
        let due = |last: Option<Instant>, interval| {
            last.is_none_or(|at| now.duration_since(at) >= interval)
        };
        if speed_interval.is_none() {
            self.title_at = None;
            self.title_network = None;
            self.title_rate = None;
        }
        if !popup {
            self.popup_at = None;
            self.ticks = None;
            keep_last(&mut self.history);
            keep_last(&mut self.gpu_history);
            self.monitor = monitor::Sampler::default();
        }
        let two_seconds = Duration::from_secs(2);
        let title_due = speed_interval.is_some_and(|interval| due(self.title_at, interval));
        let traffic_due = if popup {
            due(
                self.traffic_at,
                if speed_interval.is_some() {
                    Duration::from_secs(1)
                } else {
                    two_seconds
                },
            )
        } else {
            title_due
        };
        let max_gap = Duration::from_secs(8);
        if traffic_due || title_due {
            let network = traffic::snapshot();
            self.popup_rate = self
                .network
                .as_ref()
                .zip(network.as_ref())
                .and_then(|(before, after)| traffic::rate(before, after, max_gap));
            if title_due {
                self.title_rate = self
                    .title_network
                    .as_ref()
                    .zip(network.as_ref())
                    .and_then(|(before, after)| traffic::rate(before, after, max_gap));
                self.title_network = network.clone();
                self.title_at = Some(now);
            }
            self.network = network;
            self.traffic_at = Some(now);
        } else if !popup && speed_interval.is_none() {
            self.network = None;
            self.traffic_at = None;
            self.popup_rate = None;
        }
        let sampled = if popup && (force_popup || due(self.popup_at, two_seconds)) {
            let ticks = monitor::cpu_ticks();
            let cpu = self
                .ticks
                .zip(ticks)
                .and_then(|(before, after)| monitor::cpu_percent(before, after));
            self.ticks = ticks;
            if let Some(cpu) = cpu {
                push(&mut self.history, cpu);
            }
            self.popup_at = Some(now);
            let system = self.monitor.summary(
                cpu,
                self.history.iter().copied().collect(),
                self.popup_rate,
                if processes {
                    monitor::ProcessList::Tray
                } else {
                    monitor::ProcessList::Hidden
                },
            );
            let hardware = self.monitor.hardware(component_metrics::temperatures());
            if let Some(gpu) = hardware.gpu {
                push(&mut self.gpu_history, gpu);
            }
            Some(Popup {
                system,
                hardware,
                gpu_history: self.gpu_history.iter().copied().collect(),
            })
        } else {
            None
        };
        (self.title_rate, sampled)
    }
}

pub use traffic::Rate;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_popup_keeps_the_last_six_readings() {
        let mut sampler = Sampler::default();
        for value in 0..10 {
            push(&mut sampler.history, f64::from(value));
        }
        assert_eq!(sampler.history.len(), SLOTS);
        let sampler = sampler.idle();
        assert_eq!(sampler.history, [4., 5., 6., 7., 8., 9.]);
    }
}
