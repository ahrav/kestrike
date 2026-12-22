//! A lookup that ends `Missing` or `Closed` and the platform's clock.
//!
//! A storage holds one object. The first test looks up an absent key and gets `Missing` with the platform's
//! sample count unchanged, and `Missing` again while the platform's clock gives no sample, never
//! `ClockUnavailable`. The second closes admission at a lookup's pause while the clock gives no sample: at
//! `Pause::Missing` for the absent key and at `Pause::Retain` and `Pause::FinalBracket` for the present one,
//! and each outcome is `Closed`. Its counterparts run the same pauses without the close: the absent key is
//! `Missing` and the present key, whose answer does need a sample, is `ClockUnavailable`.

use super::Storage;
use super::lookup::{LookupError, Pause};
use super::lookup_tests::{body, key, lookup, paused, publish, ready, samples, ticks};
use super::publish_tests::RETRIES;
use super::test_platform::TestPlatform;

/// The object the storage holds.
const PRESENT: u8 = 0x41;
/// A key no publication used.
const ABSENT: u8 = 0x42;

#[unit_fixture]
/// A storage that holds `PRESENT` with no deadline.
fn stocked() -> Storage<TestPlatform> {
    let storage = ready(8);
    publish(&storage, key(PRESENT), u64::MAX, &body(PRESENT));
    storage
}

#[unit_fixture]
/// One lookup of `object` with one attempt while the clock gives no sample, paused at `at`, where admission
/// closes when `close`: its refusal, and the samples it took.
fn refused_at(at: Pause, object: u8, close: bool) -> (Option<LookupError>, usize) {
    let storage = stocked();
    let mut reader = storage.register().expect("premise: a registration");
    ticks(&storage, &[None]);
    let before = samples(&storage);
    let refusal = paused(
        &storage,
        at,
        |storage| {
            if close {
                storage.close();
            }
        },
        || lookup(&mut reader, &key(object), 1).err(),
    );
    let taken = samples(&storage) - before;
    drop(reader);
    drop(storage);
    (refusal, taken)
}

/// Missing needs no sample. A lookup of an absent key is `Missing` with the sample count unchanged,
/// and `Missing` again while the clock gives no sample. The lookup of the present key is the control: it is
/// found, and the same counter sees the sample it takes.
#[test]
fn a_lookup_of_an_absent_key_is_missing_and_takes_no_sample() {
    let storage = stocked();
    let mut reader = storage.register().expect("premise: a registration");
    ticks(&storage, &[Some(1)]);
    let before = samples(&storage);
    let with_a_clock = lookup(&mut reader, &key(ABSENT), RETRIES).err();
    let after_with_a_clock = samples(&storage);
    ticks(&storage, &[None]);
    let with_no_sample = lookup(&mut reader, &key(ABSENT), RETRIES).err();
    let after_with_no_sample = samples(&storage);
    ticks(&storage, &[Some(1)]);
    let found = lookup(&mut reader, &key(PRESENT), RETRIES).is_ok();
    let after_found = samples(&storage);
    drop(reader);
    drop(storage);
    assert!(
        found && after_found > after_with_no_sample,
        "premise: the present key is found and its lookup takes a sample the counter sees (found {found}, samples {after_with_no_sample} then {after_found})"
    );
    assert_eq!(
        (with_a_clock, after_with_a_clock - before),
        (Some(LookupError::Missing), 0),
        "Missing needs no sample (the refusal, and the samples the lookup took)"
    );
    assert_eq!(
        (with_no_sample, after_with_no_sample - after_with_a_clock),
        (Some(LookupError::Missing), 0),
        "Missing needs no sample, so a clock that gives none leaves the answer Missing (the refusal, and the samples the lookup took)"
    );
}

/// Closed is justified by the cutoff alone. While the clock gives no sample, a close that lands at
/// the pause before an absent key's final bracket, or before a present key's retention or final bracket,
/// makes the lookup `Closed`.
#[test]
fn a_close_at_a_lookups_pause_is_closed_while_the_clock_gives_no_sample() {
    let open_absent = refused_at(Pause::Missing, ABSENT, false);
    let open_present =
        [Pause::Retain, Pause::FinalBracket].map(|at| refused_at(at, PRESENT, false).0);
    let closed_absent = refused_at(Pause::Missing, ABSENT, true);
    let closed_present =
        [Pause::Retain, Pause::FinalBracket].map(|at| refused_at(at, PRESENT, true).0);
    assert_eq!(
        open_absent,
        (Some(LookupError::Missing), 0),
        "with no close at the pause the absent key is Missing and takes no sample"
    );
    assert_eq!(
        open_present,
        [Some(LookupError::ClockUnavailable); 2],
        "premise: with no close, the present key's answer needs the sample the clock withholds"
    );
    assert_eq!(
        closed_absent,
        (Some(LookupError::Closed), 0),
        "Closed is justified by the cutoff alone: a close before an absent key's final bracket (the refusal, and the samples the lookup took)"
    );
    assert_eq!(
        closed_present,
        [Some(LookupError::Closed); 2],
        "Closed is justified by the cutoff alone: a close before a present key's retention and before its final bracket"
    );
}
