//! The `campaign sweep` table classifies each coverage counter as required
//! or excused separately for `cluster-swarm`, `cluster-broad`, and
//! `cluster-pressure`.
//!
//! A row names each counter of [`COVERAGE`](crate::protocol::COVERAGE) once,
//! as required or as excused. `unreached` lists each required counter with
//! zero reaching passes once a non-control profile has at least
//! [`REQUIRED_PASSES`] covered passes. The status's `zero` list, built from
//! `COVERAGE`, names every counter with zero reaching passes, excused ones
//! included, while the profile has a covered pass.
//! Each row records a sweep at `counts: {}` with at least 2,000 covered
//! passes, and at least one in eight of them reached each required counter.
//! An excused counter's reason identifies the workload step, fault, or
//! setting the counter requires. A counter moves from required to excused
//! only with the owner's approval.
//!
//! `rare` holds a sweep's passes to the same rule the rows were measured
//! under, one covered pass in eight. It lists each required counter that
//! `k` of a non-control profile's `n` covered passes reached where
//! `0 < 8k < n` and
//! `k ln(8k/n) + (n - k) ln(8(n - k)/(7n)) >= REQUIRED_PASSES ln(8/7)`.
//! The left side is `n` times the relative entropy of the rate `k/n` from
//! the rate one in eight, and `e` to its negative bounds the chance that at
//! most `k` of `n` independent passes reach a counter whose chance of a
//! reach, averaged over the passes, is one in eight (Hoeffding,
//! *Probability Inequalities for Sums of Bounded Random Variables*, 1963,
//! Theorem 1). So at one count of covered passes, fixed ahead of the
//! sweep, a counter that independent passes reach at the rows' rate or
//! above lists with a chance of at most `(7/8)^REQUIRED_PASSES`, which
//! also bounds the chance that `unreached` lists it at the floor. At
//! `k = 0` the condition reads `n >= REQUIRED_PASSES`, the rule of
//! `unreached`, which keeps those counters. A counter that at least one in
//! eight of the root's covered passes reached is never listed, however far
//! under its row's measured count it stands. A covered pass whose coverage
//! reads unavailable counts in `n` and reaches nothing. The condition is
//! evaluated in `f64` from the whole number `n - 8k`.

use super::Totals;

/// Covered-pass floor for reporting a missing event.
pub(super) const REQUIRED_PASSES: u64 = 64;

/// Each row records the profile, its covered pass count, how many passes
/// reached each required counter, and the reason for each excused counter.
type MeasuredRow = (
    &'static str,
    u64,
    &'static [(&'static str, u64)],
    &'static [(&'static str, &'static str)],
);

pub(super) const REQUIRED: &[MeasuredRow] = &[
    (
        "cluster-swarm",
        10673,
        &[
            ("published", 10655),
            ("hits", 9211),
            ("misses", 10503),
            ("refused", 9438),
            ("invalidated", 5836),
            ("cancelled", 5598),
            ("cross", 5874),
            ("reused", 10346),
            ("healthy", 10673),
            ("faults", 9620),
        ],
        &[],
    ),
    (
        "cluster-broad",
        72459,
        &[
            ("published", 72459),
            ("hits", 72459),
            ("misses", 72443),
            ("refused", 72459),
            ("invalidated", 72459),
            ("cancelled", 72459),
            ("cross", 38587),
            ("reused", 72459),
            ("healthy", 72459),
            ("faults", 72459),
        ],
        &[],
    ),
    (
        "cluster-pressure",
        33676,
        &[
            ("published", 33676),
            ("hits", 33676),
            ("misses", 33676),
            ("refused", 8719),
            ("cross", 33676),
            ("reused", 33676),
            ("healthy", 33676),
            ("faults", 33676),
        ],
        &[
            (
                "invalidated",
                "the shape runs no invalidation: with `invalidate` off its workload \
                 proposes no INVALIDATE, the one action that raises the counter",
            ),
            (
                "cancelled",
                "the shape runs no cancel: with `cancel` off its workload proposes \
                 no CANCEL, the one action that raises the counter",
            ),
        ],
    ),
];

/// The required events of `events` with zero reaching passes, for a
/// non-control profile with at least [`REQUIRED_PASSES`] covered passes;
/// empty for any other profile.
pub(super) fn unreached(totals: &Totals, events: &[(&'static str, u64)]) -> Vec<&'static str> {
    if totals.control || totals.covered < REQUIRED_PASSES {
        return Vec::new();
    }
    events
        .iter()
        .map(|&(name, _)| name)
        .filter(|name| totals.never_reached(name))
        .collect()
}

/// The rows' measured rule as a count: one covered pass in this many
/// reached each required counter.
const ONE_IN: u64 = 8;

/// The required events of `events` that a covered pass of a non-control
/// profile reached and too few of them did, each with its count of
/// reaching passes; empty for any other profile.
pub(super) fn rare(totals: &Totals, events: &[(&'static str, u64)]) -> Vec<(&'static str, u64)> {
    if totals.control {
        return Vec::new();
    }
    events
        .iter()
        .filter_map(|&(name, _)| Some((name, totals.reached.get(name)?.runs)))
        .filter(|&(_, runs)| too_few(runs, totals.covered))
        .collect()
}

/// Whether `runs` reaching passes among `covered` meet the module's
/// condition for `rare`.
fn too_few(runs: u64, covered: u64) -> bool {
    if runs == 0 {
        return false;
    }
    let (k, n, one_in) = (runs as f64, covered as f64, ONE_IN as f64);
    // `gap` is `1 - 8k/n`, or zero where `8k >= n`, which gives a left
    // side of zero. The condition's logarithms are `ln(1 - gap)` and
    // `ln(1 + gap/7)`. Near the condition's edge both arguments are near
    // one and the two terms nearly cancel; `ln_1p` keeps the digits that a
    // rounded quotient loses there. A `gap` of a half or more can round to
    // one, and there the quotient `8k/n` holds its logarithm.
    let short = u128::from(covered).saturating_sub(u128::from(runs) * u128::from(ONE_IN));
    let gap = short as f64 / n;
    let below = if gap < 0.5 {
        k * (-gap).ln_1p()
    } else {
        k * (one_in * k / n).ln()
    };
    let above = (n - k) * (gap / (one_in - 1.0)).ln_1p();
    below + above >= REQUIRED_PASSES as f64 * (one_in / (one_in - 1.0)).ln()
}
