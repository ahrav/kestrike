//! A side's clock, and what the side does between two looks at its device.

use std::time::{Duration, Instant};

/// The clock every step of a side reads and the turn it waits by.
pub(super) trait Pace {
    /// Nanoseconds on the side's monotonic clock, from the side's start.
    fn now(&self) -> u64;

    /// Lets the device move before the next look: a short sleep on hardware, one step of the simulated devices and
    /// of their clock in the cases without hardware.
    fn turn(&self);

    /// Turns until the clock reads `at` or later.
    fn until(&self, at: u64) {
        while self.now() < at {
            self.turn();
        }
    }
}

/// The clock of a side on hardware: the host's monotonic clock, in real elapsed time from the instant it holds.
/// It is not the realtime clock a record's header and end line hold beside it.
pub(super) struct Wall(pub(super) Instant);

impl Wall {
    /// `at` on this clock; an instant ahead of the side's start reads zero.
    pub(super) fn of(&self, at: Instant) -> u64 {
        at.saturating_duration_since(self.0).as_nanos() as u64
    }
}

impl Pace for Wall {
    fn now(&self) -> u64 {
        self.of(Instant::now())
    }

    fn turn(&self) {
        std::thread::sleep(Duration::from_micros(10));
    }

    /// One sleep for the time that is left: a wait between two trials looks at no device.
    fn until(&self, at: u64) {
        std::thread::sleep(Duration::from_nanos(at.saturating_sub(self.now())));
    }
}
