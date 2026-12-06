//! The clock a bounded wait of the tool reads and pauses on, so a test advances time itself.

use std::thread;
use std::time::{Duration, Instant};

pub(super) trait Clock {
    /// The time since the caller started this wait's clock.
    fn elapsed(&self) -> Duration;
    fn pause(&mut self, span: Duration);
}

/// The monotonic clock, started at the instant in its field; it sleeps through each pause.
pub(super) struct Monotonic(pub(super) Instant);

impl Clock for Monotonic {
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }

    fn pause(&mut self, span: Duration) {
        thread::sleep(span);
    }
}
