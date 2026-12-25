use std::sync::{Arc, Mutex};

pub type AlertDelivery = Arc<dyn Fn(Alert, &str) -> Result<(), String> + Send + Sync>;

#[derive(Default)]
struct Config {
    enabled: bool,
    misses: u16,
    generation: u64,
    deliver: Option<AlertDelivery>,
}

#[derive(Default)]
pub(super) struct Notifications(Mutex<Config>);

impl Notifications {
    pub(super) fn configure(&self, enabled: bool, misses: u16, deliver: AlertDelivery) {
        let mut config = self.0.lock().unwrap_or_else(|err| err.into_inner());
        let misses = misses.clamp(1, 300);
        if config.enabled != enabled || config.misses != misses {
            config.generation = config.generation.wrapping_add(1);
        }
        config.enabled = enabled;
        config.misses = misses;
        config.deliver = Some(deliver);
    }

    pub(super) fn probe(
        &self,
        state: &mut AlertState,
        reply: bool,
        host: &str,
    ) -> Result<bool, String> {
        let (event, deliver) = {
            let config = self.0.lock().unwrap_or_else(|err| err.into_inner());
            (
                state.probe(config.enabled, config.generation, reply, config.misses),
                config.deliver.clone(),
            )
        };
        if let (Some(event), Some(deliver)) = (event, deliver) {
            deliver(event, host)?;
            return Ok(true);
        }
        Ok(false)
    }
}

#[derive(Debug, PartialEq)]
pub enum Alert {
    NoReply,
    Recovered,
}
#[derive(Default)]
pub(super) struct AlertState {
    generation: u64,
    misses: u16,
    down: bool,
}
impl AlertState {
    pub(super) fn probe(
        &mut self,
        enabled: bool,
        generation: u64,
        reply: bool,
        threshold: u16,
    ) -> Option<Alert> {
        if self.generation != generation || !enabled {
            *self = Self {
                generation,
                ..Self::default()
            };
        }
        if !enabled {
            return None;
        }
        if reply {
            self.misses = 0;
            if self.down {
                self.down = false;
                return Some(Alert::Recovered);
            }
        } else {
            self.misses = self.misses.saturating_add(1);
            if self.misses >= threshold && !self.down {
                self.down = true;
                return Some(Alert::NoReply);
            }
        }
        None
    }
}
