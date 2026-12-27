//! `Clock` supplies timing for bounded waits and row-end reports, so a test advances time itself.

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

/// The row's end line reports elapsed time in whole seconds.
pub(super) fn took(command: &str, clock: &impl Clock) -> String {
    format!("{command}: {} s", clock.elapsed().as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed(Duration);

    impl Clock for Fixed {
        fn elapsed(&self) -> Duration {
            self.0
        }

        fn pause(&mut self, _: Duration) {}
    }

    #[test]
    fn an_end_line_counts_whole_seconds() {
        for (millis, line) in [
            (0, "cargo test: 0 s"),
            (999, "cargo test: 0 s"),
            (1_000, "cargo test: 1 s"),
            (61_999, "cargo test: 61 s"),
            (7_200_000, "cargo test: 7200 s"),
        ] {
            let clock = Fixed(Duration::from_millis(millis));
            assert_eq!(took("cargo test", &clock), line, "{millis} ms");
        }
    }
}
