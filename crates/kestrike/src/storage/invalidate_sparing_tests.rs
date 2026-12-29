//! `Storage::invalidate_sparing` judges the resident and the key's current fill attempt each by its own cache
//! version.

use std::cell::RefCell;

use super::attempt::BeginError;
use super::attempt_tests::{live, ready, records, revoked};
use super::fill::Record;
use super::publish_tests::{TRIES, budget, key};
use super::tables::Naming;
use super::{AllocationId, CacheVersion};
use crate::storage::{Storage, test_platform::TestPlatform};

const HIGH: u64 = 5;

fn resident(storage: &Storage<TestPlatform>, name: u8, version: u64) -> AllocationId {
    let mut allocation = storage.reserve(Some(4), Some(20), &mut budget()).unwrap();
    allocation.mark_written();
    let naming = Naming {
        session: super::volume_fixture::SESSION,
        version,
    };
    let Ok(completed) = allocation.complete_under(key(name), u64::MAX, naming, &mut budget())
    else {
        panic!("a completed owner");
    };
    completed.publish(TRIES, &mut budget()).ok().unwrap()
}

#[derive(Debug, PartialEq, Eq)]
struct Seen {
    removed: bool,
    left_mapped: bool,
    revoked: Option<u64>,
    records: Vec<Record>,
    asked: Vec<u64>,
    begin_in_progress: bool,
}

fn run(at: Option<u64>, attempt: Option<u64>) -> Seen {
    let storage = ready(2);
    let published = at.map(|version| resident(&storage, 1, version));
    let begun = attempt.map(|version| {
        storage
            .begin_fill(&key(1), CacheVersion(version), TRIES, &mut budget())
            .unwrap()
    });
    let asked = RefCell::new(Vec::new());
    let spares = |version: CacheVersion| {
        asked.borrow_mut().push(version.0);
        version.0 > HIGH
    };
    let ended = storage
        .invalidate_sparing(&key(1), spares, TRIES, &mut budget())
        .unwrap();
    let table = records(&storage);
    let again = storage.begin_fill(&key(1), CacheVersion(9), TRIES, &mut budget());
    let begin_in_progress = matches!(again, Err(BeginError::InProgress));
    drop(again);
    // `Storage::invalidate` removes the key's resident regardless of version, so `later.removed` reveals whether `invalidate_sparing` spared it.
    let later = storage.invalidate(&key(1), TRIES, &mut budget()).unwrap();
    let mut asked = asked.into_inner();
    asked.sort_unstable();
    let seen = Seen {
        removed: published.is_some() && ended.removed.map(|(id, _)| id) == published,
        left_mapped: published.is_some() && later.removed.map(|(id, _)| id) == published,
        revoked: ended.revoked,
        records: table,
        asked,
        begin_in_progress,
    };
    drop(begun);
    seen
}

#[test]
fn a_resident_above_the_bound_stays_and_one_at_or_below_it_is_removed() {
    for (version, stays) in [(7, true), (6, true), (5, false), (3, false), (0, false)] {
        let seen = run(Some(version), None);
        assert_eq!(
            (seen.removed, seen.left_mapped, seen.asked),
            (!stays, stays, vec![version]),
            "a resident at version {version}"
        );
    }
}

#[test]
fn an_attempt_above_the_bound_stays_and_one_at_or_below_it_is_revoked() {
    for (version, stays) in [(7, true), (6, true), (5, false), (3, false), (0, false)] {
        let seen = run(None, Some(version));
        let (serial, record) = if stays {
            (None, live(1))
        } else {
            (Some(1), revoked(1))
        };
        assert_eq!(
            (
                seen.revoked,
                &seen.records[0],
                seen.begin_in_progress,
                seen.asked
            ),
            (serial, &record, stays, vec![version]),
            "an attempt at version {version}"
        );
    }
}

#[test]
fn a_resident_and_an_attempt_are_judged_each_by_its_own_version() {
    let low_resident = run(Some(3), Some(8));
    assert_eq!(
        (
            low_resident.removed,
            low_resident.left_mapped,
            low_resident.revoked,
            &low_resident.records[0],
            low_resident.asked
        ),
        (true, false, None, &live(1), vec![3, 8])
    );
    let low_attempt = run(Some(8), Some(3));
    assert_eq!(
        (
            low_attempt.removed,
            low_attempt.left_mapped,
            low_attempt.revoked,
            &low_attempt.records[0],
            low_attempt.asked
        ),
        (false, true, Some(1), &revoked(1), vec![3, 8])
    );
    let both_above = run(Some(8), Some(9));
    assert_eq!(
        (
            both_above.removed,
            both_above.left_mapped,
            both_above.revoked
        ),
        (false, true, None)
    );
    let both_below = run(Some(2), Some(4));
    assert_eq!(
        (
            both_below.removed,
            both_below.left_mapped,
            both_below.revoked
        ),
        (true, false, Some(1))
    );
}

#[test]
fn a_call_that_spares_the_resident_and_the_attempt_commits_its_step() {
    let storage = ready(2);
    resident(&storage, 1, 8);
    let begun = storage
        .begin_fill(&key(1), CacheVersion(9), TRIES, &mut budget())
        .unwrap();
    let above = |version: CacheVersion| version.0 > HIGH;
    let call = |storage: &Storage<TestPlatform>| {
        storage
            .invalidate_sparing(&key(1), above, TRIES, &mut budget())
            .unwrap()
    };
    let (first, second) = (call(&storage), call(&storage));
    assert_eq!((first.removed, first.revoked), (None, None));
    assert_eq!(second.sequence, first.sequence + 2);
    drop(begun);
}
