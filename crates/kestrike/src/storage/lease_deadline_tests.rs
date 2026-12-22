//! A lookup's sample against a record's deadline in whole seconds.
//!
//! A lookup compares one live sample of the engine's nanosecond
//! timeline with the record's deadline seconds, the deadline's whole seconds
//! rounded down. A sample below them admits, a sample at or past them is
//! expired, and a deadline below one second is expired for every sample.
//!
//! Each run publishes one object with one deadline on an indexed storage,
//! places its record on the fixture's device, and looks the key up through
//! `Registration::lookup` once for each sample of a list, with the test
//! platform's clock scripted to return exactly that sample. The lease of the
//! first admitted lookup is kept through every later sample and then read.
//!
//! The runs with a deadline of 100 s and of 100.5 s admit the sample one
//! nanosecond below 100 s and refuse `Expired` at exactly 100 s, at the
//! deadline itself, one nanosecond later and at `u64::MAX`; the runs with a
//! deadline of 0, 1 and 999,999,999 ns refuse `Expired` at sample 0 and at
//! every other sample. The counterpart run has a deadline of exactly one second:
//! the same lookups at sample 0 and one nanosecond below the second admit,
//! and it takes no sample equal to the second.
//!
//! Every run reads what it saw into plain values, drops its leases, device
//! and storage, and only then asserts.

use super::lookup::LookupError;
use super::lookup_tests::{body, key, lookup, place_record, publish, ready, samples, ticks};
use super::publish_tests::{RETRIES, refs};
use super::volume_fixture::{Device, arena};

/// Nanoseconds in one second of the engine's timeline.
const SECOND: u64 = 1_000_000_000;

/// What one lookup at one sample returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// A lease, and whether it names the published object.
    Lease {
        published: bool,
    },
    Refused(LookupError),
}

/// What one run saw.
#[derive(Debug)]
struct Seen {
    /// Each sample with the lookup's answer and the clock samples the lookup took.
    answers: Vec<(u64, Answer, usize)>,
    /// Whether the first admitted lease, kept through every later sample,
    /// then read the published payload; `None` when no lookup admitted.
    kept_reads_payload: Option<bool>,
    /// The object's counted references while the kept lease was held after
    /// the last sample, and after it was dropped.
    references: (usize, usize),
}

/// Publishes one object with `deadline` and looks it up once at each of
/// `at`, in order.
fn run(deadline: u64, at: &[u64]) -> Seen {
    let storage = ready(8);
    let object = body(0x5A);
    let id = publish(&storage, key(0x5A), deadline, &object);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = place_record(&storage, &dev, key(0x5A), id, &object);
    let mut reader = storage.register().unwrap();

    let mut answers = Vec::new();
    let mut kept = None;
    for &sample in at {
        let taken = samples(&storage);
        ticks(&storage, &[Some(sample)]);
        let answer = match lookup(&mut reader, &key(0x5A), RETRIES) {
            Ok(lease) => {
                let published = lease.id() == id;
                if kept.is_none() {
                    kept = Some(lease);
                }
                Answer::Lease { published }
            }
            Err(error) => Answer::Refused(error),
        };
        answers.push((sample, answer, samples(&storage) - taken));
    }
    let held = refs(&storage, id);
    let kept_reads_payload = kept.as_ref().map(|lease| dev.read(lease) == payload);
    drop(kept);
    let references = (held, refs(&storage, id));
    drop(reader);
    drop(dev);
    drop(storage);
    Seen {
        answers,
        kept_reads_payload,
        references,
    }
}

#[unit_fixture]
/// The answers of `seen`, each sample with what its lookup returned.
fn answers(seen: &Seen) -> Vec<(u64, Answer)> {
    (seen.answers.iter())
        .map(|&(sample, answer, _)| (sample, answer))
        .collect()
}

#[unit_fixture]
/// Every lookup of `seen` read the clock once: the comparison is against
/// one live sample, the one the run scripted.
fn one_sample_each(seen: &Seen) {
    assert!(
        seen.answers.iter().all(|&(_, _, taken)| taken == 1),
        "premise: each lookup takes exactly the one scripted sample: {seen:?}"
    );
}

const ADMITTED: Answer = Answer::Lease { published: true };
const EXPIRED: Answer = Answer::Refused(LookupError::Expired);

#[unit_fixture]
/// The rule for a deadline whose whole seconds are `seconds` and whose
/// fraction is `fraction` nanoseconds: the sample one nanosecond below the
/// whole seconds admits, and the whole seconds, the deadline, a later sample
/// and the end of the clock's range are each expired.
fn expires_at_the_whole_seconds(seconds: u64, fraction: u64) {
    let whole = seconds * SECOND;
    let deadline = whole + fraction;
    let mut at = vec![whole - 1, whole, deadline, deadline + 1, u64::MAX];
    at.dedup();
    let seen = run(deadline, &at);
    one_sample_each(&seen);
    let expected: Vec<(u64, Answer)> = (at.iter())
        .map(|&sample| (sample, if sample < whole { ADMITTED } else { EXPIRED }))
        .collect();
    assert_eq!(
        answers(&seen)[0],
        (whole - 1, ADMITTED),
        "premise: a sample below the deadline's whole seconds returns the object's lease: {seen:?}"
    );
    assert_eq!(
        answers(&seen),
        expected,
        "a sample at or past the deadline's whole seconds ({whole} ns, deadline \
         {deadline} ns) is Expired, and none is refused for the clock: {seen:?}"
    );
    assert_eq!(
        seen.kept_reads_payload,
        Some(true),
        "the lease acquired before the deadline reads its bytes after it: {seen:?}"
    );
    assert_eq!(
        seen.references,
        (2, 1),
        "the kept lease is the object's one counted reference beside the index's: {seen:?}"
    );
}

#[unit_fixture]
/// The rule for a deadline below one second: every sample is expired, sample
/// 0 included.
fn below_one_second_is_expired_for_every_sample(deadline: u64) {
    assert!(deadline < SECOND);
    let at = [0, 1, deadline, deadline + 1, SECOND - 1, SECOND, u64::MAX];
    let seen = run(deadline, &at);
    one_sample_each(&seen);
    let expected: Vec<(u64, Answer)> = at.iter().map(|&sample| (sample, EXPIRED)).collect();
    assert_eq!(
        answers(&seen),
        expected,
        "a deadline below one second ({deadline} ns) is Expired for every sample: {seen:?}"
    );
    assert_eq!(seen.kept_reads_payload, None, "{seen:?}");
    assert_eq!(seen.references, (1, 1), "{seen:?}");
}

#[test]
fn a_whole_second_deadline_expires_at_the_sample_equal_to_it() {
    expires_at_the_whole_seconds(100, 0);
}

#[test]
fn a_fractional_deadline_expires_at_its_whole_seconds_rounded_down() {
    expires_at_the_whole_seconds(100, SECOND / 2);
}

#[test]
fn a_deadline_one_nanosecond_short_of_a_second_later_expires_at_its_whole_seconds() {
    expires_at_the_whole_seconds(7, SECOND - 1);
}

#[test]
fn a_zero_deadline_is_expired_for_every_sample() {
    below_one_second_is_expired_for_every_sample(0);
}

#[test]
fn a_one_nanosecond_deadline_is_expired_for_every_sample() {
    below_one_second_is_expired_for_every_sample(1);
}

#[test]
fn a_deadline_one_nanosecond_below_a_second_is_expired_for_every_sample() {
    below_one_second_is_expired_for_every_sample(SECOND - 1);
}

#[test]
fn a_deadline_of_exactly_one_second_admits_every_sample_below_it() {
    // The counterpart stays off the boundary sample: sample 0 and the samples
    // below the second admit, and the samples past the second are expired.
    let at = [0, 1, SECOND - 1, SECOND + 1, u64::MAX];
    let seen = run(SECOND, &at);
    one_sample_each(&seen);
    let expected: Vec<(u64, Answer)> = (at.iter())
        .map(|&sample| (sample, if sample < SECOND { ADMITTED } else { EXPIRED }))
        .collect();
    assert_eq!(answers(&seen), expected, "{seen:?}");
    assert_eq!(seen.kept_reads_payload, Some(true), "{seen:?}");
    assert_eq!(seen.references, (2, 1), "{seen:?}");
}
