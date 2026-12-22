//! The drawn arrival schedule of a tape's open section: the offsets, in microseconds from the phase's begin, at which an open loop intends its requests where each second's requests arrive at instants drawn over that second.
//!
//! Invariants owned by this module:
//!
//! - ONE SECOND, ONE RATE: [`second`] gives second `s` exactly `rate` offsets, each at or above `s * 1_000_000` and below `(s + 1) * 1_000_000`, in ascending order, and row `s * rate + r` of the section is intended at the offset at place `r`. So every second of the section holds `rate` requests, the section's first `rate * n` rows are the requests of its first `n` seconds, and a row's offset is at or above the offset of the row before it.
//! - DRAWN OVER THE SECOND: the offsets of a second are `rate` draws of the tape's generator, each uniform over the second's 1,000,000 microseconds and independent of the others and of every other second's, in ascending order: the law of a Poisson process of `rate` arrivals a second given that its count in the second is `rate`. Within a second the gap between two neighbours is shorter than `x` microseconds with a probability close to `1 - (1 - x / 1_000_000)^rate`, which nears `1 - exp(-x * rate / 1_000_000)`, the exponential law of that process's gaps, as `rate` grows, and two neighbours can stand at one microsecond. So a request meets what the measured system does on a clock of its own, a stage of a fixed period among it, at each instant of its second alike, and inside a second it meets the other requests as that process would bring them, whose arrivals find a system in each of its states as often as the system is in that state (Wolff, *Poisson Arrivals See Time Averages*, Operations Research 30(2), 1982). The count of every whole second is `rate`, so what such a process builds up over more than a second, by one second's surplus of arrivals, is no part of this schedule.
//! - SEEDED AND IN WHOLE NUMBERS: an offset is a function of the seed, the rate and the row alone, computed in integers, so equal inputs give equal offsets on every host. The draws are stream 5 of [`draw`] at the counters `s * rate` to `(s + 1) * rate - 1`, which stand apart from the streams 1 to 4 a tape draws its misses, its keys and its classes from.

use crate::measure::tape::draw;
use crate::measure::workload::{DURATION_MAX_S, RATE_MAX};

const SECOND_US: u64 = 1_000_000;

/// The generator's stream of the drawn offsets.
const STREAM: u64 = 5;

// A stream of the tape's generator holds 2^40 counters, and a workload's bounds keep every row of
// an open section below that, so the stream's counters meet no other stream's.
const _: () = assert!(RATE_MAX * DURATION_MAX_S <= 1 << 40);

/// Replaces `offsets` with the offsets, in microseconds from the phase's begin, of the `rate` requests of second `at` of an open section under `seed`, in ascending order: row `at * rate + r` of the section is intended at the offset at place `r`. A buffer with room for `rate` offsets is used as it stands, so a caller that walks the seconds with one buffer allocates once.
///
/// `seed`, `rate` and `at` are a workload's: `seed` is below [`SEED_LIMIT`](crate::measure::workload::SEED_LIMIT), `rate` is no more than [`RATE_MAX`] and `at` is below [`DURATION_MAX_S`], which keeps every counter inside the stream and apart from the seed, and every offset inside `u64`.
pub fn second(seed: u64, rate: u64, at: u64, offsets: &mut Vec<u64>) {
    let begin_us = at * SECOND_US;
    let first = at * rate;
    offsets.clear();
    offsets.extend((0..rate).map(|row| begin_us + draw(seed, STREAM, first + row) % SECOND_US));
    offsets.sort_unstable();
}

#[cfg(test)]
#[path = "drawn_tests.rs"]
mod tests;
