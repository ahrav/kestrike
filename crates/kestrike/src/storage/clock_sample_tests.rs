//! Samples of the Linux monotonic clock across whole-second boundaries.
//!
//! The oracle's rule "a clock sample regressed behind an earlier one": the samples a history
//! records never fall. Every recorded row of the tree takes its sample from a test platform; the owner's timeline
//! in production comes from `LinuxPlatform::now_ticks`, the monotonic clock in nanoseconds.
//!
//! The scenario samples that clock in a tight loop until its whole second has changed three times, which takes
//! two to three seconds and crosses at least two whole-second boundaries with samples on both sides of each. It
//! keeps the first pair of successive samples whose later one is below the earlier, and the whole second of the
//! first sample and of every sample whose whole second differs from its predecessor's. It then records each of
//! those whole seconds, in sample order, as the clock sample of a hit of one published label and asserts that no
//! sample fell and that `oracle::check` passes the history.
//!
//! Three changes, not two: a clock that drops back at each boundary moves its whole second up and down in turn
//! with at most two rises in a row, so three successive changes hold a fall, which the rule refuses.

use std::time::{Duration, Instant};

use super::{LinuxPlatform, Platform};
use crate::oracle::{ClockSample, KeyId, Label, Obligation, Outcome, Script, Verdict, check};

const SECOND: u64 = 1_000_000_000;
const K: KeyId = KeyId(0);
const A: Label = Label(1);
const BODY: u64 = 16;

/// The rule these tests judge through, as the oracle words it.
const RULE: &str = "a clock sample regressed behind an earlier one";

/// Changes of the whole second a run waits for.
const CHANGES: usize = 3;
/// The run's limit on the time its sampling ran, on a stopwatch that reads no platform clock sample: a live clock
/// changes its whole second three times within three seconds of sampling.
const LIMIT: Duration = Duration::from_secs(20);
/// The most one stretch between two readings of the stopwatch adds to that time. The loop reads the stopwatch
/// every 4,096 samples, so a longer stretch is a pause of the test's thread, in which no sample was taken.
const STRETCH: Duration = Duration::from_secs(1);

/// What one run of successive samples saw.
#[derive(Debug)]
struct Run {
    /// Samples taken.
    samples: u64,
    /// Samples the platform refused to give.
    unavailable: u64,
    /// The first successive pair whose later sample is below the earlier one, as (earlier, later).
    fell: Option<(u64, u64)>,
    /// The whole second of the first sample and of each sample whose whole second differs from its predecessor's.
    seconds: Vec<u64>,
    /// Whether `LIMIT` of sampling time ran out before the whole second changed `CHANGES` times.
    timed_out: bool,
}

/// Samples `platform`'s clock in order until its whole second has changed `CHANGES` times. A pause of the thread
/// uses up at most `STRETCH` of `LIMIT`, so the run resumes after it and the samples on both sides of the pause
/// are compared like any other successive pair.
fn sampled(platform: &impl Platform) -> Run {
    let mut read_at = Instant::now();
    let mut ran = Duration::ZERO;
    let mut run = Run {
        samples: 0,
        unavailable: 0,
        fell: None,
        seconds: Vec::new(),
        timed_out: false,
    };
    let mut last = None;
    while run.seconds.len() <= CHANGES {
        if run.samples.is_multiple_of(4096) {
            let reading = Instant::now();
            ran += reading.duration_since(read_at).min(STRETCH);
            read_at = reading;
            if ran > LIMIT {
                run.timed_out = true;
                break;
            }
        }
        run.samples += 1;
        let Some(now) = platform.now_ticks() else {
            run.unavailable += 1;
            continue;
        };
        match last {
            None => run.seconds.push(now / SECOND),
            Some(earlier) => {
                if now < earlier && run.fell.is_none() {
                    run.fell = Some((earlier, now));
                }
                if now / SECOND != earlier / SECOND {
                    run.seconds.push(now / SECOND);
                }
            }
        }
        last = Some(now);
    }
    run
}

/// The oracle's verdict on a history that publishes one label and then hits it once per whole second of
/// `seconds`, in order, each hit carrying its whole second as its clock sample and released at once.
fn judged(seconds: &[u64]) -> Verdict {
    let mut script = Script::new();
    script.publish(K, A, BODY);
    for &second in seconds {
        let lookup = script.begin_lookup(K, ClockSample::Seconds(second));
        let hit = script.end_lookup(lookup, Outcome::Hit, Some(A));
        // Each hit's lease ends before the next lookup, so the history stays inside the oracle's bound on holders.
        script.release_key(hit, K);
    }
    check(&script.finish())
}

/// Successive samples of the production clock across at least two whole-second boundaries: none is below its
/// predecessor, and the oracle passes the hits that carry each whole second the run entered.
#[test]
#[cfg_attr(
    miri,
    ignore = "samples the host monotonic clock; Miri's isolation supplies a virtual clock"
)]
fn successive_samples_of_the_linux_clock_never_regress_across_whole_second_boundaries() {
    let run = sampled(&LinuxPlatform);
    let verdict = judged(&run.seconds);
    assert_eq!(
        run.unavailable, 0,
        "premise: the monotonic clock answers every sample ({run:?})"
    );
    assert!(
        !run.timed_out && run.seconds.len() == CHANGES + 1,
        "premise: the clock's whole second changes {CHANGES} times within {LIMIT:?} ({run:?})"
    );
    assert_eq!(
        run.fell, None,
        "{RULE}: a sample of `LinuxPlatform::now_ticks` is below its predecessor, as (earlier, later) \
         in nanoseconds, after {} samples over the whole seconds {:?}",
        run.samples, run.seconds
    );
    assert!(
        verdict.satisfies(&[Obligation::History]),
        "{RULE}: the oracle refuses the hits sampled at the whole seconds {:?}: {verdict:?}",
        run.seconds
    );
}

/// The same judgment over scripted whole seconds: four rising seconds pass, as do seconds that repeat, and the
/// same four with the third below the second are refused through the rule. So the pass above rests on the order
/// of the live clock's samples.
#[test]
fn the_oracle_refuses_a_whole_second_below_an_earlier_one_through_the_rule() {
    let (rising, repeated, fallen) = (
        judged(&[100, 101, 102, 103]),
        judged(&[100, 100, 101, 101]),
        judged(&[100, 101, 100, 101]),
    );
    assert!(
        rising.satisfies(&[Obligation::History]),
        "four rising whole seconds pass: {rising:?}"
    );
    assert!(
        repeated.satisfies(&[Obligation::History]),
        "a repeated whole second is no regression: {repeated:?}"
    );
    assert_eq!(
        fallen.violated(),
        Some((Obligation::History, RULE)),
        "a whole second below its predecessor: {fallen:?}"
    );
}
