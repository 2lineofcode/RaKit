//! Predictive local echo for slow connections, after the idea in mosh.
//!
//! Typed characters are drawn before the server answers, but only once it has
//! echoed one on the same line. A prompt that does not echo, such as a
//! password prompt, therefore never shows what is typed. Anything but plain
//! typing (Enter, control keys, escape sequences) starts over.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// Below this round trip the real echo is fast enough.
const SLOW: Duration = Duration::from_millis(30);
/// An echo this late is not coming.
const EXPIRY: Duration = Duration::from_secs(3);
const LIMIT: usize = 64;

#[derive(Default)]
pub(crate) struct Predictor {
    /// Typed and not echoed yet, in order.
    pending: VecDeque<(char, Instant)>,
    /// The line and column where the first of them belongs.
    at: (i32, usize),
    /// The server has echoed on this line since the last reset.
    echoes: bool,
    round_trip: Duration,
}

impl Predictor {
    /// Note bytes on their way to the server. `cursor` is where it is now.
    pub fn typed(&mut self, bytes: &[u8], cursor: (i32, usize), columns: usize, now: Instant) {
        let [byte @ b' '..=b'~'] = bytes else {
            self.reset();
            return;
        };
        self.expire(now);
        if self.pending.is_empty() && self.at != cursor {
            self.echoes = false;
            self.at = cursor;
        }
        // Wrapping is left to the server.
        if self.pending.len() >= LIMIT || self.at.1 + self.pending.len() + 1 >= columns {
            self.reset();
            return;
        }
        self.pending.push_back((*byte as char, now));
    }

    /// Compare with the screen after the server's output was applied.
    pub fn output(
        &mut self,
        cursor: (i32, usize),
        cell: impl Fn(i32, usize) -> char,
        now: Instant,
    ) {
        while let Some(&(typed, since)) = self.pending.front() {
            if cursor.0 != self.at.0 || cursor.1 < self.at.1 {
                self.reset();
                return;
            }
            // Not there yet.
            if cursor.1 == self.at.1 {
                break;
            }
            if cell(self.at.0, self.at.1) != typed {
                self.reset();
                return;
            }
            self.pending.pop_front();
            self.at.1 += 1;
            self.echoes = true;
            self.round_trip = now - since;
        }
        // Output that moved on by itself, such as a new prompt.
        if self.pending.is_empty() && cursor != self.at {
            self.echoes = false;
        }
        self.expire(now);
    }

    /// Where to draw unanswered characters, if it is safe and worth it.
    pub fn visible(&mut self, now: Instant) -> Option<(i32, usize, Vec<char>)> {
        self.expire(now);
        (self.echoes && self.round_trip >= SLOW && !self.pending.is_empty()).then(|| {
            let typed = self.pending.iter().map(|&(typed, _)| typed).collect();
            (self.at.0, self.at.1, typed)
        })
    }

    pub fn reset(&mut self) {
        self.pending.clear();
        self.echoes = false;
    }

    fn expire(&mut self, now: Instant) {
        if let Some(&(_, since)) = self.pending.front()
            && now.saturating_duration_since(since) > EXPIRY
        {
            self.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAG: Duration = Duration::from_millis(200);

    fn screen(text: &'static str) -> impl Fn(i32, usize) -> char {
        move |_, col| text.chars().nth(col).unwrap_or(' ')
    }

    /// A predictor that has seen `l` echoed at a `$ ` prompt.
    fn echoed(now: Instant) -> Predictor {
        let mut predictor = Predictor::default();
        predictor.typed(b"l", (0, 2), 80, now);
        predictor.output((0, 3), screen("$ l"), now + LAG);
        predictor
    }

    #[test]
    fn shows_typing_only_after_the_server_echoed() {
        let now = Instant::now();
        let mut predictor = Predictor::default();
        predictor.typed(b"l", (0, 2), 80, now);
        assert_eq!(predictor.visible(now), None);
        predictor.typed(b"s", (0, 2), 80, now);
        predictor.output((0, 3), screen("$ l"), now + LAG);
        assert_eq!(predictor.visible(now + LAG), Some((0, 3, vec!['s'])));
        predictor.output((0, 4), screen("$ ls"), now + LAG);
        assert_eq!(predictor.visible(now + LAG), None);
    }

    #[test]
    fn never_shows_a_password() {
        let now = Instant::now();
        let mut predictor = echoed(now);
        predictor.typed(b"\r", (0, 3), 80, now);
        predictor.output((1, 10), screen("Password: "), now + LAG);
        for byte in b"secret" {
            predictor.typed(&[*byte], (1, 10), 80, now + LAG);
            predictor.output((1, 10), screen("Password: "), now + LAG);
            assert_eq!(predictor.visible(now + LAG), None);
        }
    }

    #[test]
    fn a_prompt_that_appears_by_itself_revokes_the_echo() {
        let now = Instant::now();
        let mut predictor = echoed(now);
        predictor.output((0, 10), screen("Password: "), now + LAG);
        predictor.typed(b"x", (0, 10), 80, now + LAG);
        assert_eq!(predictor.visible(now + LAG), None);
    }

    #[test]
    fn a_wrong_echo_or_a_late_one_starts_over() {
        let now = Instant::now();
        let mut predictor = echoed(now);
        predictor.typed(b"s", (0, 3), 80, now);
        predictor.output((0, 4), screen("$ l*"), now + LAG);
        assert_eq!(predictor.visible(now + LAG), None);

        let mut predictor = echoed(now);
        predictor.typed(b"s", (0, 3), 80, now);
        assert_eq!(predictor.visible(now + EXPIRY + LAG), None);
    }

    #[test]
    fn a_fast_connection_needs_no_prediction() {
        let now = Instant::now();
        let mut predictor = Predictor::default();
        predictor.typed(b"l", (0, 2), 80, now);
        predictor.output((0, 3), screen("$ l"), now);
        predictor.typed(b"s", (0, 3), 80, now);
        assert_eq!(predictor.visible(now), None);
    }
}
