//! Why a key was not invalidated: no mapping, association or count changed; a failed gate
//! try counts in the telemetry; only the late `Closed` and `History` move the sequence, each by one empty
//! step in a serving shard; and the call is not an acknowledgement.
//!
//! Every test runs one scene: one shard of capacity 8 with a two-record fill table, one key with a
//! published resident and a current fill attempt of serial 1. The scene makes three invalidations of that
//! key and reads the shard after each:
//!
//! 1. With the shard gate held, so the call refuses `Contended` before the inhibition.
//! 2. After `fault`. In the `History` case the fault requires the tenure's suffix while its log is
//!    unopened, so the removal's record is refused inside the bracket.
//! 3. The same call again, with nothing changed between.
//!
//! What is read after each call: the shard's sequence, its visible count, its free overflow buckets and its
//! failed gate tries from the shard report, the allocations a reader's snapshot finds under the key, and the
//! fill table's records. The expected values are written out from the property: a `History` refusal leaves
//! the resident found, `visible` at 1 and the record live with serial 1, and moves the sequence by 2, one
//! empty step; a `Contended` refusal moves nothing but the failed-try count, by the two tries the call was
//! allowed. The control runs the same scene with no fault: the second call ends the mapping and revokes the
//! attempt in one step, and the third finds nothing and commits its own step.
//!
//! Each test reads its observations into a value, lets the attempt and the storage go, and then asserts,
//! so a failure ends in the test's own result line.

use super::attempt_tests::{begin, gate, invalidate, live, ready, records, revoked};
use super::fill::Record;
use super::publish_tests::{RETRIES, TRIES, budget, completed, key, report, resolved};
use super::test_platform::TestPlatform;
use super::{AllocationId, InvalidateError, Storage};

/// What the shard and a reader show for the scene's key.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    /// The shard's sequence less its value before the first invalidation.
    sequence_moved: u64,
    visible: usize,
    /// Free overflow buckets less their count before the first invalidation.
    overflow_returned: usize,
    /// Failed gate tries less their count before the first invalidation.
    failed_tries: usize,
    /// The allocations a snapshot of the key names, `None` when no attempt found a stable sequence.
    mapped: Option<Vec<AllocationId>>,
    records: Vec<Record>,
}

/// One invalidation as its caller sees it: the refusal, or what the acknowledgement names.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    Refused(InvalidateError),
    Ended {
        removed: Option<AllocationId>,
        revoked: Option<u64>,
    },
}

/// The scene's three invalidations and what was read after each.
#[derive(Debug)]
struct Observed {
    resident: AllocationId,
    start: Seen,
    gate_held: (Call, Seen),
    after_fault: (Call, Seen),
    again: (Call, Seen),
    /// The sequence value the second and third calls returned, less the value before the first
    /// invalidation; `None` for a refusal.
    committed: [Option<u64>; 2],
}

/// The allocations a reader's snapshot finds under `key`.
fn mapped(storage: &Storage<TestPlatform>, key: &crate::index::Key) -> Option<Vec<AllocationId>> {
    let mut reader = storage.register().unwrap();
    let mut protected = reader.enter().unwrap();
    let found = protected.snapshot(key, RETRIES, &mut budget()).unwrap()?;
    Some(found.iter().map(|c| resolved(storage, c)).collect())
}

fn observe(fault: impl FnOnce(&Storage<TestPlatform>)) -> Observed {
    let storage = ready(2);
    let named = key(5);
    let resident = completed(&storage, named)
        .publish(TRIES, &mut budget())
        .unwrap();
    let attempt = begin(&storage, &named).unwrap();
    let base = report(&storage, 0);
    let seen = || {
        let now = report(&storage, 0);
        Seen {
            sequence_moved: now.sequence.wrapping_sub(base.sequence),
            visible: now.visible,
            overflow_returned: now.free_overflow.wrapping_sub(base.free_overflow),
            failed_tries: now.failed_tries.wrapping_sub(base.failed_tries),
            mapped: mapped(&storage, &named),
            records: records(&storage),
        }
    };
    let call = || match invalidate(&storage, &named) {
        Err(refusal) => (Call::Refused(refusal), None),
        Ok(ended) => (
            Call::Ended {
                removed: ended.removed.map(|(id, _)| id),
                revoked: ended.revoked,
            },
            Some(ended.sequence.wrapping_sub(base.sequence)),
        ),
    };
    let start = seen();

    let held = gate(&storage).try_lock().unwrap();
    let (refused, _) = call();
    held.release();
    let gate_held = (refused, seen());

    fault(&storage);
    let (second, second_sequence) = call();
    let after_fault = (second, seen());
    let (third, third_sequence) = call();
    let again = (third, seen());

    drop(attempt);
    drop(storage);
    Observed {
        resident,
        start,
        gate_held,
        after_fault,
        again,
        committed: [second_sequence, third_sequence],
    }
}

#[unit_fixture]
/// The scene before any invalidation: the resident mapped and counted, the attempt's record live.
fn untouched(resident: AllocationId) -> Seen {
    Seen {
        sequence_moved: 0,
        visible: 1,
        overflow_returned: 0,
        failed_tries: 0,
        mapped: Some(vec![resident]),
        records: vec![live(1), Record::Free],
    }
}

#[unit_fixture]
fn history_refused() -> Observed {
    observe(|storage| {
        storage.with_suffix(|log| log.require()).unwrap();
    })
}

/// The refusal is `History`, the snapshot still finds the resident, `visible` and
/// the attempt's record are unchanged, and the sequence is the earlier even value plus 2.
#[test]
fn a_history_refusal_keeps_the_mapping_the_count_and_the_record_and_moves_one_empty_step() {
    let observed = history_refused();
    let resident = observed.resident;
    assert_eq!(observed.start, untouched(resident));
    assert_eq!(
        observed.after_fault,
        (
            Call::Refused(InvalidateError::History),
            Seen {
                sequence_moved: 2,
                failed_tries: TRIES,
                ..untouched(resident)
            }
        )
    );
    assert_eq!(observed.committed[0], None);
}

/// A second refused call is a first call again: one more empty step, and still nothing ended.
#[test]
fn a_repeated_history_refusal_moves_one_more_empty_step_and_still_ends_nothing() {
    let observed = history_refused();
    let resident = observed.resident;
    assert_eq!(
        observed.again,
        (
            Call::Refused(InvalidateError::History),
            Seen {
                sequence_moved: 4,
                failed_tries: TRIES,
                ..untouched(resident)
            }
        )
    );
    assert_eq!(observed.committed, [None, None]);
}

/// The refusal before the inhibition, in the same scene: a held shard gate refuses `Contended`, which
/// leaves the sequence, the mapping and the record where they were and counts each failed gate try.
#[test]
fn a_contended_refusal_before_the_inhibition_moves_nothing_but_the_failed_try_count() {
    for observed in [history_refused(), observe(|_| ())] {
        let resident = observed.resident;
        assert_eq!(
            observed.gate_held,
            (
                Call::Refused(InvalidateError::Contended),
                Seen {
                    failed_tries: TRIES,
                    ..untouched(resident)
                }
            )
        );
    }
}

/// The control: the same scene's second call ends the mapping and revokes the attempt
/// in one step, and the third call finds neither and commits its own step.
#[test]
fn without_a_required_suffix_the_same_invalidation_ends_the_mapping_and_revokes_the_attempt() {
    let observed = observe(|_| ());
    let resident = observed.resident;
    assert_eq!(observed.start, untouched(resident));
    let ended = Seen {
        sequence_moved: 2,
        visible: 0,
        overflow_returned: 0,
        failed_tries: TRIES,
        mapped: Some(vec![]),
        records: vec![revoked(1), Record::Free],
    };
    assert_eq!(
        observed.after_fault,
        (
            Call::Ended {
                removed: Some(resident),
                revoked: Some(1),
            },
            ended.clone()
        )
    );
    assert_eq!(
        observed.again,
        (
            Call::Ended {
                removed: None,
                revoked: None,
            },
            Seen {
                sequence_moved: 4,
                ..ended
            }
        )
    );
    assert_eq!(observed.committed, [Some(2), Some(4)]);
}
