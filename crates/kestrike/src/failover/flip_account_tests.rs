//! A shard record that holds the account of a dropped load: the clear that stores it, each writer that keeps the active
//! volume, which carries it, and the two that leave the volume, which end it. The watermark gives each unnamed record
//! the answer it gives the same record with no account.

use super::*;
use crate::failover::attachments::InstanceId;
use crate::failover::records::{Execution, Record};
use crate::failover::report::FellBack;
use crate::failover::retire::{Retirement, Role, Trigger};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Alarm, Client, Key, Read, Regression, StoreError};
use crate::storage::store_tests::{client, instance_reach, planted, record, seeded, shard};
use crate::storage::{LoadCause, LoadRefusal};

const ACCOUNT: FellBack = FellBack {
    refusal: LoadRefusal::StaleWrite,
    cause: LoadCause::Saved,
};
const ID: FormatId = FormatId([7; 16]);

fn host(value: u64) -> Host {
    Host::new(value).unwrap()
}

fn key() -> Key {
    Key::Shard(shard())
}

/// A shared record at `E = 2` with a spare and host 77 as its standby, no checkpoint and [`ACCOUNT`].
fn accounted() -> ShardRecord {
    ShardRecord {
        attempts: 2,
        standby: Some(host(77)),
        ancestry: Ancestry::accounting(ACCOUNT).unwrap(),
        ..record()
    }
}

fn labelled(state: LabelState) -> ShardRecord {
    ShardRecord {
        label: Some(Label { state, id: ID }),
        ..instance_reach(accounted())
    }
}

fn own_of(read: &ShardRecord) -> (Shard, Target) {
    (read.shard, Target::of(read))
}

/// Holds `written` to `expected`, a record with [`ACCOUNT`], and its encoding to format 8.
fn carries(written: &ShardRecord, expected: ShardRecord) {
    assert_eq!(written.ancestry.account(), Some(ACCOUNT));
    assert_eq!(*written, expected);
    assert_eq!(written.encode()[4..6], [0, 8]);
}

/// The record that the one commit of `write` leaves in a store that held `prior`.
fn stored<T>(
    prior: ShardRecord,
    write: impl FnOnce(&mut Client<Shared, MemLog>, &Read<ShardRecord>) -> T,
) -> ShardRecord {
    let store = planted(&prior);
    let mut writer = client(&store);
    let read = writer.read::<ShardRecord>(key()).unwrap();
    write(&mut writer, &read);
    let (version, record) = crate::storage::store_tests::stored(&store);
    assert_eq!(Some(version), read.version().next(), "one commit");
    record
}

#[test]
fn the_bump_carries_the_account() {
    let written = stored(accounted(), |owner, read| owner.bump(read).unwrap());
    let expected = ShardRecord {
        attempts: 3,
        ..accounted()
    };
    carries(&written, expected);
}

#[test]
fn the_bound_bump_carries_the_account() {
    let binding = TenureBinding {
        instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
        execution: Execution::new(*b"incarnat"),
    };
    let prior = instance_reach(accounted());
    let written = stored(prior, |owner, read| {
        owner.bump_bound(read, binding).unwrap()
    });
    let expected = ShardRecord {
        attempts: 3,
        binding: Some(binding),
        ..prior
    };
    carries(&written, expected);
}

#[test]
fn the_takeover_carries_the_account() {
    let written = stored(accounted(), |standby, read| {
        let target = Target::of(read.value());
        standby.take_over(read, target, host(77)).unwrap()
    });
    let expected = ShardRecord {
        owner: host(77),
        attempts: 3,
        standby: None,
        ..accounted()
    };
    carries(&written, expected);
}

#[test]
fn the_designation_carries_the_account() {
    let written = stored(accounted(), |reconciler, read| {
        let target = Target::of(read.value());
        reconciler.designate(read, target, host(78)).unwrap()
    });
    let expected = ShardRecord {
        standby: Some(host(78)),
        ..accounted()
    };
    carries(&written, expected);
}

#[test]
fn the_pending_label_carries_the_account() {
    let prior = instance_reach(accounted());
    let written = label_pending(&prior, own_of(&prior), ID).unwrap();
    carries(&written, labelled(LabelState::Pending));
}

#[test]
fn the_committed_label_carries_the_account() {
    let prior = labelled(LabelState::Pending);
    let written = label_committed(&prior, own_of(&prior), ID).unwrap();
    carries(&written, labelled(LabelState::Committed));
}

#[test]
fn the_spare_s_removal_carries_the_account() {
    let written = stored(accounted(), |reconciler, read| {
        let (shard, target) = own_of(read.value());
        let (spare, _) = read.value().spare.unwrap();
        let request = Retirement::new(shard, spare, Role::Spare, target, Trigger::Events).unwrap();
        reconciler.retire(read, &request).unwrap()
    });
    let expected = ShardRecord {
        spare: None,
        ..accounted()
    };
    carries(&written, expected);
}

#[test]
fn the_confirming_write_carries_the_account() {
    let written = stored(accounted(), |owner, read| {
        owner.confirm_shard(read).unwrap()
    });
    carries(&written, accounted());
}

#[test]
fn the_flip_and_the_supersession_leave_the_account_with_the_volume() {
    let flipped = flipped(&accounted()).unwrap();
    assert_eq!(
        flipped,
        ShardRecord {
            generation: ShardGeneration::new(4).unwrap(),
            active: record().spare.unwrap().0,
            owner: record().spare.unwrap().1,
            attempts: 0,
            spare: None,
            standby: None,
            ancestry: Ancestry::default(),
            ..accounted()
        }
    );
    let single = labelled(LabelState::Committed);
    let volume = VolumeId::new("vol-0c").unwrap();
    let superseded = superseded(&single, volume, host(78)).unwrap();
    assert_eq!(
        superseded,
        ShardRecord {
            generation: ShardGeneration::new(4).unwrap(),
            active: volume,
            owner: host(78),
            attempts: 0,
            label: None,
            ancestry: Ancestry::default(),
            ..single
        }
    );
    for record in [flipped, superseded] {
        assert_eq!(record.ancestry.account(), None);
    }
}

#[test]
fn a_transfer_and_a_second_clear_refuse_a_record_with_an_account_as_any_with_no_checkpoint() {
    let read = accounted();
    assert_eq!(
        transferred(&read, own_of(&read), host(77)),
        Err(TenureRefusal::Target)
    );
    assert_eq!(
        dropped(&read, Target::of(&read), CAPTURED, ACCOUNT),
        Err(TenureRefusal::Target)
    );
}

/// A client that published [`CAPTURED`] as the owner at `E = 1`: the client, its record and its tenure.
fn published() -> (Shared, Client<Shared, MemLog>, Read<ShardRecord>, Session) {
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let bumped = owner.bump(&read).unwrap();
    let named = ShardRecord {
        checkpoint: Some(CAPTURED),
        ..*bumped.committed().value()
    };
    let published = owner.replace(bumped.committed(), named).unwrap();
    let session = Session::activate(bumped).unwrap();
    assert_eq!(published.value().attempts, 1, "premise");
    (store, owner, published, session)
}

/// The clear stores the account it is given, of any refusal with either cause that drops a checkpoint, in the one
/// write that clears the checkpoint. An account of another cause is refused ahead of any request, and the record keeps
/// its checkpoint.
#[test]
fn the_clear_stores_the_account_it_is_given_and_refuses_a_cause_that_drops_no_checkpoint() {
    use crate::failover::report::LOAD_REFUSALS;
    assert_eq!(LOAD_REFUSALS.len(), 12, "premise: every refusal");
    for &refusal in LOAD_REFUSALS {
        for (cause, drops) in [
            (LoadCause::Saved, true),
            (LoadCause::Limit, true),
            (LoadCause::Clock, false),
            (LoadCause::Later, false),
        ] {
            let account = FellBack { refusal, cause };
            let (store, mut owner, published, _) = published();
            let bumped = owner.bump(&published).unwrap();
            let committed = bumped.committed().clone();
            let session = Session::activate(bumped).unwrap();
            let requests = store.0.borrow().requests(&key());
            let cleared = owner.drop_checkpoint(&committed, &session, CAPTURED, account);
            let sent = store.0.borrow().requests(&key()) - requests;
            let held = crate::storage::store_tests::stored(&store).1;
            if !drops {
                let refused = Err(StoreError::Stale(crate::failover::retire::Stale::Target));
                assert_eq!(cleared.map(drop), refused, "{account:?}");
                assert_eq!((sent, held), (0, *committed.value()), "{account:?}");
                continue;
            }
            assert_eq!(sent, 1, "{account:?}: one write");
            assert_eq!(held.ancestry.account(), Some(account));
            assert_eq!(held.encode()[4..6], [0, 8], "{account:?}");
            let emptied = ShardRecord {
                ancestry: Ancestry::default(),
                ..held
            };
            let expected = ShardRecord {
                checkpoint: None,
                ..*committed.value()
            };
            assert_eq!(emptied, expected, "{account:?}: every other field");
            assert_eq!(*cleared.unwrap().value(), held, "{account:?}");
        }
    }
}

/// No clear stores an account at `E = 1`: a checkpoint there is the tenure's own, and the clear of one is refused ahead
/// of any request. The same checkpoint is cleared at `E = 2`.
#[test]
fn no_clear_stores_an_account_below_the_second_attempt_of_a_generation() {
    let (store, mut owner, published, session) = published();
    let requests = store.0.borrow().requests(&key());
    let own = owner.drop_checkpoint(&published, &session, CAPTURED, ACCOUNT);
    let refused = Err(StoreError::Stale(crate::failover::retire::Stale::Target));
    assert_eq!(own.map(drop), refused);
    assert_eq!(store.0.borrow().requests(&key()), requests);
    let held = crate::storage::store_tests::stored(&store).1;
    assert_eq!(
        (held.checkpoint, held.ancestry.account()),
        (Some(CAPTURED), None)
    );
    let bumped = owner.bump(&published).unwrap();
    let committed = bumped.committed().clone();
    let next = Session::activate(bumped).unwrap();
    let cleared = owner.drop_checkpoint(&committed, &next, CAPTURED, ACCOUNT);
    let cleared = *cleared.unwrap().value();
    assert_eq!(
        (cleared.attempts, cleared.ancestry.account()),
        (2, Some(ACCOUNT))
    );
}

/// The checkpoint the first tenure of [`answers`] names, at `E = 1`.
const CAPTURED: NamedCheckpoint = NamedCheckpoint {
    slot: 1,
    session: (3 << 32) | 2,
    capture: 1,
    units: 4,
};

/// What a client answers to a read, its alarm behind it, and what it answers to the read behind that.
type Answer = ((Result<(), StoreError>, Alarm), Result<(), StoreError>);

/// A client publishes [`CAPTURED`] at `E = 1`, then the store takes the records of `later` from other writers. Returns
/// what that client and a client reopened on its log answer to a read of the last one, and to a read of
/// [`CAPTURED`]'s older capture put behind it.
fn answers(later: &[ShardRecord]) -> [Answer; 2] {
    use crate::storage::store::WatermarkLog;
    let (store, log) = (seeded(), MemLog::default());
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let bumped = owner.bump(&read).unwrap();
    let named = ShardRecord {
        checkpoint: Some(CAPTURED),
        ..*bumped.committed().value()
    };
    owner.replace(bumped.committed(), named).unwrap();
    let mut kept = MemLog::default();
    kept.record(&log.held()).unwrap();
    let reopened = Client::open(store.clone(), kept).unwrap();
    let put = |record: ShardRecord| {
        crate::failover::takeover::tests::rewrite(&store, |_| record);
    };
    for record in later {
        put(*record);
    }
    let older = ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            capture: 0,
            ..CAPTURED
        }),
        ancestry: Ancestry::default(),
        ..*later.last().unwrap()
    };
    let mut clients = [owner, reopened];
    let read = |client: &mut Client<_, _>| client.read::<ShardRecord>(key()).map(drop);
    let [first, second] = (clients.each_mut()).map(|client| (read(client), client.alarm()));
    put(older);
    let [owner, reopened] = clients.each_mut().map(read);
    [(first, owner), (second, reopened)]
}

#[test]
fn the_watermark_answers_each_unnamed_record_with_an_account_as_the_one_with_none() {
    let named = |attempts| ShardRecord {
        attempts,
        checkpoint: Some(CAPTURED),
        ..record()
    };
    let unnamed = |attempts| ShardRecord {
        attempts,
        ..record()
    };
    let regressed = || Err(StoreError::Regression(Regression::Checkpoint(shard())));
    let refused = || ((regressed(), Alarm::Checkpoint), Err(StoreError::Withdrawn));
    let rows = [
        (
            "a clear above the capturing tenure, and its floor",
            vec![named(2)],
            unnamed(2),
            ((Ok(()), Alarm::Clear), regressed()),
        ),
        (
            "a clear at the capturing tenure",
            vec![named(1)],
            unnamed(1),
            refused(),
        ),
        (
            "a clear in the write that raised E",
            vec![],
            unnamed(2),
            refused(),
        ),
    ];
    for (what, before, last, expected) in rows {
        for ancestry in [Ancestry::default(), Ancestry::accounting(ACCOUNT).unwrap()] {
            let last = ShardRecord { ancestry, ..last };
            let later = [&before[..], &[last]].concat();
            for (at, answer) in answers(&later).into_iter().enumerate() {
                let account = ancestry.account();
                assert_eq!(answer, expected, "{what}, {account:?}, client {at}");
            }
        }
    }
}
