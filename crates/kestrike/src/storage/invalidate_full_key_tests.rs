//! Invalidating a key revokes only that key's fill attempt: the fill-table search compares the full key.
//!
//! Every test runs a one-shard storage with two fill records over the heap platform, under a hasher seam that
//! gives two unequal keys, A and B, one fingerprint (`publish_tests::install_seam` with `one_fingerprint`). It
//! begins the fill attempts the case names, invalidates one key through `Storage::invalidate`, and reads the
//! acknowledgement, the table's state words (`attempt_tests::records`) and the answer to a second
//! `begin_fill` of the other key.
//!
//! The expected values come from the protocol's rules, never from the storage: a fresh table grants serial 1
//! to its first attempt in record zero and serial 2 to its second in record one; an invalidation revokes the
//! current attempt of the key it names and no other; a key whose association is current is refused
//! `InProgress`.
//!
//! - B alone holds an attempt and A is invalidated: nothing is revoked, B's record stays live and B is still
//!   refused `InProgress`.
//! - Both keys hold attempts and the key granted first is invalidated: its serial alone is revoked, and the
//!   key granted second stays current.
//! - Both keys hold attempts and the key granted last is invalidated: its serial alone is revoked. This
//!   case runs the same steps as the one before it and names the other key.
//! - A resident is published under B and A is invalidated: the acknowledgement's `removed` names that
//!   resident and nothing is revoked. A mapping is matched by fingerprint alone; only the fill-table search
//!   is by full key.
//!
//! Each case runs over two key pairs: one whose keys differ in the last byte alone and one whose keys differ
//! in the first byte and the last, so only a comparison of all 32 bytes separates each pair. Each run reads
//! what it saw into plain values and lets the attempts and the storage go before a test asserts, so a
//! failure ends in the test's own result line.

use super::attempt::BeginError;
use super::attempt_tests::{begin, invalidate, live, ready, records, revoked};
use super::fill::Record;
use super::publish_tests::{TRIES, budget, completed, install_seam, key, one_fingerprint};
use super::{AllocationId, InvalidateError};
use crate::index::Key;

/// One of the two keys that share a fingerprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    A,
    B,
}

/// The steps of one case.
#[derive(Debug, Clone, Copy)]
struct Case {
    /// The keys whose fill attempts begin, in grant order.
    grants: &'static [Who],
    /// Whether a resident is published under B before the invalidation.
    resident_under_b: bool,
    /// The key the invalidation names.
    invalidated: Who,
    /// The key whose fill is begun again after the invalidation, if any.
    probe: Option<Who>,
}

/// What one run of a case showed.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The serial of each attempt, in grant order.
    granted: Vec<u64>,
    /// The acknowledgement's revoked serial and removed identity, or the refusal.
    acknowledged: Result<(Option<u64>, Option<AllocationId>), InvalidateError>,
    /// The identity of the resident published under B, when the case publishes one.
    resident: Option<AllocationId>,
    /// The fill table's records after the invalidation, before any attempt ends.
    records: Vec<Record>,
    /// The serial granted to the probe's second `begin_fill`, or its refusal.
    again: Option<Result<u64, BeginError>>,
}

#[unit_fixture]
/// The two key pairs, each with a name for the assertion messages. The first pair differs in the last byte
/// alone; the second differs in the first byte, within one high nibble, and in the last.
fn pairs() -> [(&'static str, Key, Key); 2] {
    let a = key(0x10);
    let mut last_byte = a;
    last_byte[31] ^= 1;
    [
        ("keys differing in the last byte", a, last_byte),
        ("keys differing in the first and last bytes", a, key(0x11)),
    ]
}

/// Runs `case` over the keys `a` and `b` in a storage whose seam gives them one fingerprint. An `Err` names a
/// premise that did not form.
fn run(a: Key, b: Key, case: Case) -> Result<Seen, String> {
    let mut storage = ready(2);
    install_seam(&mut storage, one_fingerprint);
    let storage = storage;
    let of = |who: Who| match who {
        Who::A => &a,
        Who::B => &b,
    };
    if a == b {
        return Err("premise: the two keys are unequal".into());
    }
    let fingerprint = |k: &Key| storage.route(k).map(|route| route.fingerprint());
    if fingerprint(&a).is_none() || fingerprint(&a) != fingerprint(&b) {
        return Err("premise: the two keys have one fingerprint".into());
    }

    let mut attempts = Vec::new();
    for &who in case.grants {
        match begin(&storage, of(who)) {
            Ok(attempt) => attempts.push(attempt),
            Err(error) => {
                return Err(format!(
                    "premise: {who:?}'s attempt is granted, not {error:?}"
                ));
            }
        }
    }
    let granted = attempts.iter().map(|attempt| attempt.serial()).collect();
    let resident = if case.resident_under_b {
        match completed(&storage, b).publish(TRIES, &mut budget()) {
            Ok(id) => Some(id),
            Err((_, error)) => {
                return Err(format!("premise: B's object is published, not {error:?}"));
            }
        }
    } else {
        None
    };

    let acknowledged = invalidate(&storage, of(case.invalidated))
        .map(|ended| (ended.revoked, ended.removed.map(|(id, _)| id)));
    let records = records(&storage);
    // A granted probe ends at once, so it holds no record when the case's own attempts end.
    let again = case
        .probe
        .map(|who| begin(&storage, of(who)).map(|attempt| attempt.serial()));

    drop(attempts);
    drop(storage);
    Ok(Seen {
        granted,
        acknowledged,
        resident,
        records,
        again,
    })
}

#[unit_fixture]
/// Runs `case` over both key pairs and returns what each showed, with the pair's name.
fn run_pairs(case: Case) -> Vec<(&'static str, Seen)> {
    pairs()
        .into_iter()
        .map(|(name, a, b)| {
            let seen = run(a, b, case).unwrap_or_else(|premise| panic!("{name}: {premise}"));
            (name, seen)
        })
        .collect()
}

/// A has no attempt of its own, so its invalidation revokes nothing: the attempt of B, whose fingerprint
/// equals A's, stays live and associated, and B is still refused `InProgress`.
#[test]
fn invalidating_a_key_with_no_attempt_leaves_the_colliding_keys_attempt_current() {
    let case = Case {
        grants: &[Who::B],
        resident_under_b: false,
        invalidated: Who::A,
        probe: Some(Who::B),
    };
    for (name, seen) in run_pairs(case) {
        assert_eq!(
            seen,
            Seen {
                granted: vec![1],
                acknowledged: Ok((None, None)),
                resident: None,
                records: vec![live(1), Record::Free],
                again: Some(Err(BeginError::InProgress)),
            },
            "{name}: invalidating A, which holds no attempt, while B holds serial 1"
        );
    }
}

/// Both keys hold attempts and the one granted first is invalidated: only its serial is revoked, and the
/// key granted second keeps its association.
#[test]
fn invalidating_the_key_granted_first_revokes_only_its_own_serial() {
    let case = Case {
        grants: &[Who::A, Who::B],
        resident_under_b: false,
        invalidated: Who::A,
        probe: Some(Who::B),
    };
    for (name, seen) in run_pairs(case) {
        assert_eq!(
            seen,
            Seen {
                granted: vec![1, 2],
                acknowledged: Ok((Some(1), None)),
                resident: None,
                records: vec![revoked(1), live(2)],
                again: Some(Err(BeginError::InProgress)),
            },
            "{name}: invalidating A, granted serial 1, while B holds serial 2"
        );
    }
}

/// The same steps with the key granted last invalidated: only its serial is revoked, and the key granted
/// first keeps its association.
#[test]
fn invalidating_the_key_granted_last_revokes_only_its_own_serial() {
    let case = Case {
        grants: &[Who::A, Who::B],
        resident_under_b: false,
        invalidated: Who::B,
        probe: Some(Who::A),
    };
    for (name, seen) in run_pairs(case) {
        assert_eq!(
            seen,
            Seen {
                granted: vec![1, 2],
                acknowledged: Ok((Some(2), None)),
                resident: None,
                records: vec![live(1), revoked(2)],
                again: Some(Err(BeginError::InProgress)),
            },
            "{name}: invalidating B, granted serial 2, while A holds serial 1"
        );
    }
}

/// A mapping is matched by fingerprint alone: invalidating A ends the mapping of the resident published
/// under B and names it in `removed`. No key holds an attempt, so nothing is revoked.
#[test]
fn invalidating_a_key_removes_the_resident_published_under_the_colliding_key() {
    let case = Case {
        grants: &[],
        resident_under_b: true,
        invalidated: Who::A,
        probe: None,
    };
    for (name, seen) in run_pairs(case) {
        assert!(
            seen.resident.is_some(),
            "{name}: the case publishes a resident under B"
        );
        assert_eq!(
            seen,
            Seen {
                granted: vec![],
                acknowledged: Ok((None, seen.resident)),
                resident: seen.resident,
                records: vec![Record::Free, Record::Free],
                again: None,
            },
            "{name}: invalidating A while a resident is mapped under B's equal fingerprint"
        );
    }
}
