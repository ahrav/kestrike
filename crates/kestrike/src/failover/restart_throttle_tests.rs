//! NoEpochReuse under a throttled store: a restart takes its session from the acknowledged commit of one bump. The
//! store may receive that bump more than once, as the same write at the version of the step-1 read.

use super::tests::{Card, FULL, restart, sample, shard_record, store, volume_record};
use super::{Check, Refused};
use crate::failover::records::{NamedCheckpoint, ShardRecord};
use crate::failover::retire::Target;
use crate::storage::store::sim::{Arm, Asking, MemLog, Shared};
use crate::storage::store::{Ask, Client, Key, StoreError, Write};
use crate::storage::store_tests::{shard, stored};

/// A record at `E = 4` that names a checkpoint, so the restart's one shard-record write is its bump.
fn named() -> ShardRecord {
    ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session: crate::net::ownership::session_of(shard_record(4).generation.get() as u32, 4),
            capture: 3,
            units: 2,
        }),
        ..shard_record(4)
    }
}

fn clocked(record: ShardRecord) -> (Shared, Asking, Client<Asking, MemLog>) {
    let store = store(record, volume_record());
    let asking = Asking::over(&store).clocked();
    let client = Client::open(asking.clone(), MemLog::default()).unwrap();
    (store, asking, client)
}

fn commits(store: &Shared) -> usize {
    store.0.borrow().commit_count(&Key::Shard(shard()))
}

fn asks(asking: &Asking) -> Vec<Ask> {
    let asks = asking.asks.borrow();
    asks.iter().map(|&(_, ask, _)| ask).collect()
}

fn bump_of(record: &ShardRecord, store: &Shared) -> Write {
    use crate::failover::records::Record;
    let bumped = ShardRecord {
        attempts: record.attempts + 1,
        ..*record
    };
    Write::Exact {
        expect: stored(store).0,
        value: bumped.encode(),
    }
}

#[test]
fn a_restart_whose_bump_is_answered_throttled_once_takes_its_tenure() {
    let record = named();
    let (store, asking, mut client) = clocked(record);
    let (seeded, bump) = (commits(&store), bump_of(&record, &store));
    asking
        .record
        .borrow_mut()
        .push_back(Arm::Throttled { commit: false });
    let mut card = Card::new();
    let restarted = restart()
        .run(&mut client, &sample(), &mut card)
        .expect("the second ask of the bump commits");
    let bumped = Target {
        attempts: 5,
        ..Target::of(&record)
    };
    assert_eq!(restarted.session().target(), bumped);
    assert_eq!(Target::of(&stored(&store).1), bumped);
    assert_eq!(commits(&store) - seeded, 1, "one bump committed");
    assert_eq!(asks(&asking), [Ask::Full, Ask::Rest]);
    assert_eq!(*asking.leads.borrow(), [bump.clone(), bump]);
    assert_eq!(card.log, FULL);
}

#[test]
fn a_restart_whose_closing_write_is_answered_throttled_once_takes_its_tenure() {
    let record = shard_record(4);
    let (store, asking, mut client) = clocked(record);
    let seeded = commits(&store);
    asking
        .record
        .borrow_mut()
        .extend([Arm::Pass, Arm::Throttled { commit: false }]);
    let restarted = restart()
        .run(&mut client, &sample(), &mut Card::new())
        .expect("the second ask of the closing write commits");
    assert_eq!(
        commits(&store) - seeded,
        2,
        "the bump and one closing write"
    );
    assert_eq!(asks(&asking), [Ask::Full, Ask::Full, Ask::Rest]);
    let found = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    assert_eq!(restarted.read(), &found);
    assert_eq!(found.value().attempts, 5);
}

struct Held {
    refused: Refused,
    log: Vec<&'static str>,
    commits: usize,
    stored: ShardRecord,
    asks: Vec<Ask>,
}

fn held(arm: Arm, every: bool) -> Held {
    let record = named();
    let (store, asking, mut client) = clocked(record);
    let seeded = commits(&store);
    match every {
        true => asking.every.set(Some(arm)),
        false => asking.record.borrow_mut().push_back(arm),
    }
    let mut card = Card::new();
    let Err(refused) = restart().run(&mut client, &sample(), &mut card) else {
        panic!("a restart took a tenure from a bump that no reply acknowledged");
    };
    Held {
        refused,
        log: card.log.clone(),
        commits: commits(&store) - seeded,
        stored: stored(&store).1,
        asks: asks(&asking),
    }
}

#[test]
fn a_throttled_bump_that_committed_holds_as_a_bump_whose_reply_timed_out_after_its_commit() {
    let throttled = held(Arm::Throttled { commit: true }, false);
    let timed_out = held(Arm::Timeout { commit: true }, false);
    assert_eq!(throttled.asks, [Ask::Full, Ask::Rest]);
    assert_eq!(
        throttled.refused.check,
        Check::Bump(StoreError::Unknown),
        "the wrong form reads the second ask's failed condition as another writer's commit"
    );
    assert_eq!(throttled.refused, timed_out.refused);
    assert_eq!(throttled.log, timed_out.log);
    assert_eq!(
        throttled.commits, 1,
        "the wrong form bumps again from a new read"
    );
    assert_eq!(throttled.stored, timed_out.stored);
    assert_eq!(throttled.stored.attempts, 5);
}

#[test]
fn a_bump_throttled_at_every_ask_holds_as_a_bump_whose_reply_timed_out_with_no_commit() {
    let throttled = held(Arm::Throttled { commit: false }, true);
    let timed_out = held(Arm::Timeout { commit: false }, false);
    assert_eq!(throttled.asks.len(), 9, "the first ask and eight more");
    assert_eq!(throttled.asks[1..], [Ask::Rest; 8]);
    assert_eq!(throttled.refused.check, Check::Bump(StoreError::Unknown));
    assert_eq!(throttled.refused, timed_out.refused);
    assert_eq!(throttled.log, timed_out.log);
    assert_eq!(throttled.commits, 0);
    assert_eq!(throttled.stored, named());
}
