//! `Bounds::new` admits a serving window only where `window > max(period, deadline) + deadline + clock_error` (WINDOW-OUTLIVES-RENEWAL in `failover/bounds.rs`).
//!
//! - `a_zero_bound_is_refused_with_its_parameter`: each of the five bounds at zero refuses with
//!   `BoundsError::Zero` naming it, the first zero in `Parameter`'s order when several are zero, ahead of the
//!   window check; the same bounds with a zero clock error alone are admitted.
//! - `a_report_sum_past_the_counter_is_refused_as_overflow`: a sum that does not fit the counter refuses with
//!   `BoundsError::Overflow` for every window, so no window is admitted against a wrapped sum.

use super::bounds::{Bounds, BoundsError, Parameter};

const REGISTRANTS: u32 = 8;
const RETRIES: u32 = 3;

/// `(period, deadline, clock_error, bound)` rows with `bound = max(period, deadline) + deadline + clock_error`.
/// Each `bound + 1` fits in `u64`.
const TIMINGS: [(u64, u64, u64, u64); 10] = [
    (1, 1, 0, 2),
    (1, 1, 1, 3),
    (1_000, 250, 40, 1_290),
    (250, 1_000, 40, 2_040),
    (5_000_000, 2_000_000, 0, 7_000_000),
    (2_000_000, 5_000_000, 0, 10_000_000),
    (7, 3, 1_000_000_000, 1_000_000_010),
    (3, 7, 1_000_000_000, 1_000_000_014),
    (
        u64::MAX / 2,
        u64::MAX / 4,
        u64::MAX / 8,
        16_140_901_064_495_857_661,
    ),
    (
        u64::MAX / 8,
        u64::MAX / 4,
        u64::MAX / 8,
        11_529_215_046_068_469_757,
    ),
];

fn bounds(window: u64, timing: (u64, u64, u64)) -> Result<Bounds, BoundsError> {
    let (period, deadline, clock_error) = timing;
    Bounds::new(REGISTRANTS, RETRIES, window, deadline, period, clock_error)
}

#[test]
fn a_window_at_the_bound_is_refused_and_one_above_it_is_admitted() {
    assert!(
        TIMINGS.iter().any(|timing| timing.2 > 0) && TIMINGS.iter().any(|timing| timing.2 == 0),
        "the timings cover a nonzero and a zero clock error"
    );
    assert!(
        TIMINGS.iter().any(|timing| timing.0 > timing.1)
            && TIMINGS.iter().any(|timing| timing.0 < timing.1)
            && TIMINGS.iter().any(|timing| timing.0 == timing.1),
        "the timings cover a period above, below and equal to the deadline"
    );
    for (period, deadline, clock_error, bound) in TIMINGS {
        let timing = (period, deadline, clock_error);
        assert_eq!(
            bounds(bound, timing),
            Err(BoundsError::WindowTooShort {
                window: bound,
                needed_above: bound,
            }),
            "a window equal to the bound is refused, {timing:?}"
        );
        assert_eq!(
            bounds(bound - 1, timing),
            Err(BoundsError::WindowTooShort {
                window: bound - 1,
                needed_above: bound,
            }),
            "a window below the bound is refused and the refusal names the window and the bound, {timing:?}"
        );
        let admitted = bounds(bound + 1, timing).map(|bounds| {
            (
                bounds.window(),
                bounds.report_deadline(),
                bounds.report_period(),
            )
        });
        assert_eq!(
            admitted,
            Ok((bound + 1, deadline, period)),
            "a window one above the bound is admitted with the bounds as supplied, {timing:?}"
        );
        let kept = bounds(bound + 1, timing).expect("the admitted bounds");
        assert_eq!(
            (kept.registrant_max(), kept.retry_max()),
            (REGISTRANTS, RETRIES),
            "the admitted bounds keep the registrant and retry bounds, {timing:?}"
        );
    }
}

/// One Report is pending at a time, so after a first Report that takes `r0` the next is submitted
/// `max(period, r0)` behind the first submission and certified `r1` later. An admitted window is open at that
/// certification for every `r0` and `r1` up to the deadline. A refused window has closed by then where both
/// Reports take the whole deadline.
#[test]
fn an_admitted_window_is_open_when_the_next_report_is_certified() {
    for (period, deadline, clock_error, bound) in TIMINGS {
        let timing = (period, deadline, clock_error);
        let certified = |r0: u64, r1: u64| {
            u128::from(period.max(r0)) + u128::from(r1) + u128::from(clock_error)
        };
        let times = [1, deadline / 2 + 1, deadline];
        for window in [bound - 1, bound, bound + 1] {
            match bounds(window, timing) {
                Ok(kept) => {
                    for (r0, r1) in times.into_iter().flat_map(|r0| times.map(|r1| (r0, r1))) {
                        assert!(
                            certified(r0, r1) < u128::from(kept.window()),
                            "window {window} is open at the certification, {timing:?} with Reports of {r0} and {r1}"
                        );
                    }
                }
                Err(refusal) => {
                    assert!(
                        matches!(refusal, BoundsError::WindowTooShort { .. }),
                        "{refusal:?}"
                    );
                    assert!(
                        certified(deadline, deadline) >= u128::from(window),
                        "window {window} has closed at the certification, {timing:?}"
                    );
                }
            }
        }
    }
}

/// A Report that outlasts the period delays the next submission until it completes, so a deadline above the
/// period takes a window above twice the deadline plus the clock error.
#[test]
fn a_deadline_above_the_period_takes_a_window_above_twice_the_deadline() {
    let short = |window, needed_above| {
        Err(BoundsError::WindowTooShort {
            window,
            needed_above,
        })
    };
    // A period of 1 s, a deadline of 2 s and a clock error of 1 ms: 2,000,000 + 2,000,000 + 1,000.
    let seconds = (1_000_000, 2_000_000, 1_000);
    for window in [3_001_001, 3_500_000, 3_790_000, 3_810_000, 4_001_000] {
        assert_eq!(
            bounds(window, seconds).map(|bounds| bounds.window()),
            short(window, 4_001_000)
        );
    }
    assert_eq!(
        bounds(4_001_001, seconds).map(|bounds| bounds.window()),
        Ok(4_001_001)
    );
    // A period of 1 ms, a deadline of 2 ms and a clock error of 1 us: 2,000 + 2,000 + 1.
    let millis = (1_000, 2_000, 1);
    for window in [3_002, 3_900, 4_001] {
        assert_eq!(
            bounds(window, millis).map(|bounds| bounds.window()),
            short(window, 4_001)
        );
    }
    assert_eq!(
        bounds(4_002, millis).map(|bounds| bounds.window()),
        Ok(4_002)
    );
}

#[test]
fn a_zero_bound_is_refused_with_its_parameter() {
    // A window of 100 over a period of 40, a deadline of 30 and a clock error of 20: admitted while no bound is zero.
    let new = |registrants: u32, retries: u32, window: u64, deadline: u64, period: u64| {
        Bounds::new(registrants, retries, window, deadline, period, 20)
            .map(|bounds| bounds.window())
    };
    assert_eq!(
        new(8, 3, 100, 30, 40),
        Ok(100),
        "the bounds without a zero are admitted"
    );
    assert_eq!(
        new(8, 3, 10, 30, 40),
        Err(BoundsError::WindowTooShort {
            window: 10,
            needed_above: 90,
        }),
        "premise: a window of 10 is short while no bound is zero"
    );
    let refusals = [
        (new(0, 3, 100, 30, 40), Parameter::RegistrantMax),
        (new(8, 0, 100, 30, 40), Parameter::RetryMax),
        (new(8, 3, 0, 30, 40), Parameter::Window),
        (new(8, 3, 100, 0, 40), Parameter::ReportDeadline),
        (new(8, 3, 100, 30, 0), Parameter::ReportPeriod),
        // `Bounds::new` reports the zero parameter first even though the window of 10 falls below each row's
        // bound: 90, 90, 60 and 80.
        (new(0, 3, 10, 30, 40), Parameter::RegistrantMax),
        (new(8, 0, 10, 30, 40), Parameter::RetryMax),
        (new(8, 3, 10, 0, 40), Parameter::ReportDeadline),
        (new(8, 3, 10, 30, 0), Parameter::ReportPeriod),
        // Several zeros refuse with the first in `Parameter`'s order.
        (new(0, 0, 0, 0, 0), Parameter::RegistrantMax),
        (new(8, 0, 100, 0, 40), Parameter::RetryMax),
        (new(8, 0, 0, 0, 0), Parameter::RetryMax),
        (new(8, 3, 0, 0, 0), Parameter::Window),
        (new(8, 3, 100, 0, 0), Parameter::ReportDeadline),
    ];
    for (refusal, parameter) in refusals {
        assert_eq!(
            refusal,
            Err(BoundsError::Zero(parameter)),
            "a zero bound is refused with its parameter"
        );
    }
    assert_eq!(
        Bounds::new(8, 3, 71, 30, 40, 0).map(|bounds| bounds.window()),
        Ok(71),
        "the clock error is no bound and may be zero"
    );
    assert_eq!(
        Bounds::new(8, 3, 70, 30, 40, 0).map(|bounds| bounds.window()),
        Err(BoundsError::WindowTooShort {
            window: 70,
            needed_above: 70,
        }),
        "with a zero clock error the window must still exceed the bound"
    );
}

#[test]
fn a_report_sum_past_the_counter_is_refused_as_overflow() {
    let wrapped = [
        (u64::MAX, 1, 0),
        (1, u64::MAX, 0),
        (u64::MAX - 1, 1, 1),
        (u64::MAX / 2 + 1, u64::MAX / 2 + 1, 0),
        (1, 1, u64::MAX - 1),
        // `2 * deadline` passes `u64::MAX` while `period + deadline + clock_error` fits.
        (1, u64::MAX / 2 + 1, 0),
        (1, u64::MAX / 2, 2),
    ];
    for timing in wrapped {
        for window in [1, 2, u64::MAX] {
            assert_eq!(
                bounds(window, timing),
                Err(BoundsError::Overflow),
                "a Report sum past the counter's range admits no window, {timing:?} with window {window}"
            );
        }
    }
    // The largest sum the counter holds admits no window either: none lies above it.
    assert_eq!(
        bounds(u64::MAX, (u64::MAX - 2, 1, 1)),
        Err(BoundsError::WindowTooShort {
            window: u64::MAX,
            needed_above: u64::MAX,
        }),
        "a window equal to the largest sum is refused"
    );
    assert_eq!(
        bounds(u64::MAX, (1, u64::MAX / 2, 1)),
        Err(BoundsError::WindowTooShort {
            window: u64::MAX,
            needed_above: u64::MAX,
        }),
        "a window equal to the largest sum of a doubled deadline is refused"
    );
}
