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

/// A value or error from `step` takes precedence over deadline expiry and cancellation. After
/// `step` returns `Ok(None)`, `polled` returns `Ok(None)` if the pre-step clock reading reached
/// the deadline or `ended()` then returns true. `polled` calls `step` once after it observes
/// deadline expiry. When polling continues, `polled` calls `pause` at most once. The backoff
/// starts at the smaller of [`FIRST_PAUSE`] and `cap` and doubles up to `cap`. A second clock
/// reading after the step caps the duration passed to `pause`, and `polled` skips the pause when
/// that reading reached the deadline. If adding `limit` to the initial clock reading overflows,
/// `polled` continues until `step` yields a value, `ended()` signals cancellation, or `step` or
/// `pause` returns an error.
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
    step: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    polled_until(Instant::now().checked_add(limit), cap, ended, pause, step)
}

/// `polled_until` runs the wait of [`polled`] with `cutoff` as its deadline on the monotonic
/// clock. With `None`, the wait has no deadline.
///
/// # Errors
///
/// `polled_until` propagates errors from `step` and `pause`.
pub(super) fn polled_until<T>(
    cutoff: Option<Instant>,
    cap: Duration,
    ended: &dyn Fn() -> bool,
    pause: &dyn Fn(Duration) -> io::Result<()>,
    step: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    polled_on(&Instant::now, cutoff, cap, ended, pause, step)
}

/// `polled_on` runs the wait of [`polled_until`] and takes each clock reading from `now`.
pub(super) fn polled_on<T>(
    now: &dyn Fn() -> Instant,
    cutoff: Option<Instant>,
    cap: Duration,
    ended: &dyn Fn() -> bool,
    pause: &dyn Fn(Duration) -> io::Result<()>,
    mut step: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<Option<T>> {
    let left = || cutoff.map(|cutoff| cutoff.saturating_duration_since(now()));
    let mut time = FIRST_PAUSE.min(cap);
    loop {
        let spent = left() == Some(Duration::ZERO);
        if let Some(value) = step()? {
            return Ok(Some(value));
        }
        if spent || ended() {
            return Ok(None);
        }
        let left = left();
        if left != Some(Duration::ZERO) {
            pause(left.map_or(time, |left| time.min(left))).map_err(|error| {
                let text = format!("the pause between two readings failed: {error}");
                io::Error::new(error.kind(), text)
            })?;
        }
        time = time.saturating_mul(2).min(cap);
    }
}

#[cfg(test)]
#[path = "poll_tests.rs"]
mod tests;
