//! `polled` retries pending steps until its monotonic deadline or `ended()` stops the wait.
//!
//! Invariant: each pause is one `clock_nanosleep` call, so a wait reads its limit and `ended()`
//! again behind every pause, whatever the call answers.

use std::io;
use std::time::{Duration, Instant};

/// The first pause of a wait. Each later pause doubles, up to the wait's cap.
const FIRST_PAUSE: Duration = Duration::from_micros(500);

/// `paused` makes one `clock_nanosleep` call of `time` on the monotonic clock. It returns `Ok`
/// at the end of `time`, and earlier where a signal interrupts the call.
///
/// # Errors
///
/// `paused` returns the error of a call that fails with another error than `EINTR`.
pub(super) fn paused(time: Duration) -> io::Result<()> {
    // SAFETY: all-zero bytes are a valid `timespec`, whatever fields the target's layout holds.
    let mut wait: libc::timespec = unsafe { std::mem::zeroed() };
    wait.tv_sec = libc::time_t::try_from(time.as_secs()).unwrap_or(libc::time_t::MAX);
    // The subsecond count is below one billion, so it fits `i32` and every width of `tv_nsec`.
    let nanoseconds = i32::try_from(time.subsec_nanos()).expect("a subsecond count fits i32");
    wait.tv_nsec = nanoseconds.into();
    // SAFETY: `wait` lives through the call, and the null remainder pointer makes the call store
    // nothing.
    let answer =
        unsafe { libc::clock_nanosleep(libc::CLOCK_MONOTONIC, 0, &wait, std::ptr::null_mut()) };
    match answer {
        0 | libc::EINTR => Ok(()),
        error => Err(io::Error::from_raw_os_error(error)),
    }
}

/// `polled` calls `step` and returns its value or its error. Behind a step that returns
/// `Ok(None)` it reads the limit on the monotonic clock and then `ended`, and returns `Ok(None)`
/// when either holds. Otherwise it calls `pause` once, for a time that starts at [`FIRST_PAUSE`],
/// doubles up to `cap` and is cut to the time left, and calls `step` again, so one more step runs
/// at the limit. A `limit` that the monotonic clock cannot add to its reading is no limit.
///
/// # Errors
///
/// `polled` returns the error of `step`, and the error of `pause` behind the words
/// `the pause between two readings failed`.
pub(super) fn polled<T>(
    limit: Duration,
    cap: Duration,
    ended: &dyn Fn() -> bool,
    pause: &dyn Fn(Duration) -> io::Result<()>,
    mut step: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    let cutoff = Instant::now().checked_add(limit);
    let mut time = FIRST_PAUSE.min(cap);
    loop {
        if let Some(value) = step()? {
            return Ok(Some(value));
        }
        let left = cutoff.map(|cutoff| cutoff.saturating_duration_since(Instant::now()));
        if left == Some(Duration::ZERO) || ended() {
            return Ok(None);
        }
        pause(left.map_or(time, |left| time.min(left))).map_err(|error| {
            let text = format!("the pause between two readings failed: {error}");
            io::Error::new(error.kind(), text)
        })?;
        time = (time * 2).min(cap);
    }
}

#[cfg(test)]
#[path = "poll_tests.rs"]
mod tests;
