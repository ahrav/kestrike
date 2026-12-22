//! A lookup whose candidate fails a check on the slot's lifetime word.
//!
//! A candidate that fails a check before the fingerprint is a malformed table or a stale copy
//! that protection excludes, and the call fails closed as `Contended` after reading only the lifetime word,
//! before any other record field is read.
//!
//! The scenario publishes one object, so the key's index pair names its slot at the incarnation the slot's
//! lifetime word carries. It then plants one fault in that word under an unchanged shard sequence: other
//! incarnation bits than the pair's, a zero count, or a reserved bit. A registered lookup of the key must end
//! `Contended`, counted once as a rejection before access, with no clock sample, no lease credit, no coordination
//! attempt and the word as planted, and never `Missing`. The sibling steps run in the same storage with the word
//! put back: the same lookup returns the lease of the published object, and a lookup of a key with no pair
//! returns `Missing`.
//!
//! The coordination attempts are what show where the call stopped. A lookup that read on to the record's
//! fingerprint would reach the reservation, which pays for a credit attempt and a right attempt before the retain
//! refuses a word with a zero count or a reserved bit; that call also ends `Contended` with one rejection, no
//! sample, no credit and the word as planted. A call that stops at the lifetime word pays for none.
//!
//! Each run decides its answers into values, puts the word back and ends the registration and the storage
//! before any assertion.

use super::lookup::{LookupError, REJECTED_BEFORE_ACCESS};
use super::lookup_tests::{body, key, publish, ready, reserved, samples, ticks};
use super::owner::Storage;
use super::publish_tests::{RETRIES, budget};
use super::test_platform::TestPlatform;
use super::word::{self, REF, RESERVED, VISITED};
use super::{AllocationId, Registration};
use crate::index::Key;

/// A deadline 100 seconds into the engine's nanosecond timeline, far past the one clock sample the scenario gives.
const DEADLINE: u64 = 100 * 1_000_000_000;
/// The byte of the published key.
const PUBLISHED: u8 = 0x61;
/// The byte of a key nothing is published under.
const ABSENT: u8 = 0x62;

#[unit_fixture]
/// The slot word with other incarnation bits than the pair copied.
fn another_incarnation(word: u64) -> u64 {
    word ^ 1
}

#[unit_fixture]
/// The slot word with a zero count.
fn zero_count(word: u64) -> u64 {
    word & (REF - 1)
}

#[unit_fixture]
/// The slot word with its lowest reserved bit set.
fn reserved_bit(word: u64) -> u64 {
    word | (RESERVED & RESERVED.wrapping_neg())
}

/// What one lookup did: its answer, what it added to the rejections before access and to the clock samples, and
/// the coordination attempts its budget counted, with the lease credits and the slot word read after it returned.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    answer: Result<AllocationId, LookupError>,
    rejections: usize,
    samples: usize,
    reserved: usize,
    word: u64,
    /// The credit and right reservation attempts the lookup paid for.
    attempts: usize,
}

/// One run: the published identity, the slot word before and after the fault was planted, and the three lookups.
#[derive(Debug)]
struct Run {
    id: AllocationId,
    original: u64,
    planted: u64,
    /// The lookup of the published key over the planted word.
    faulted: Seen,
    /// The same lookup once the word is put back.
    restored: Seen,
    /// The lookup of the key with no pair.
    absent: Seen,
}

fn rejected() -> usize {
    REJECTED_BEFORE_ACCESS.with(std::cell::Cell::get)
}

/// One registered lookup of `key`, with a lease it returns dropped before the ledgers are read.
fn seen(
    storage: &Storage<TestPlatform>,
    reader: &mut Registration<'_, TestPlatform>,
    key: &Key,
    slot: usize,
) -> Seen {
    let (rejections, taken) = (rejected(), samples(storage));
    let mut spent = budget();
    let answer = reader
        .lookup(key, RETRIES, &mut spent)
        .map(|lease| lease.id());
    Seen {
        answer,
        rejections: rejected() - rejections,
        samples: samples(storage) - taken,
        reserved: reserved(storage),
        word: storage.live_pool().unwrap().word(slot),
        attempts: spent.counters().coordination_attempts,
    }
}

/// Publishes one object, plants `fault` in its slot word, looks the key up, puts the word back, and runs the two
/// sibling lookups. The registration and the storage have ended when it returns, and it asserts nothing about
/// the answers.
fn run(fault: fn(u64) -> u64) -> Run {
    let storage = ready(8);
    let id = publish(&storage, key(PUBLISHED), DEADLINE, &body(PUBLISHED));
    ticks(&storage, &[Some(1)]);
    let slot = id.slot_index();
    let mut reader = storage.register().unwrap();
    let live = storage.live_pool().unwrap();
    let original = live.word(slot);
    live.edit_word(slot, fault);
    let planted = live.word(slot);
    let faulted = seen(&storage, &mut reader, &key(PUBLISHED), slot);
    live.edit_word(slot, move |_| original);
    let restored = seen(&storage, &mut reader, &key(PUBLISHED), slot);
    let absent = seen(&storage, &mut reader, &key(ABSENT), slot);
    drop(reader);
    drop(storage);
    Run {
        id,
        original,
        planted,
        faulted,
        restored,
        absent,
    }
}

#[unit_fixture]
/// The premises every run shares: the published word was a well-formed word with a count at the pair's
/// incarnation, and the fault changed it.
fn premises(run: &Run) {
    assert!(
        word::refs(run.original) > 0 && word::well_formed(run.original),
        "premise: the published word is well formed and counted: {run:?}"
    );
    assert_eq!(
        word::incarnation(run.original),
        run.id.incarnation(),
        "premise: the published word carries the pair's incarnation: {run:?}"
    );
    assert_ne!(
        run.planted, run.original,
        "premise: the fault changed the word: {run:?}"
    );
}

#[unit_fixture]
/// Over the planted word: the lookup ends `Contended`, never `Missing`, counted once as a rejection
/// before access, with no clock sample, no lease credit, no coordination attempt and the word as planted.
fn refused_contended(run: &Run) {
    assert_eq!(
        run.faulted,
        Seen {
            answer: Err(LookupError::Contended),
            rejections: 1,
            samples: 0,
            reserved: 0,
            word: run.planted,
            attempts: 0,
        },
        "a candidate that fails a check before the fingerprint ends the call Contended: {run:?}"
    );
}

#[unit_fixture]
/// The siblings of a run: over the word put back the same lookup returns the published object's lease on one
/// clock sample with no rejection, leaving the word as published but for the visited bit a hit's retain sets;
/// and the key with no pair is `Missing` with no rejection, no sample, no coordination attempt and the word as
/// the hit left it. The hit's attempts are the premise of the zero the planted word must show: a lookup that
/// reaches the reservation pays for at least one, and for more when a weak exchange fails spuriously.
fn siblings(run: &Run) {
    assert_eq!(
        (
            run.restored.answer,
            run.restored.rejections,
            run.restored.samples,
            run.restored.reserved,
            run.restored.word,
        ),
        (Ok(run.id), 0, 1, 0, run.original | VISITED),
        "over the untouched word the lookup returns the lease: {run:?}"
    );
    assert!(
        run.restored.attempts > 0,
        "premise: a lookup that reaches the reservation pays for a coordination attempt: {run:?}"
    );
    assert_eq!(
        run.absent,
        Seen {
            answer: Err(LookupError::Missing),
            rejections: 0,
            samples: 0,
            reserved: 0,
            word: run.restored.word,
            attempts: 0,
        },
        "a key with no pair in the chain is Missing: {run:?}"
    );
}

#[test]
fn a_word_of_another_incarnation_than_the_pairs_ends_the_lookup_contended() {
    let run = run(another_incarnation);
    premises(&run);
    assert_ne!(
        word::incarnation(run.planted),
        run.id.incarnation(),
        "premise: the planted word carries other incarnation bits than the pair: {run:?}"
    );
    refused_contended(&run);
    siblings(&run);
}

#[test]
fn a_word_with_a_zero_count_ends_the_lookup_contended() {
    let run = run(zero_count);
    premises(&run);
    assert_eq!(
        (word::refs(run.planted), word::incarnation(run.planted)),
        (0, run.id.incarnation()),
        "premise: the planted word has a zero count at the pair's incarnation: {run:?}"
    );
    refused_contended(&run);
    siblings(&run);
}

#[test]
fn a_word_with_a_reserved_bit_ends_the_lookup_contended() {
    let run = run(reserved_bit);
    premises(&run);
    assert!(
        !word::well_formed(run.planted)
            && word::refs(run.planted) > 0
            && word::incarnation(run.planted) == run.id.incarnation(),
        "premise: the planted word has a reserved bit, a count and the pair's incarnation: {run:?}"
    );
    refused_contended(&run);
    siblings(&run);
}

/// The sibling with no fault: the same steps with the word left as published. Every lookup of the published key
/// returns its lease, nothing is rejected before access, and the key with no pair is `Missing`.
#[test]
fn an_untouched_word_returns_the_lease_and_an_absent_key_is_missing() {
    let run = run(|word| word);
    assert!(
        word::refs(run.original) > 0 && word::well_formed(run.original),
        "premise: the published word is well formed and counted: {run:?}"
    );
    assert_eq!(
        run.planted, run.original,
        "premise: no fault was planted: {run:?}"
    );
    assert_eq!(
        (
            run.faulted.answer,
            run.faulted.rejections,
            run.faulted.samples,
            run.faulted.reserved,
            run.faulted.word,
        ),
        (Ok(run.id), 0, 1, 0, run.original | VISITED),
        "over the untouched word the lookup returns the lease: {run:?}"
    );
    siblings(&run);
}
