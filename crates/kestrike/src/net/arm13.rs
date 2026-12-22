//! Research arm of bet 13 of the outside seat outside-explore-hit-ns; kept on no branch.
//!
//! The owner's polls and the client's polls of the simulated pair are timed apart by the processor's counter.
//! `SWITCHES` is a word of run-time switches for the arms of the bet; this first form reads none of them.

use std::cell::Cell;

thread_local! {
    pub(crate) static SWITCHES: Cell<u64> = const { Cell::new(0) };
    pub(crate) static OWNER_TICKS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static OWNER_POLLS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static CLIENT_TICKS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static CLIENT_POLLS: Cell<u64> = const { Cell::new(0) };
}

/// `KESTRIKE_ARM13=<word>` sets the switches for every thread.
static STANDING: std::sync::OnceLock<u64> = std::sync::OnceLock::new();

#[inline]
pub(crate) fn on(bit: u32) -> bool {
    let standing = *STANDING.get_or_init(|| {
        std::env::var("KESTRIKE_ARM13")
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    });
    (SWITCHES.get() | standing) >> bit & 1 == 1
}

/// Adds one timed poll to a pair of sums.
#[inline(always)]
pub(crate) fn polled(
    ticks: &'static std::thread::LocalKey<Cell<u64>>,
    polls: &'static std::thread::LocalKey<Cell<u64>>,
    from: u64,
) {
    ticks.set(ticks.get() + (super::arm8::ticks() - from));
    polls.set(polls.get() + 1);
}

/// Zeroes the sums, between passes.
pub(crate) fn reset() {
    for sum in [&OWNER_TICKS, &OWNER_POLLS, &CLIENT_TICKS, &CLIENT_POLLS] {
        sum.set(0);
    }
}
