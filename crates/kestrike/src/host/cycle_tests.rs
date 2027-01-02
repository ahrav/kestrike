//! The cycle's end over the simulated store: a client whose write ended unknown or whose read failed as
//! unavailable carries a tally that ends the cycle, and no other outcome of a request does.

use super::CycleEnd;
use crate::failover::loss::Receipt;
use crate::failover::records::{CoveragePage, ShardRecord, VolumeId, VolumeRecord};
use crate::failover::standbys::{Census, Zone};
use crate::host::Exit;
use crate::net::ownership::Shard;
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::tally_tests::{nonzero, totals};
use crate::storage::store::{
    Client, Key, RecordClass, Refusal, StoreError, Tallied, Tally, Tracked,
};
use crate::storage::store_tests::{UNKNOWN, client, seeded, shard};

/// Fails `count` reads of `key` as unavailable through `owner` and returns what its tally gained over them:
/// that count under the key's record class and nothing else.
#[track_caller]
fn unavailable<R: Tracked>(
    owner: &mut Client<Shared, MemLog>,
    store: &Shared,
    key: Key,
    count: u64,
) -> Tally {
    let before = owner.outcomes();
    for _ in 0..count {
        store.schedule(Arm::Unavailable);
        let failed = owner.read::<R>(key).map(drop);
        assert_eq!(failed, Err(StoreError::Unavailable), "{key:?}");
    }
    let gained = owner.outcomes().since(&before);
    let cell = (RecordClass::of(&key), Tallied::Unavailable, count);
    assert_eq!(nonzero(gained), [cell]);
    gained
}

/// A bump whose outcome is unknown, under a timeout and under a failure reply, each in the arm that commits
/// and in the arm that does not, ends the cycle as unknown, read from the client's own tally behind the call.
/// A page create that ends unknown ends it the same way from a tally that counts under the page class alone,
/// at a count of one and of two.
#[test]
fn a_write_of_unknown_outcome_ends_the_cycle_as_unknown() {
    for arm in UNKNOWN {
        let store = seeded();
        let mut owner = client(&store);
        let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        assert_eq!(CycleEnd::of(&owner.outcomes()), None, "{arm:?}");
        store.schedule(arm);
        assert_eq!(owner.bump(&read).map(drop), Err(StoreError::Unknown));
        assert_eq!(
            CycleEnd::of(&owner.outcomes()),
            Some(CycleEnd::Unknown),
            "{arm:?}"
        );
    }
    let store = seeded();
    let mut owner = client(&store);
    let page = Key::Page(Shard::new(shard().get() + 1).unwrap(), 0);
    for count in [1, 2] {
        store.schedule(Arm::Timeout { commit: false });
        let created = owner
            .create(
                page,
                CoveragePage::empty(crate::storage::store_tests::record().pages),
            )
            .map(drop);
        assert_eq!(created, Err(StoreError::Unknown));
        let cell = (RecordClass::Page, Tallied::Unknown, count);
        assert_eq!(nonzero(owner.outcomes()), [cell]);
        assert_eq!(CycleEnd::of(&owner.outcomes()), Some(CycleEnd::Unknown));
    }
}

/// A read the store fails as unavailable ends the cycle as unavailable under each record class, at a count
/// of one and of two, each read from a gain that counts under that class alone.
#[test]
fn a_read_that_fails_as_unavailable_ends_the_cycle_as_unavailable() {
    let store = seeded();
    let mut owner = client(&store);
    let volume = Key::Volume(VolumeId::new("vol-0f").unwrap());
    for count in [1, 2] {
        let gains = [
            unavailable::<ShardRecord>(&mut owner, &store, Key::Shard(shard()), count),
            unavailable::<VolumeRecord>(&mut owner, &store, volume, count),
            unavailable::<CoveragePage>(&mut owner, &store, Key::Page(shard(), 0), count),
            unavailable::<Census>(&mut owner, &store, Key::Standbys(Zone(3)), count),
            unavailable::<Receipt>(&mut owner, &store, Key::Replacement(shard()), count),
        ];
        for gained in gains {
            assert_eq!(CycleEnd::of(&gained), Some(CycleEnd::Unavailable));
        }
    }
    assert_eq!(CycleEnd::of(&owner.outcomes()), Some(CycleEnd::Unavailable));
}

/// A gain names the end of the requests between its two readings alone. A write that ended unknown ahead of
/// the baseline stands in the client's own tally, which names it, and in no gain over that baseline: the
/// gain names no end until a later read fails as unavailable, and then names that read's end, while the
/// client's own tally still names the write's.
#[test]
fn a_gain_names_no_end_for_a_request_ahead_of_its_baseline() {
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    store.schedule(Arm::Timeout { commit: false });
    assert_eq!(owner.bump(&read).map(drop), Err(StoreError::Unknown));
    let baseline = owner.outcomes();
    assert_eq!(CycleEnd::of(&baseline), Some(CycleEnd::Unknown));
    assert_eq!(CycleEnd::of(&owner.outcomes().since(&baseline)), None);
    store.schedule(Arm::Unavailable);
    let failed = owner.read::<ShardRecord>(Key::Shard(shard())).map(drop);
    assert_eq!(failed, Err(StoreError::Unavailable));
    let gained = owner.outcomes().since(&baseline);
    assert_eq!(CycleEnd::of(&gained), Some(CycleEnd::Unavailable));
    assert_eq!(CycleEnd::of(&owner.outcomes()), Some(CycleEnd::Unknown));
}

/// A client whose requests committed, read no record or were refused by the store's condition carries a
/// tally that ends no cycle: a refusal is an outcome the client knows.
#[test]
fn a_committed_an_absent_and_a_refused_request_end_no_cycle() {
    let store = seeded();
    let (mut owner, mut other) = (client(&store), client(&store));
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let stale = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    owner.bump(&read).unwrap();
    assert!(matches!(
        other.bump(&stale).map(drop),
        Err(StoreError::Refused(Refusal::Condition))
    ));
    let absent = Key::Shard(Shard::new(8).unwrap());
    assert_eq!(
        owner.read::<ShardRecord>(absent).map(drop),
        Err(StoreError::Absent)
    );
    assert!(other.outcomes().total(Tallied::Refused) > 0);
    for outcomes in [owner.outcomes(), other.outcomes(), Tally::default()] {
        assert_eq!(CycleEnd::of(&outcomes), None);
    }
}

/// The rule over each outcome a client tallies, its count held under the shard class: a count of unknown
/// outcomes or of unavailable reads ends the cycle, at one, at two and at the count's limit, and every other
/// outcome alone ends none; the table names each outcome, so a further one does not compile until a row
/// decides it. Unknown stands ahead of unavailable where a tally holds both, under one record
/// class or under two. The exit an end gives a serving turn's hook is a fault that holds that end's own
/// words, stated here letter for letter, a kind that asks for no park.
#[test]
fn each_tallied_outcome_ends_the_cycle_exactly_where_it_is_unknown_or_unavailable() {
    for (at, outcome) in Tallied::ALL.into_iter().enumerate() {
        let expected = match outcome {
            Tallied::Unknown => Some(CycleEnd::Unknown),
            Tallied::Unavailable => Some(CycleEnd::Unavailable),
            Tallied::Refused | Tallied::Log => None,
        };
        for count in [1, 2, u64::MAX] {
            let mut cells = [0; Tallied::ALL.len()];
            cells[at] = count;
            let end = CycleEnd::of(&totals(cells));
            assert_eq!(end, expected, "{outcome:?} at {count}");
        }
    }
    let both = totals([1; Tallied::ALL.len()]);
    assert_eq!(CycleEnd::of(&both), Some(CycleEnd::Unknown));
    let store = seeded();
    let mut owner = client(&store);
    let volume = Key::Volume(VolumeId::new("vol-0f").unwrap());
    unavailable::<VolumeRecord>(&mut owner, &store, volume, 2);
    store.schedule(Arm::Timeout { commit: false });
    let page = Key::Page(Shard::new(shard().get() + 1).unwrap(), 0);
    let created = owner
        .create(
            page,
            CoveragePage::empty(crate::storage::store_tests::record().pages),
        )
        .map(drop);
    assert_eq!(created, Err(StoreError::Unknown));
    let cells = [
        (RecordClass::Volume, Tallied::Unavailable, 2),
        (RecordClass::Page, Tallied::Unknown, 1),
    ];
    assert_eq!(nonzero(owner.outcomes()), cells);
    assert_eq!(CycleEnd::of(&owner.outcomes()), Some(CycleEnd::Unknown));
    let words = [
        (CycleEnd::Unknown, "cycle: a store request ended unknown"),
        (
            CycleEnd::Unavailable,
            "cycle: a store request failed as unavailable",
        ),
    ];
    for (end, words) in words {
        let exit = end.exit();
        assert_eq!(exit, Exit::Fault(words.to_owned()));
        assert!(!exit.parks());
    }
}
