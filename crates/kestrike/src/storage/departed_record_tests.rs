//! A departed record that custody does not name and no follower is
//! joined to is released, any other occupied record retained.
//!
//! The first test upload-grants one fill, joins one follower to it and
//! ends the owner by a recorded failure. A service pass with the follower
//! joined is the judgment: it releases nothing, retains the one record,
//! leaves the record departed and the follower still reads the owner's
//! terminal. The follower then detaches. The next pass releases the record;
//! a further pass releases nothing. The published row's case, where the
//! pass after the last follower also returns the row's right and credit
//! once, is in
//! `join_tests::ready_holds_terminal_read_right_capacity_and_every_claim_returns_once`.
//!
//! The controls run the same steps with no follower joined, for a failed
//! owner and for a published one: the first pass after the owner's end
//! releases the record, and an unjoined publication left no right or credit
//! with its row, so the pass changes neither count.
//!
//! Each run gathers what it saw into plain values, ends the scene, and the
//! test judges the values.

use super::attempt_tests::{departed, records};
use super::fill::Record;
use super::owner::Storage;
use super::publication_tests::{DEADLINE, credits, filled, ready_with, reserved};
use super::publish_tests::{TRIES, budget, key, refs};
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, arena_with};
use super::{AllocationId, FillEnd, FillFailure, FillServiceError, ObserveError, Observed};
use crate::index::ShardIndex;

/// The one shard of the storage.
const SHARD: ShardIndex = ShardIndex(0);

/// A per-fill follower limit the test does not reach.
const FOLLOWERS: u64 = u64::MAX;

/// The failure the first test's owner records.
const FAILURE: FillFailure = FillFailure::DeviceError;

/// One service pass: the records it released and retained or its refusal, the table's records after it, and the published object's count and the engine's reserved credits after it.
#[derive(Debug, PartialEq, Eq)]
struct Pass {
    report: Result<(usize, usize), FillServiceError>,
    records: Vec<Record>,
    counts: Option<(usize, usize)>,
}

/// What one run saw, in the order it happened.
#[derive(Debug)]
struct Seen {
    /// The fill's serial.
    serial: u64,
    /// The table's records, the object's count and the reserved credits after the owner ended, before any pass.
    ended: Pass,
    /// The pass with the follower joined, and what the follower observed after it. `None` in a control.
    joined: Option<(Pass, Result<Observed, ObserveError>)>,
    /// The first pass with no follower joined.
    detached: Pass,
    /// One further pass.
    further: Pass,
}

/// A service pass over `storage`, with the counts of `id` when the test published.
fn pass(storage: &Storage<TestPlatform>, id: Option<AllocationId>) -> Pass {
    let report = storage
        .service_fills(SHARD, TRIES, &mut budget())
        .map(|report| (report.released, report.retained));
    Pass {
        report,
        records: records(storage),
        counts: id.map(|id| (refs(storage, id), credits(storage))),
    }
}

/// The table and the counts with no pass run.
fn still(storage: &Storage<TestPlatform>, id: Option<AllocationId>) -> Pass {
    Pass {
        report: Ok((0, 0)),
        records: records(storage),
        counts: id.map(|id| (refs(storage, id), credits(storage))),
    }
}

/// Upload-grants a fill of one key, joins a follower when `join`, ends the owner by a publication when `publish` and by [`FAILURE`] otherwise, and runs the passes.
fn run(publish: bool, join: bool) -> Seen {
    let storage = ready_with(4, 16, 8);
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&storage, &buffers);
    let k = key(1);
    let body = [1; 20];
    let fill = if publish {
        filled(&storage, &mut dev, &k, &body)
    } else {
        reserved(&storage, &k, &body).unwrap()
    };
    let serial = fill.serial();
    let follower = join.then(|| {
        storage
            .join_fill(&k, FOLLOWERS, TRIES, &mut budget())
            .unwrap()
    });
    let id = if publish {
        let lease = fill
            .publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())
            .unwrap();
        let id = lease.id();
        drop(lease);
        Some(id)
    } else {
        fill.fail(FAILURE);
        None
    };
    let ended = still(&storage, id);
    let joined = follower.map(|follower| {
        let first = pass(&storage, id);
        let observed = follower.observe(TRIES, &mut budget());
        drop(follower);
        (first, observed)
    });
    let detached = pass(&storage, id);
    let further = pass(&storage, id);
    Seen {
        serial,
        ended,
        joined,
        detached,
        further,
    }
}

#[unit_fixture]
/// The table with the fill's record departed, revoked when `published` because a publishing owner clears its record's association with the key, and every other record free.
fn occupied(serial: u64, published: bool) -> Vec<Record> {
    vec![
        departed(serial, published),
        Record::Free,
        Record::Free,
        Record::Free,
    ]
}

#[unit_fixture]
/// The table with every record free.
fn free() -> Vec<Record> {
    vec![Record::Free; 4]
}

/// A failed fill's departed record stays through a pass while its follower is joined and is released by the pass after the follower detaches.
#[test]
fn a_failed_fill_s_record_stays_while_its_follower_is_joined() {
    let seen = run(false, true);
    let (first, observed) = seen.joined.as_ref().unwrap();

    assert_eq!(
        seen.ended.records,
        occupied(seen.serial, false),
        "premise: the failed owner left its record departed: {seen:?}"
    );

    // The judgment.
    assert_eq!(
        first.report,
        Ok((0, 1)),
        "a departed record a follower is joined to is retained, not released: {seen:?}"
    );
    assert_eq!(
        first.records,
        occupied(seen.serial, false),
        "the record is still occupied after the pass: {seen:?}"
    );
    assert_eq!(
        *observed,
        Ok(Observed::Ended(FillEnd::Failed(FAILURE))),
        "the follower still reads the owner's terminal after the pass: {seen:?}"
    );
    assert_eq!(
        (&seen.detached.report, &seen.detached.records),
        (&Ok((1, 0)), &free()),
        "with no follower joined, the next pass releases the departed record: {seen:?}"
    );
    assert_eq!(
        seen.further.report,
        Ok((0, 0)),
        "a further pass releases nothing: {seen:?}"
    );
}

/// The controls: with no follower joined, the first pass after the owner's end releases the record. An unjoined publication left no right or credit with its row, so the pass changes neither count.
#[test]
fn with_no_follower_joined_the_first_pass_releases_the_record() {
    for publish in [false, true] {
        let seen = run(publish, false);
        let counts = publish.then_some((1, 0));

        assert_eq!(
            (&seen.ended.records, seen.ended.counts),
            (&occupied(seen.serial, publish), counts),
            "premise, publish {publish}: the owner left its record departed, and a publication left the anchor alone: {seen:?}"
        );
        assert_eq!(
            (
                &seen.detached.report,
                &seen.detached.records,
                seen.detached.counts
            ),
            (&Ok((1, 0)), &free(), counts),
            "publish {publish}: a departed record no follower is joined to is released: {seen:?}"
        );
        assert_eq!(
            (&seen.further.report, seen.further.counts),
            (&Ok((0, 0)), counts),
            "publish {publish}: a further pass releases nothing: {seen:?}"
        );
    }
}
