//! The cycle's end over the simulated store: a client whose write ended unknown or whose read failed as
//! unavailable carries a tally that ends the cycle, and no other outcome of a request does.

use super::CycleEnd;
use crate::failover::records::{CoveragePage, ShardRecord};
use crate::host::Exit;
use crate::storage::store::sim::Arm;
use crate::storage::store::tally_tests::totals;
use crate::storage::store::{Key, Refusal, StoreError, Tallied, Tally};
use crate::storage::store_tests::{UNKNOWN, client, seeded, shard};

/// A bump whose outcome is unknown, under a timeout and under a failure reply, each in the arm that commits
/// and in the arm that does not, ends the cycle as unknown, read from the client's own tally behind the call.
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
}

/// A read the store fails as unavailable ends the cycle as unavailable, under the record class of a shard
/// record and of a coverage page alike.
#[test]
fn a_read_that_fails_as_unavailable_ends_the_cycle_as_unavailable() {
    let store = seeded();
    let mut owner = client(&store);
    owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    store.schedule(Arm::Unavailable);
    let failed = owner.read::<ShardRecord>(Key::Shard(shard())).map(drop);
    assert_eq!(failed, Err(StoreError::Unavailable));
    assert_eq!(CycleEnd::of(&owner.outcomes()), Some(CycleEnd::Unavailable));
    let mut owner = client(&store);
    store.schedule(Arm::Unavailable);
    let failed = owner.read::<CoveragePage>(Key::Page(shard(), 0)).map(drop);
    assert_eq!(failed, Err(StoreError::Unavailable));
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
    let absent = Key::Shard(crate::net::ownership::Shard::new(8).unwrap());
    assert_eq!(
        owner.read::<ShardRecord>(absent).map(drop),
        Err(StoreError::Absent)
    );
    assert!(other.outcomes().total(Tallied::Refused) > 0);
    for outcomes in [owner.outcomes(), other.outcomes(), Tally::default()] {
        assert_eq!(CycleEnd::of(&outcomes), None);
    }
}

/// The rule over each cell of a tally: a count of unknown outcomes or of unavailable reads ends the cycle,
/// unknown ahead of unavailable where a tally holds both, and every other cell alone ends none. The exit an
/// end gives a serving turn's hook is a fault that holds the end's words, a kind that asks for no park.
#[test]
fn each_tallied_outcome_ends_the_cycle_exactly_where_it_is_unknown_or_unavailable() {
    for (at, outcome) in Tallied::ALL.into_iter().enumerate() {
        let mut cells = [0; Tallied::ALL.len()];
        cells[at] = 1;
        let expected = match outcome {
            Tallied::Unknown => Some(CycleEnd::Unknown),
            Tallied::Unavailable => Some(CycleEnd::Unavailable),
            _ => None,
        };
        assert_eq!(CycleEnd::of(&totals(cells)), expected, "{outcome:?}");
    }
    let both = totals([1; Tallied::ALL.len()]);
    assert_eq!(CycleEnd::of(&both), Some(CycleEnd::Unknown));
    for end in [CycleEnd::Unknown, CycleEnd::Unavailable] {
        let exit = end.exit();
        assert_eq!(exit, Exit::Fault(end.to_string()));
        assert!(!exit.parks());
    }
}
