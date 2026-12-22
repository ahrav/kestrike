//! The order of the refusals inside a publication's visibility bracket: after storing the odd sequence, the
//! publisher checks serving authority and classifies `Closed` before `ClockUnavailable` and `Expired`.
//!
//! Each run publishes an incumbent under a key, completes a second fill of the same key and publishes it
//! under a deadline of ten seconds with the clock's next sample chosen by the test. In a closing run the
//! test hook `publication::INTERPOSE_BEFORE_INHIBITION` stores `true` in the storage's cutoff after the
//! publication's precheck and before its bracket, so the publisher first reads the cutoff closed inside the
//! bracket, after it stored the odd sequence and took its sample.
//!
//! The closing runs close the cutoff while the in-bracket sample is missing, at the deadline and past it:
//! each refuses `Closed`. The sibling closes with a live sample and refuses `Closed` as well. With the
//! cutoff open the same steps show the rest of the order: a missing sample refuses `ClockUnavailable`, a
//! sample whose whole seconds equal the deadline's refuses `Expired`, and a sample one second lower
//! publishes.
//!
//! Each run decides what it saw into a `Seen`, and the test asserts on that value. An assertion whose
//! message starts with "premise" checks that the run reached the state the order is stated for.

use std::sync::atomic::Ordering;

use super::FillPublishError;
use super::claim_exit_tests::judged;
use super::conservation::Fault;
use super::lookup_tests::ticks;
use super::probe::{self, Event};
use super::publication::INTERPOSE_BEFORE_INHIBITION;
use super::publication_tests::{DEADLINE, SECOND, drain, filled, payload, publish, ready_with};
use super::publish_tests::{TRIES, budget, candidates, key, refs, report};
use super::tables::{SlotIndex, SlotState};
use super::volume_fixture::{Device, arena};

/// The deadline every publication under test runs under.
const TEN: u64 = 10 * SECOND;

/// The incumbent's body and the candidate's.
const OLD: [u8; 20] = [0xA; 20];
const NEW: [u8; 20] = [1; 20];

/// What one publication showed.
#[derive(Debug)]
struct Seen {
    /// The refusal, or `None` when the candidate published.
    refusal: Option<FillPublishError>,
    /// The sample the publisher logged inside the bracket; the outer `None` means it logged none.
    sampled: Option<Option<u64>>,
    /// The cutoff reading the publisher logged inside the bracket.
    cutoff: Option<bool>,
    /// Whether the bracket's events came in the order odd sequence, sample, cutoff.
    ordered: bool,
    /// How far the shard's sequence moved over the publication.
    moved: u64,
    /// Whether the storage's cutoff is closed afterwards.
    closed: bool,
    /// Whether the incumbent's bytes are on the device and, on an open storage, the key's one candidate is
    /// still the incumbent.
    incumbent_stored: bool,
    /// Whether the incumbent's slot is `Resident` on the incumbent's incarnation afterwards.
    incumbent_resident: bool,
    /// The conservation judge's verdict afterwards. It requires every index binding to name a live resident
    /// and every live resident without `ABANDONED` to be bound.
    judged: Result<(), Fault>,
    /// The references on the incumbent before and after the publication.
    incumbent_refs: (usize, usize),
    /// Visible objects afterwards.
    visible: u32,
    /// Whether the key's one candidate is the published object, with the new bytes on the device.
    replaced: bool,
}

#[unit_fixture]
/// Publishes a candidate over an incumbent under [`TEN`] with `sample` as the clock's next sample. When
/// `close` is set the cutoff closes after the precheck and before the bracket.
fn publication(close: bool, sample: Option<u64>) -> Seen {
    let storage = ready_with(2, 16, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let k = key(1);
    let incumbent = publish(&storage, &mut dev, &k, &OLD).expect("the incumbent publishes");
    assert_eq!(DEADLINE, u64::MAX, "premise: the incumbent has no deadline");
    drain(&storage);
    let fill = filled(&storage, &mut dev, &k, &NEW);
    ticks(&storage, &[sample]);
    let stable = report(&storage, 0).sequence;
    let refs_before = refs(&storage, incumbent.id());
    if close {
        INTERPOSE_BEFORE_INHIBITION.with(|hook| {
            hook.set(Some(|closed| closed.store(true, Ordering::SeqCst)));
        });
    }
    probe::arm();
    let outcome = fill.publish(&mut dev.volume, TEN, TRIES, &mut budget());
    let log = probe::events();
    INTERPOSE_BEFORE_INHIBITION.with(|hook| hook.set(None));

    let position = |wanted: fn(&Event) -> bool| log.events.iter().position(wanted);
    let odd = position(|event| matches!(event, Event::Inhibit { .. }));
    let sampled_at = position(|event| matches!(event, Event::Sampled { .. }));
    let cutoff_at = position(|event| matches!(event, Event::Cutoff { .. }));
    let sampled = log.events.iter().find_map(|event| match event {
        Event::Sampled { ticks } => Some(*ticks),
        _ => None,
    });
    let cutoff = log.events.iter().find_map(|event| match event {
        Event::Cutoff { closed } => Some(*closed),
        _ => None,
    });
    // The candidate walk refuses on a closed storage, so a closed run reads the incumbent's mapping through
    // its slot state and the conservation judge, which both answer behind a closed cutoff.
    let closed = storage.is_closed();
    let now = if closed {
        None
    } else {
        Some(candidates(&storage, &k))
    };
    let seen = Seen {
        refusal: outcome.as_ref().err().copied(),
        sampled,
        cutoff,
        ordered: !log.overflowed
            && odd.is_some()
            && odd < sampled_at
            && sampled_at < cutoff_at
            && log.events.get(odd.unwrap_or(0))
                == Some(&Event::Inhibit {
                    sequence: stable + 1,
                }),
        moved: report(&storage, 0).sequence - stable,
        closed,
        incumbent_stored: now.as_ref().is_none_or(|now| *now == [incumbent.id()])
            && dev.read(&incumbent) == payload(&k, &OLD),
        incumbent_resident: storage.slot_state(SlotIndex(incumbent.id().slot_index()))
            == Some((SlotState::Resident, incumbent.id().incarnation())),
        judged: judged(&storage),
        incumbent_refs: (refs_before, refs(&storage, incumbent.id())),
        visible: report(&storage, 0).visible as u32,
        replaced: match &outcome {
            Ok(lease) => {
                now.as_ref().is_some_and(|now| *now == [lease.id()])
                    && dev.read(lease) == payload(&k, &NEW)
            }
            Err(_) => false,
        },
    };
    drop(outcome);
    drop(incumbent);
    seen
}

#[unit_fixture]
/// The premises of a run whose cutoff closed inside the bracket with `sample` as the in-bracket sample.
fn closed_inside_the_bracket(seen: &Seen, sample: Option<u64>) {
    assert!(
        seen.ordered,
        "premise: the publisher stored the odd sequence, then sampled, then read the cutoff: {seen:?}"
    );
    assert_eq!(
        (seen.sampled, seen.cutoff, seen.closed),
        (Some(sample), Some(true), true),
        "premise: the bracket took the sample {sample:?} and read the cutoff closed: {seen:?}"
    );
}

#[unit_fixture]
/// What every refused publication leaves: a fresh even sequence, the incumbent stored and resident, and
/// every index binding on a live resident.
fn refused_in_the_bracket(seen: &Seen) {
    assert_eq!(
        seen.moved, 2,
        "a refusal inside the bracket leaves the sequence two higher: {seen:?}"
    );
    assert!(
        seen.incumbent_stored
            && seen.visible == 1
            && seen.incumbent_refs.0 == seen.incumbent_refs.1
            && !seen.replaced,
        "a refusal inside the bracket leaves the incumbent stored: {seen:?}"
    );
    assert!(
        seen.incumbent_resident,
        "a refusal inside the bracket leaves the incumbent's slot resident on its incarnation: {seen:?}"
    );
    assert_eq!(
        seen.judged,
        Ok(()),
        "a refusal inside the bracket leaves the holdings and the index bindings as the conservation \
         judge requires: {seen:?}"
    );
}

/// The cutoff closes inside the bracket while the sample is missing, at the deadline, and past it: the
/// publisher refuses `Closed` each time, not `ClockUnavailable` or `Expired`.
#[test]
fn a_close_inside_the_bracket_refuses_closed_whatever_the_sample() {
    let samples = [None, Some(TEN), Some(TEN + SECOND)];
    let runs = samples.map(|sample| publication(true, sample));
    for (seen, sample) in runs.iter().zip(samples) {
        closed_inside_the_bracket(seen, sample);
    }
    let refusals = runs.each_ref().map(|seen| seen.refusal);
    assert_eq!(
        refusals,
        [Some(FillPublishError::Closed); 3],
        "with a missing sample, a sample at the deadline and a sample past it, the closed cutoff classifies Closed first: {runs:?}"
    );
    for seen in &runs {
        refused_in_the_bracket(seen);
    }
}

/// The sibling: the same close with a live sample refuses `Closed` too.
#[test]
fn a_close_inside_the_bracket_refuses_closed_with_a_live_sample() {
    let sample = Some(TEN - SECOND);
    let seen = publication(true, sample);
    closed_inside_the_bracket(&seen, sample);
    assert_eq!(
        seen.refusal,
        Some(FillPublishError::Closed),
        "a closed cutoff refuses Closed: {seen:?}"
    );
    refused_in_the_bracket(&seen);
}

/// With the cutoff open the sample decides: none refuses `ClockUnavailable`, a sample whose whole seconds
/// equal the deadline's refuses `Expired`, and a sample one second lower publishes.
#[test]
fn an_open_cutoff_leaves_the_verdict_to_the_sample() {
    for (sample, refusal) in [
        (None, FillPublishError::ClockUnavailable),
        (Some(TEN), FillPublishError::Expired),
        (Some(TEN + 7), FillPublishError::Expired),
    ] {
        let seen = publication(false, sample);
        assert!(
            seen.ordered
                && (seen.sampled, seen.cutoff, seen.closed) == (Some(sample), Some(false), false),
            "premise: the bracket took the sample {sample:?} and read the cutoff open: {seen:?}"
        );
        assert_eq!(
            seen.refusal,
            Some(refusal),
            "with the cutoff open the sample {sample:?} decides the refusal: {seen:?}"
        );
        refused_in_the_bracket(&seen);
    }
    for sample in [Some(TEN - SECOND), Some(TEN - SECOND + 7)] {
        let seen = publication(false, sample);
        assert!(
            seen.ordered
                && (seen.sampled, seen.cutoff, seen.closed) == (Some(sample), Some(false), false),
            "premise: the bracket took the sample {sample:?} and read the cutoff open: {seen:?}"
        );
        assert_eq!(
            seen.refusal, None,
            "with the cutoff open a sample one second below the deadline publishes: {seen:?}"
        );
        assert!(
            seen.replaced && seen.moved == 2 && seen.visible == 1,
            "the published candidate replaces the incumbent: {seen:?}"
        );
    }
}
