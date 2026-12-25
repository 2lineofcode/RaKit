use super::storage::Storage;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq)]
enum Event {
    Begin(u64),
    End {
        at: u64,
        duration_ms: u64,
        recovered: bool,
    },
}
#[derive(Default)]
struct Streak {
    misses: u8,
    first_at: u64,
    first_tick: Option<Instant>,
    last_at: u64,
    last_tick: Option<Instant>,
}
impl Streak {
    fn probe(&mut self, reply: bool, at: u64, tick: Instant) -> Option<Event> {
        if reply {
            let event = self.end(at, tick, true);
            *self = Self::default();
            return event;
        }
        if self.misses == 0 {
            self.first_at = at;
            self.first_tick = Some(tick);
        }
        self.last_at = at;
        self.last_tick = Some(tick);
        let previous = self.misses;
        self.misses = self.misses.saturating_add(1);
        (previous == 2).then_some(Event::Begin(self.first_at))
    }
    fn end(&self, at: u64, tick: Instant, recovered: bool) -> Option<Event> {
        if self.misses < 3 {
            return None;
        }
        Some(Event::End {
            at,
            duration_ms: tick.saturating_duration_since(self.first_tick?).as_millis() as u64,
            recovered,
        })
    }
    fn finish(&self) -> Option<Event> {
        self.end(self.last_at, self.last_tick?, false)
    }
}

pub(super) struct Recorder {
    path: PathBuf,
    host_id: i64,
    streak: Streak,
    saved_id: Option<i64>,
}
impl Recorder {
    pub(super) fn new(host_id: i64, path: PathBuf) -> Self {
        Self {
            host_id,
            path,
            streak: Streak::default(),
            saved_id: None,
        }
    }
    pub(super) fn probe(&mut self, reply: bool, at: u64) -> Result<(), String> {
        let event = self.streak.probe(reply, at, Instant::now());
        self.save(event)
    }
    pub(super) fn interrupt(&mut self) -> Result<(), String> {
        let result = self.finish();
        self.streak = Streak::default();
        result
    }
    pub(super) fn finish(&mut self) -> Result<(), String> {
        self.save(self.streak.finish())
    }
    fn save(&mut self, event: Option<Event>) -> Result<(), String> {
        match event {
            Some(Event::Begin(at)) => {
                self.saved_id = None;
                self.saved_id = Some(
                    Storage::open_with_timeout(&self.path, Duration::from_millis(50))?
                        .begin_ping_incident(self.host_id, at)?,
                );
            }
            Some(Event::End {
                at,
                duration_ms,
                recovered,
            }) => {
                if let Some(id) = self.saved_id.take() {
                    Storage::open_with_timeout(&self.path, Duration::from_millis(50))?
                        .end_ping_incident(self.host_id, id, at, duration_ms, recovered)?;
                }
            }
            None => {}
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
