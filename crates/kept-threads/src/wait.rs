//! A case waits for a state another thread reaches: it polls, and gives up
//! after a bound, so a state that is never reached fails the case's
//! assertion and does not hang it.

use std::thread;
use std::time::{Duration, Instant};

/// How long [`eventually`] waits.
pub const WAIT: Duration = Duration::from_secs(10);

/// Waits up to [`WAIT`] for `met`, and returns whether it was met.
pub fn eventually(mut met: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + WAIT;
    while !met() && Instant::now() < until {
        thread::sleep(Duration::from_millis(1));
    }
    met()
}
