use super::plant::{BREAK, Break};
use super::*;
use crate::failover::records::Suffix;
use crate::failover::report::FellBack;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Alarm, Client, Key, Read, Refusal, Regression, StoreError};
use crate::storage::store_tests::{client, record, seeded, shard};
use crate::storage::{LoadCause, LoadRefusal};

const NAMED: NamedCheckpoint = NamedCheckpoint {
    slot: 1,
    session: (3 << 32) | 2,
    capture: 1,
    units: 4,
};

const ACCOUNT: FellBack = FellBack {
    refusal: LoadRefusal::StaleWrite,
    cause: LoadCause::Saved,
};

fn key() -> Key {
    Key::Shard(shard())
}

fn named_record() -> ShardRecord {
    let suffix = Suffix {
        session: NAMED.session,
        start: 5,
        certified: 6,
        end: 7,
    };
    ShardRecord {
        attempts: 1,
        checkpoint: Some(NAMED),
        cut: 5,
        ancestry: Ancestry::new(&[suffix]).unwrap(),
        standby: Some(Host::new(77).unwrap()),
        ..record()
    }
}

fn put(store: &Shared, value: ShardRecord) {
    crate::failover::takeover::tests::rewrite(store, |_| value);
}

fn stored(store: &Shared) -> ShardRecord {
    crate::storage::store_tests::stored(store).1
}

fn named_store() -> Shared {
    let store = seeded();
    put(&store, named_record());
    store
}

fn restarted(store: &Shared) -> (Client<Shared, MemLog>, Read<ShardRecord>, Session) {
    let mut owner = client(store);
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let (committed, session) = activated_by(&mut owner, &read);
    (owner, committed, session)
}

fn activated_by<L: crate::storage::store::WatermarkLog>(
    owner: &mut Client<Shared, L>,
    read: &Read<ShardRecord>,
) -> (Read<ShardRecord>, Session) {
    let bumped = owner.bump(read).unwrap();
    let committed = bumped.committed().clone();
    let session = Session::activate(bumped).expect("the tenure's bump activates a session");
    (committed, session)
}

fn cleared_of(read: &ShardRecord) -> ShardRecord {
    ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::accounting(ACCOUNT).unwrap(),
        ..*read
    }
}

/// A log that holds `log`'s marks with their adopted checkpoints and no presence, as the reload of a format 2
/// log leaves it.
fn unobserved(log: &MemLog) -> MemLog {
    use crate::storage::store::WatermarkLog;
    let mut bare = MemLog::default();
    bare.record(&log.held().unobserved()).unwrap();
    bare
}

struct Planted;

impl Planted {
    fn new(planted: Break) -> Self {
        BREAK.with(|cell| cell.set(Some(planted)));
        Self
    }
}

impl Drop for Planted {
    fn drop(&mut self) {
        BREAK.with(|cell| cell.set(None));
    }
}

fn the_drop_clears_the_refused_manifest_and_keeps_every_other_field() -> Result<(), String> {
    let read = ShardRecord {
        attempts: 2,
        ..named_record()
    };
    let target = Target::of(&read);
    let written = dropped(&read, target, NAMED, ACCOUNT);
    if written != Ok(cleared_of(&read)) {
        return Err(format!("{written:?}"));
    }
    Ok(())
}

#[test]
fn the_drop_writes_the_cleared_record_and_refuses_on_its_rule() {
    assert_eq!(
        the_drop_clears_the_refused_manifest_and_keeps_every_other_field(),
        Ok(())
    );
    let read = ShardRecord {
        attempts: 2,
        ..named_record()
    };
    let target = Target::of(&read);
    let other = Target {
        attempts: 3,
        ..target
    };
    let renamed = [
        NamedCheckpoint { slot: 2, ..NAMED },
        NamedCheckpoint {
            session: NAMED.session + 2,
            ..NAMED
        },
        NamedCheckpoint {
            capture: 2,
            ..NAMED
        },
        NamedCheckpoint { units: 5, ..NAMED },
    ];
    let at_capture = named_record();
    let unnamed = cleared_of(&read);
    let fresh = ShardRecord {
        attempts: 0,
        ancestry: Ancestry::default(),
        ..read
    };
    let foreign = NamedCheckpoint {
        session: (2 << 32) | 2,
        ..NAMED
    };
    let of_another_generation = ShardRecord {
        checkpoint: Some(foreign),
        ancestry: Ancestry::default(),
        ..read
    };
    let mut refused = vec![
        (read, other, NAMED),
        (at_capture, Target::of(&at_capture), NAMED),
        (unnamed, target, NAMED),
        (fresh, Target::of(&fresh), NAMED),
        (of_another_generation, target, foreign),
    ];
    refused.extend(renamed.map(|named| (read, target, named)));
    for (read, target, named) in refused {
        assert_eq!(
            dropped(&read, target, named, ACCOUNT),
            Err(TenureRefusal::Target),
            "{read:?} {target:?} {named:?}"
        );
    }
    assert_eq!(
        transferred(&unnamed, (unnamed.shard, target), Host::new(77).unwrap()),
        Err(TenureRefusal::Target),
        "a planned transfer refuses a record that names no checkpoint"
    );
}

#[test]
fn negative_control_a_drop_that_keeps_the_checkpoint_fails_the_cleared_record() {
    let _planted = Planted::new(Break::KeepsCheckpoint);
    assert!(
        the_drop_clears_the_refused_manifest_and_keeps_every_other_field().is_err(),
        "a drop that keeps the checkpoint fails the cleared record"
    );
}

#[test]
fn a_drop_commits_once_on_its_read_version_and_a_plain_replace_of_the_clear_refuses() {
    let store = named_store();
    let (mut owner, committed, session) = restarted(&store);
    let requests = store.0.borrow().requests(&key());
    assert_eq!(
        owner
            .replace(&committed, cleared_of(committed.value()))
            .map(drop),
        Err(StoreError::Successor(
            crate::failover::records::SuccessorRule::Checkpoint
        ))
    );
    assert_eq!(
        owner
            .drop_checkpoint(
                &committed,
                &session,
                NamedCheckpoint { slot: 9, ..NAMED },
                ACCOUNT
            )
            .map(drop),
        Err(StoreError::Stale(crate::failover::retire::Stale::Target))
    );
    assert_eq!(
        store.0.borrow().requests(&key()),
        requests,
        "each refusal comes before any request"
    );
    let commits = store.0.borrow().commit_count(&key());
    let dropped = owner
        .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
        .unwrap();
    assert_eq!(*dropped.value(), cleared_of(committed.value()));
    assert_eq!(dropped.version(), committed.version().next().unwrap());
    assert_eq!(stored(&store), cleared_of(committed.value()));
    assert_eq!(store.0.borrow().commit_count(&key()), commits + 1);
    assert_eq!(
        owner
            .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
            .map(drop),
        Err(StoreError::Refused(Refusal::Condition)),
        "the same read drops once"
    );
    assert_eq!(
        owner
            .drop_checkpoint(&dropped, &session, NAMED, ACCOUNT)
            .map(drop),
        Err(StoreError::Stale(crate::failover::retire::Stale::Target)),
        "a cleared record names nothing to drop"
    );
    assert_eq!(store.0.borrow().commit_count(&key()), commits + 1);
    assert_eq!(owner.alarm(), Alarm::Clear);
}

#[test]
fn a_plain_replace_over_the_cleared_record_names_only_a_checkpoint_of_the_current_session() {
    use crate::failover::records::SuccessorRule;
    let store = named_store();
    let (mut owner, committed, session) = restarted(&store);
    let dropped = owner
        .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
        .unwrap();
    let cleared = *dropped.value();
    let naming = |checkpoint| ShardRecord {
        checkpoint: Some(checkpoint),
        ancestry: Ancestry::default(),
        ..cleared
    };
    let later_capture = NamedCheckpoint {
        capture: NAMED.capture + 1,
        ..NAMED
    };
    let mut fresh = client(&store);
    let reread = fresh.read::<ShardRecord>(key()).unwrap();
    let refused = Err(StoreError::Successor(SuccessorRule::Checkpoint));
    let requests = store.0.borrow().requests(&key());
    let older_capture = NamedCheckpoint {
        capture: NAMED.capture - 1,
        ..NAMED
    };
    for named in [NAMED, later_capture, older_capture] {
        for (writer, read) in [(&mut owner, &dropped), (&mut fresh, &reread)] {
            assert_eq!(writer.replace(read, naming(named)).map(drop), refused);
            let all = writer.replace_all([(read, naming(named))]);
            assert_eq!(all.len(), 1);
            assert_eq!(all.into_iter().next().unwrap().map(drop), refused);
        }
    }
    assert_eq!(
        store.0.borrow().requests(&key()),
        requests,
        "each refusal comes before any request"
    );
    assert_eq!(stored(&store), cleared);
    let current = (cleared.generation.get() << 32) | (2 * u64::from(cleared.attempts));
    let own = NamedCheckpoint {
        session: current,
        ..NAMED
    };
    let published = owner.replace(&dropped, naming(own)).unwrap();
    assert_eq!(published.value().checkpoint, Some(own));
    assert_eq!(stored(&store), naming(own));
}

#[test]
fn a_record_moved_since_the_read_refuses_the_drop_and_a_takeover_and_a_drop_on_one_version_commit_one()
 {
    let store = named_store();
    let (mut owner, committed, session) = restarted(&store);
    let target = Target::of(committed.value());
    let standby = Host::new(77).unwrap();
    let mut reconciler = client(&store);
    let read = reconciler.read::<ShardRecord>(key()).unwrap();
    let designated = reconciler
        .designate(&read, target, Host::new(78).unwrap())
        .unwrap();
    assert_eq!(
        owner
            .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
            .map(drop),
        Err(StoreError::Refused(Refusal::Condition)),
        "a designation moved the record"
    );
    assert_eq!(stored(&store), *designated.value());

    for drop_first in [true, false] {
        let store = named_store();
        let (mut owner, committed, session) = restarted(&store);
        let target = Target::of(committed.value());
        let mut successor = client(&store);
        let read = successor.read::<ShardRecord>(key()).unwrap();
        assert_eq!(read.version(), committed.version());
        let commits = store.0.borrow().commit_count(&key());
        let (dropped, taken) = if drop_first {
            let dropped = owner
                .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
                .map(drop);
            (
                dropped,
                successor.take_over(&read, target, standby).map(drop),
            )
        } else {
            let taken = successor.take_over(&read, target, standby).map(drop);
            (
                owner
                    .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
                    .map(drop),
                taken,
            )
        };
        let lost = Err(StoreError::Refused(Refusal::Condition));
        let expected = if drop_first {
            (Ok(()), lost)
        } else {
            (lost, Ok(()))
        };
        assert_eq!((dropped, taken), expected, "drop first: {drop_first}");
        assert_eq!(store.0.borrow().commit_count(&key()), commits + 1);
        let after = stored(&store);
        assert_eq!(
            after.checkpoint.is_none(),
            drop_first,
            "the writer that committed decides the manifest"
        );
        if drop_first {
            let mut later = client(&store);
            let read = later.read::<ShardRecord>(key()).unwrap();
            let taken = later.take_over(&read, target, standby).unwrap();
            assert_eq!(
                taken.committed().value().checkpoint,
                None,
                "a takeover over a dropped record names no checkpoint"
            );
        }
    }
}

fn floor_holds() -> Result<(), String> {
    let store = named_store();
    let log = MemLog::default();
    let mut former = Client::open(store.clone(), log.clone()).unwrap();
    let read = former.read::<ShardRecord>(key()).unwrap();
    let first = former.bump(&read).map_err(|error| format!("{error:?}"))?;
    let mut reconciler = client(&store);
    let read = reconciler.read::<ShardRecord>(key()).unwrap();
    let target = Target::of(first.committed().value());
    reconciler
        .designate(&read, target, Host::new(78).unwrap())
        .map_err(|error| format!("{error:?}"))?;
    let owner_log = MemLog::default();
    let mut owner = Client::open(store.clone(), owner_log.clone()).unwrap();
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let (committed, session) = activated_by(&mut owner, &read);
    let other = Key::Shard(crate::net::ownership::Shard::new(shard().get() + 1).unwrap());
    reconciler
        .create_shard(ShardRecord {
            shard: crate::net::ownership::Shard::new(shard().get() + 1).unwrap(),
            ..record()
        })
        .map_err(|error| format!("{error:?}"))?;
    owner
        .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
        .map_err(|error| format!("the drop: {error:?}"))?;
    let reopened = Client::open(store.clone(), log).unwrap();
    let mut clients = [
        ("owner", owner),
        ("reconciler", reconciler),
        ("former owner", former),
        ("reopened from the log", reopened),
    ];
    for (name, client) in &mut clients {
        let read = client.read::<ShardRecord>(key());
        let admitted = read.as_ref().map(|read| read.value().checkpoint);
        if admitted != Ok(None) || client.alarm() != Alarm::Clear {
            return Err(format!("{name}: the clear read {admitted:?}"));
        }
    }
    let (_, reconciler) = &mut clients[1];
    let next = reconciler.read::<ShardRecord>(other);
    if next.is_err() {
        return Err(format!("the reconciler's next shard read {next:?}"));
    }
    let cleared = stored(&store);
    let older = NamedCheckpoint {
        capture: 0,
        ..NAMED
    };
    let reslotted = NamedCheckpoint { slot: 2, ..NAMED };
    let resized = NamedCheckpoint { units: 5, ..NAMED };
    for (at, (name, client)) in clients.iter_mut().enumerate() {
        let named = [older, reslotted, resized][at % 3];
        put(
            &store,
            ShardRecord {
                checkpoint: Some(named),
                ancestry: Ancestry::default(),
                ..cleared
            },
        );
        let read = client.read::<ShardRecord>(key()).map(drop);
        if read != Err(StoreError::Regression(Regression::Checkpoint(shard()))) {
            return Err(format!("{name}: {named:?} behind the clear read {read:?}"));
        }
        put(&store, cleared);
    }
    // A client that opens on a log holding the owner's marks and no presence, as the reload of a format 2 log
    // leaves it, holds no observed record, so the adopted checkpoint in the log alone refuses an older one behind
    // the clear. On the owner's own log the presence it last observed refuses the same records as well.
    for named in [older, reslotted, resized] {
        put(
            &store,
            ShardRecord {
                checkpoint: Some(named),
                ancestry: Ancestry::default(),
                ..cleared
            },
        );
        let mut heir = Client::open(store.clone(), unobserved(&owner_log)).unwrap();
        let read = heir.read::<ShardRecord>(key()).map(drop);
        if read != Err(StoreError::Regression(Regression::Checkpoint(shard()))) {
            return Err(format!(
                "the owner reopened from its log: {named:?} behind the clear read {read:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn a_withdrawn_client_refuses_the_drop_before_its_rule_and_before_any_request() {
    let store = named_store();
    let (mut owner, committed, session) = restarted(&store);
    let namespace = store.0.borrow().namespace;
    store.0.borrow_mut().namespace = crate::storage::store_tests::other_namespace();
    assert_eq!(
        owner.read::<ShardRecord>(key()).map(drop),
        Err(StoreError::Namespace)
    );
    store.0.borrow_mut().namespace = namespace;
    let requests = store.0.borrow().requests(&key());
    for refused in [NAMED, NamedCheckpoint { slot: 9, ..NAMED }] {
        assert_eq!(
            owner
                .drop_checkpoint(&committed, &session, refused, ACCOUNT)
                .map(drop),
            Err(StoreError::Withdrawn),
            "{refused:?}"
        );
    }
    assert_eq!(store.0.borrow().requests(&key()), requests);
    assert_eq!(stored(&store), *committed.value());
    let mut fresh = client(&store);
    let read = fresh.read::<ShardRecord>(key()).unwrap();
    assert!(
        fresh
            .drop_checkpoint(&read, &session, NAMED, ACCOUNT)
            .is_ok()
    );
}

#[test]
fn the_drop_of_a_spent_record_is_refused_before_any_request_and_a_record_with_one_lsn_left_clears()
{
    use crate::failover::retire::Stale;
    use crate::storage::LSN_LIMIT;
    let end = LSN_LIMIT + 1;
    let predecessor = |end| Suffix {
        session: NAMED.session,
        start: end - 2,
        certified: end,
        end,
    };
    let rows = [
        (
            "a predecessor's suffix that ends at LSN_LIMIT + 1",
            end - 2,
            Some(predecessor(end)),
            true,
        ),
        ("a cut at LSN_LIMIT + 1 and no suffix", end, None, true),
        (
            "a predecessor's suffix that ends at LSN_LIMIT",
            end - 3,
            Some(predecessor(end - 1)),
            false,
        ),
    ];
    for (row, cut, suffix, spent) in rows {
        let store = seeded();
        let ancestry = suffix.map_or(Ancestry::default(), |suffix| {
            Ancestry::new(&[suffix]).unwrap()
        });
        put(
            &store,
            ShardRecord {
                cut,
                ancestry,
                ..named_record()
            },
        );
        let (mut owner, committed, session) = restarted(&store);
        let requests = store.0.borrow().requests(&key());
        let cleared = owner.drop_checkpoint(&committed, &session, NAMED, ACCOUNT);
        let sent = store.0.borrow().requests(&key()) - requests;
        if spent {
            assert_eq!(
                cleared.map(drop),
                Err(StoreError::Stale(Stale::Target)),
                "{row}"
            );
            assert_eq!(
                (sent, stored(&store)),
                (0, *committed.value()),
                "{row}: no request, and the record as the tenure's bump left it"
            );
        } else {
            let cleared = cleared.map(|read| *read.value());
            assert_eq!(cleared, Ok(cleared_of(committed.value())), "{row}");
            assert_eq!(
                (sent, stored(&store)),
                (1, cleared_of(committed.value())),
                "{row}: one write"
            );
        }
    }
}

#[test]
fn each_client_that_adopted_the_checkpoint_admits_the_clear_and_keeps_it_as_its_floor() {
    assert_eq!(floor_holds(), Ok(()));
}

#[test]
fn negative_control_an_adopted_entry_erased_on_admission_lets_an_older_checkpoint_pass() {
    let _planted = Planted::new(Break::ErasesAdopted);
    let failed = floor_holds().unwrap_err();
    assert!(failed.contains("behind the clear"), "{failed}");
}

fn an_unnamed_record_at_the_capturing_tenure_regresses() -> Result<(), String> {
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let bumped = owner.bump(&read).unwrap();
    let published = owner
        .replace(
            bumped.committed(),
            ShardRecord {
                checkpoint: Some(NAMED),
                ..*bumped.committed().value()
            },
        )
        .unwrap();
    assert_eq!(published.value().attempts, 1);
    put(&store, *bumped.committed().value());
    let read = owner.read::<ShardRecord>(key()).map(drop);
    match read {
        Err(StoreError::Regression(Regression::Checkpoint(_))) => Ok(()),
        other => Err(format!("{other:?}")),
    }
}

#[test]
fn a_record_with_no_checkpoint_at_or_below_the_capturing_e_is_no_clear() {
    assert_eq!(
        an_unnamed_record_at_the_capturing_tenure_regresses(),
        Ok(())
    );
    let at_capture = ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..named_record()
    };
    assert!(!cleared(&NAMED, &at_capture));
    let above = ShardRecord {
        attempts: 2,
        ..at_capture
    };
    assert!(cleared(&NAMED, &above));
    let suffixed = ShardRecord {
        attempts: 2,
        checkpoint: None,
        cut: 0,
        ..named_record()
    };
    assert!(
        !cleared(&NAMED, &suffixed),
        "a suffix-only record is no clear"
    );
    let cut_kept = ShardRecord { cut: 5, ..above };
    assert!(
        !cleared(&NAMED, &cut_kept),
        "an unnamed record that keeps a cut is no clear"
    );
}

#[test]
fn negative_control_a_rule_that_admits_every_unnamed_record_passes_a_rolled_back_one() {
    let _planted = Planted::new(Break::AdmitsUnnamed);
    assert!(
        an_unnamed_record_at_the_capturing_tenure_regresses().is_err(),
        "a rule that admits every unnamed record passes a rolled-back one"
    );
}

/// The owner publishes `NAMED` at attempt 1, so the published record is the owner's last observation.
fn published_at_attempt_one() -> (Shared, Client<Shared, MemLog>, ShardRecord) {
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let bumped = owner.bump(&read).unwrap();
    let published = owner
        .replace(
            bumped.committed(),
            ShardRecord {
                checkpoint: Some(NAMED),
                ..*bumped.committed().value()
            },
        )
        .unwrap();
    (store, owner, *published.value())
}

/// The first `put` advances the store version while preserving the published checkpoint.
fn a_read_above_the_capturing_tenure(
    candidate: impl Fn(ShardRecord) -> ShardRecord,
) -> (Result<(), StoreError>, Alarm) {
    let (store, mut owner, published) = published_at_attempt_one();
    let bumped = ShardRecord {
        attempts: 2,
        ..published
    };
    put(&store, bumped);
    put(&store, candidate(cleared_of(&bumped)));
    let read = owner.read::<ShardRecord>(key()).map(drop);
    (read, owner.alarm())
}

/// One write raises `E` from 1 to 2 and clears the checkpoint. [`bumped`] keeps the checkpoint and [`dropped`]
/// keeps `E`, so raising `E` and clearing the checkpoint takes at least two commits.
fn a_read_of_a_clear_one_version_above_the_named_record() -> Observed {
    let (store, mut owner, published) = published_at_attempt_one();
    let named = store.0.borrow().current(&key()).cloned().unwrap().version;
    let above = ShardRecord {
        attempts: 2,
        ..cleared_of(&published)
    };
    assert!(cleared(&NAMED, &above), "the record's fields are a clear's");
    put(&store, above);
    let unnamed = store.0.borrow().current(&key()).cloned().unwrap().version;
    assert_eq!(Some(unnamed), named.next(), "one version above");
    let read = owner.read::<ShardRecord>(key()).map(drop);
    (read, owner.alarm())
}

#[test]
fn an_unnamed_record_one_version_above_a_named_one_of_a_lower_e_is_no_clear() {
    assert_eq!(
        a_read_of_a_clear_one_version_above_the_named_record(),
        (
            Err(StoreError::Regression(Regression::Checkpoint(shard()))),
            Alarm::Checkpoint
        ),
        "one write that raises E and clears the checkpoint"
    );
}

#[test]
fn negative_control_a_client_that_compares_no_presence_admits_a_clear_one_version_above() {
    let _planted = Planted::new(Break::IgnoresPresence);
    assert_eq!(
        a_read_of_a_clear_one_version_above_the_named_record(),
        (Ok(()), Alarm::Clear),
        "one write that raises E and clears the checkpoint"
    );
}

#[test]
fn an_unnamed_record_above_the_capturing_e_that_keeps_a_suffix_is_no_clear() {
    assert_eq!(
        a_read_above_the_capturing_tenure(|clear| clear),
        (Ok(()), Alarm::Clear),
        "the clear is admitted"
    );
    let suffix = named_record().ancestry;
    let (read, alarm) = a_read_above_the_capturing_tenure(|clear| ShardRecord {
        ancestry: suffix,
        ..clear
    });
    assert_eq!(
        read,
        Err(StoreError::Regression(Regression::Checkpoint(shard()))),
        "an unnamed record that keeps a suffix"
    );
    assert_ne!(alarm, Alarm::Clear);
}

#[test]
fn negative_control_a_rule_that_admits_every_unnamed_record_admits_one_that_keeps_a_suffix() {
    let _planted = Planted::new(Break::AdmitsUnnamed);
    let suffix = named_record().ancestry;
    let admitted = a_read_above_the_capturing_tenure(|clear| ShardRecord {
        ancestry: suffix,
        ..clear
    });
    assert_eq!(
        admitted,
        (Ok(()), Alarm::Clear),
        "a rule that admits every unnamed record admits one that keeps a suffix"
    );
}

#[test]
fn a_checkpoint_of_an_epoch_no_session_holds_is_neither_dropped_nor_cleared_for_a_client() {
    for epoch in [0, 1, 3] {
        let impossible = NamedCheckpoint {
            session: (3 << 32) | epoch,
            ..NAMED
        };
        let store = seeded();
        put(
            &store,
            ShardRecord {
                checkpoint: Some(impossible),
                cut: 0,
                ancestry: Ancestry::default(),
                ..named_record()
            },
        );
        let log = MemLog::default();
        let mut owner = Client::open(store.clone(), log.clone()).unwrap();
        let read = owner.read::<ShardRecord>(key()).unwrap();
        let (committed, session) = activated_by(&mut owner, &read);
        assert_eq!(committed.value().attempts, 2, "epoch {epoch}");
        let unnamed = cleared_of(committed.value());
        assert!(!cleared(&impossible, &unnamed), "epoch {epoch}");
        let requests = store.0.borrow().requests(&key());
        assert_eq!(
            owner
                .drop_checkpoint(&committed, &session, impossible, ACCOUNT)
                .map(drop),
            Err(StoreError::Stale(crate::failover::retire::Stale::Target)),
            "epoch {epoch}"
        );
        assert_eq!(store.0.borrow().requests(&key()), requests);
        assert_eq!(stored(&store), *committed.value(), "epoch {epoch}");
        put(&store, unnamed);
        let reopened = Client::open(store.clone(), log).unwrap();
        for (name, mut client) in [("live", owner), ("reopened from the log", reopened)] {
            assert_eq!(
                client.read::<ShardRecord>(key()).map(drop),
                Err(StoreError::Regression(Regression::Checkpoint(shard()))),
                "epoch {epoch}, {name}"
            );
        }
    }
}

type Observed = (Result<(), StoreError>, Alarm);

fn a_form_acknowledged_unapplied_then_the_other_committed_at_its_version(
    clears_first: bool,
) -> Observed {
    use crate::storage::store::sim::Arm;
    let store = named_store();
    let (mut owner, committed, session) = restarted(&store);
    let target = Target::of(committed.value());
    let standby = Host::new(78).unwrap();
    let cleared = cleared_of(committed.value());
    let designated = ShardRecord {
        standby: Some(standby),
        ..*committed.value()
    };
    store.schedule(Arm::LostWrite);
    let (acknowledged, other) = match clears_first {
        true => (
            owner.drop_checkpoint(&committed, &session, NAMED, ACCOUNT),
            designated,
        ),
        false => (owner.designate(&committed, target, standby), cleared),
    };
    let acknowledged = acknowledged.expect("the store acknowledges the write");
    assert_eq!(
        stored(&store),
        *committed.value(),
        "the store kept the predecessor"
    );
    assert_ne!(
        acknowledged.value().checkpoint.is_some(),
        other.checkpoint.is_some()
    );
    put(&store, other);
    let item = store.0.borrow().current(&key()).cloned().unwrap();
    assert_eq!(
        (item.version, Target::of(&other)),
        (acknowledged.version(), Target::of(acknowledged.value())),
        "the other form holds the acknowledged version and (g, owner, E)"
    );
    let read = owner.read::<ShardRecord>(key()).map(drop);
    (read, owner.alarm())
}

#[test]
fn a_record_whose_checkpoint_presence_contradicts_the_one_observed_at_its_version_withdraws_the_client()
 {
    let refused = (
        Err(StoreError::Regression(Regression::Checkpoint(shard()))),
        Alarm::Checkpoint,
    );
    for clears_first in [true, false] {
        assert_eq!(
            a_form_acknowledged_unapplied_then_the_other_committed_at_its_version(clears_first),
            refused,
            "the clear acknowledged first: {clears_first}"
        );
    }
}

#[test]
fn negative_control_a_client_that_compares_no_presence_admits_both_contradicting_records() {
    let _planted = Planted::new(Break::IgnoresPresence);
    for clears_first in [true, false] {
        assert_eq!(
            a_form_acknowledged_unapplied_then_the_other_committed_at_its_version(clears_first),
            (Ok(()), Alarm::Clear),
            "the clear acknowledged first: {clears_first}"
        );
    }
}

/// A client that opens on a log holding its predecessor's marks and no presence, as the reload of a format 2 log
/// leaves it, takes its first observation as given: behind an acknowledged clear that the store did not apply it
/// admits a record at the marked version and `(g, E)` that names the checkpoint, and that first observation at
/// the unchanged mark is one write of its log. The client that holds the acknowledged clear refuses the record.
#[test]
fn a_client_opened_on_a_log_with_no_presence_takes_its_first_observation_as_given_and_records_it() {
    use crate::storage::store::sim::Arm;
    use crate::storage::store_tests::Counted;
    let store = named_store();
    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let (committed, session) = activated_by(&mut owner, &read);
    store.schedule(Arm::LostWrite);
    let acknowledged = owner
        .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
        .unwrap();
    let designated = ShardRecord {
        standby: Some(Host::new(78).unwrap()),
        ..*committed.value()
    };
    put(&store, designated);
    let bare = Counted {
        log: unobserved(&log),
        ..Counted::default()
    };
    let mut opened = Client::open(store.clone(), bare.clone()).unwrap();
    let writes = bare.writes.get();
    let read = opened.read::<ShardRecord>(key()).unwrap();
    assert_eq!(
        (read.version(), *read.value()),
        (acknowledged.version(), designated)
    );
    assert_eq!(opened.alarm(), Alarm::Clear);
    assert_eq!(
        bare.writes.get(),
        writes + 1,
        "the first observation at the marked version and value is one log write"
    );
    assert!(opened.read::<ShardRecord>(key()).is_ok(), "the reread");
    assert_eq!(
        bare.writes.get(),
        writes + 1,
        "a reread of the version, the value and the presence writes no log record"
    );
    assert_eq!(
        owner.read::<ShardRecord>(key()).map(drop),
        Err(StoreError::Regression(Regression::Checkpoint(shard()))),
        "the client that holds the acknowledged clear refuses the same record"
    );
}

fn a_clear_read_behind_a_newer_observed_checkpoint(attempts: u32) -> Observed {
    let store = named_store();
    let (mut owner, committed, _) = restarted(&store);
    let newer = NamedCheckpoint {
        session: (3 << 32) | 4,
        ..NAMED
    };
    let renamed = ShardRecord {
        checkpoint: Some(newer),
        ..*committed.value()
    };
    put(&store, renamed);
    let observed = owner.read::<ShardRecord>(key()).unwrap();
    assert_eq!(observed.value().checkpoint, Some(newer));
    let bumped = ShardRecord {
        attempts,
        ..renamed
    };
    if bumped != renamed {
        put(&store, bumped);
    }
    let unnamed = cleared_of(&bumped);
    assert!(cleared(&NAMED, &unnamed), "the adopted floor admits it");
    put(&store, unnamed);
    let read = owner.read::<ShardRecord>(key()).map(drop);
    (read, owner.alarm())
}

#[test]
fn an_unnamed_record_at_the_capturing_attempt_of_a_newer_observed_checkpoint_withdraws_the_client()
{
    assert_eq!(
        a_clear_read_behind_a_newer_observed_checkpoint(2),
        (
            Err(StoreError::Regression(Regression::Checkpoint(shard()))),
            Alarm::Checkpoint
        )
    );
    assert_eq!(
        a_clear_read_behind_a_newer_observed_checkpoint(3),
        (Ok(()), Alarm::Clear),
        "a clear above the observed checkpoint's capturing attempt is admitted"
    );
}

/// An owner's acknowledged write that the store did not apply leaves its mark at a version the store then gives
/// another form: `first`, the clear where the owner designated a standby and the designation, which names the
/// checkpoint, where it cleared. A client then opens on the owner's log, with `kept`, or on a log that holds the
/// owner's marks and no presence, and reads `first` and then `second`, the other form at that version. Returns
/// both answers, each with the client's alarm behind it.
fn a_reopened_client_reads_one_form_and_then_the_other_at_its_marked_version(
    clears_first: bool,
    kept: bool,
) -> [Observed; 2] {
    use crate::storage::store::sim::Arm;
    let store = named_store();
    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let (committed, session) = activated_by(&mut owner, &read);
    let target = Target::of(committed.value());
    let standby = Host::new(78).unwrap();
    let cleared = cleared_of(committed.value());
    let designated = ShardRecord {
        standby: Some(standby),
        ..*committed.value()
    };
    store.schedule(Arm::LostWrite);
    let (acknowledged, first, second) = match clears_first {
        true => (
            owner.drop_checkpoint(&committed, &session, NAMED, ACCOUNT),
            designated,
            cleared,
        ),
        false => (
            owner.designate(&committed, target, standby),
            cleared,
            designated,
        ),
    };
    let acknowledged = acknowledged.expect("the store acknowledges the write");
    let predecessor = store.0.borrow().clone();
    put(&store, first);
    let log = if kept { log } else { unobserved(&log) };
    let mut reopened = Client::open(store.clone(), log).unwrap();
    let item = store.0.borrow().current(&key()).cloned().unwrap();
    assert_eq!(item.version, acknowledged.version());
    let read = reopened.read::<ShardRecord>(key()).map(drop);
    let first = (read, reopened.alarm());
    *store.0.borrow_mut() = predecessor;
    put(&store, second);
    let item = store.0.borrow().current(&key()).cloned().unwrap();
    assert_eq!(item.version, acknowledged.version());
    let read = reopened.read::<ShardRecord>(key()).map(drop);
    [first, (read, reopened.alarm())]
}

/// A client that reopens on its predecessor's log holds the presence that predecessor last observed. Behind an
/// acknowledged designation that the store did not apply it refuses the clear at the marked version, and behind
/// an acknowledged clear the record there that names the dropped checkpoint: each withdraws it at its first read.
#[test]
fn a_reopened_client_refuses_the_early_clear_and_the_dropped_name_at_its_marked_version() {
    let refused = (
        Err(StoreError::Regression(Regression::Checkpoint(shard()))),
        Alarm::Checkpoint,
    );
    let withdrawn = (Err(StoreError::Withdrawn), Alarm::Checkpoint);
    for clears_first in [true, false] {
        assert_eq!(
            a_reopened_client_reads_one_form_and_then_the_other_at_its_marked_version(
                clears_first,
                true
            ),
            [refused, withdrawn],
            "the clear acknowledged first: {clears_first}"
        );
    }
}

/// On a log that holds the predecessor's marks and no presence the client takes the first form as given, and
/// that read records the presence it then compares: the other form at the marked version withdraws it.
#[test]
fn a_read_at_the_marked_version_records_the_presence_a_client_opened_with_none_then_compares() {
    for clears_first in [true, false] {
        assert_eq!(
            a_reopened_client_reads_one_form_and_then_the_other_at_its_marked_version(
                clears_first,
                false
            ),
            [
                (Ok(()), Alarm::Clear),
                (
                    Err(StoreError::Regression(Regression::Checkpoint(shard()))),
                    Alarm::Checkpoint
                )
            ],
            "the clear acknowledged first: {clears_first}"
        );
    }
}

#[test]
fn a_plain_replace_over_a_flipped_record_names_no_checkpoint_of_the_generation_before() {
    use crate::failover::records::SuccessorRule;
    let store = named_store();
    let (mut owner, committed, session) = restarted(&store);
    let dropped = owner
        .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
        .unwrap();
    owner.flip(&dropped).unwrap();
    let flipped = owner.read::<ShardRecord>(key()).unwrap();
    let fresh = *flipped.value();
    assert_eq!(
        (fresh.generation.get(), fresh.attempts, fresh.checkpoint),
        (dropped.value().generation.get() + 1, 0, None)
    );
    let naming = |checkpoint| ShardRecord {
        checkpoint: Some(checkpoint),
        ..fresh
    };
    let later_capture = NamedCheckpoint {
        capture: NAMED.capture + 1,
        ..NAMED
    };
    let mut other = client(&store);
    let reread = other.read::<ShardRecord>(key()).unwrap();
    let refused = Err(StoreError::Successor(SuccessorRule::Checkpoint));
    let requests = store.0.borrow().requests(&key());
    for named in [NAMED, later_capture] {
        for (writer, read) in [(&mut owner, &flipped), (&mut other, &reread)] {
            assert_eq!(writer.replace(read, naming(named)).map(drop), refused);
            let all = writer.replace_all([(read, naming(named))]);
            assert_eq!(all.len(), 1);
            assert_eq!(all.into_iter().next().unwrap().map(drop), refused);
        }
    }
    assert_eq!(
        store.0.borrow().requests(&key()),
        requests,
        "each refusal comes before any request"
    );
    assert_eq!(stored(&store), fresh);
    let own = NamedCheckpoint {
        session: (fresh.generation.get() << 32) | 2,
        ..NAMED
    };
    let published = owner.replace(&flipped, naming(own)).unwrap();
    assert_eq!(published.value().checkpoint, Some(own));
    assert_eq!(stored(&store), naming(own));
}

type Cleared = Result<Option<NamedCheckpoint>, StoreError>;

fn a_capture_at_generation(generation: u32) -> (Result<(), StoreError>, Cleared, Cleared) {
    let generation = ShardGeneration::new(u64::from(generation)).unwrap();
    let captured = NamedCheckpoint {
        session: (generation.get() << 32) | 2,
        ..NAMED
    };
    let store = seeded();
    put(
        &store,
        ShardRecord {
            generation,
            checkpoint: Some(captured),
            cut: 0,
            ancestry: Ancestry::default(),
            ..named_record()
        },
    );
    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let bump = owner.bump(&read).unwrap();
    let committed = bump.committed().clone();
    let target = Target::of(committed.value());
    assert_eq!(
        (committed.value().attempts, committed.value().checkpoint),
        (2, Some(captured)),
        "{generation:?}"
    );
    let unnamed = cleared_of(committed.value());
    let requests = store.0.borrow().requests(&key());
    let dropped = match Session::activate(bump) {
        Ok(session) => owner.drop_checkpoint(&committed, &session, captured, ACCOUNT),
        Err(refusal) => {
            assert_eq!(refusal, crate::storage::SessionRefusal::GenerationExhausted);
            let written = dropped(committed.value(), target, captured, ACCOUNT);
            Err(StoreError::from(written.expect_err("the rule refuses")))
        }
    };
    assert_eq!(
        dropped.is_ok(),
        cleared(&captured, &unnamed),
        "the writer and the predicate agree at {generation:?}"
    );
    match &dropped {
        Ok(written) => assert_eq!((*written.value(), stored(&store)), (unnamed, unnamed)),
        Err(_) => {
            assert_eq!(
                store.0.borrow().requests(&key()),
                requests,
                "the refusal comes before any request"
            );
            assert_eq!(stored(&store), *committed.value());
        }
    }
    let floor = stored(&store);
    put(&store, unnamed);
    assert!(crate::storage::store_tests::stored(&store).0 > committed.version());
    assert_eq!((floor.generation, floor.attempts), (generation, 2));
    let mut reopened = Client::open(store.clone(), log).unwrap();
    let observed = |client: &mut Client<Shared, MemLog>| {
        (client.read::<ShardRecord>(key())).map(|read| read.value().checkpoint)
    };
    let live = observed(&mut owner);
    (dropped.map(drop), live, observed(&mut reopened))
}

#[test]
fn a_checkpoint_of_the_reserved_generation_is_neither_dropped_nor_cleared_for_a_client() {
    let regressed = Err(StoreError::Regression(Regression::Checkpoint(shard())));
    assert_eq!(
        a_capture_at_generation(u32::MAX),
        (
            Err(StoreError::Stale(crate::failover::retire::Stale::Target)),
            regressed,
            regressed
        ),
        "no session activates at the reserved generation"
    );
    for ordinary in [3, u32::MAX - 1] {
        assert_eq!(
            a_capture_at_generation(ordinary),
            (Ok(()), Ok(None), Ok(None)),
            "generation {ordinary}"
        );
    }
    let above = ShardRecord {
        attempts: u32::MAX,
        ..cleared_of(&named_record())
    };
    for (epoch, admitted) in [(0xFFFF_FFFC, true), (0xFFFF_FFFE, false)] {
        let captured = NamedCheckpoint {
            session: (3 << 32) | epoch,
            ..NAMED
        };
        assert_eq!(cleared(&captured, &above), admitted, "epoch {epoch:#x}");
    }
}

#[test]
fn a_plain_replace_over_the_cleared_record_refuses_a_checkpoint_of_a_later_session_or_another_generation()
 {
    use crate::failover::records::SuccessorRule;
    let store = named_store();
    let (mut owner, committed, session) = restarted(&store);
    let dropped = owner
        .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
        .unwrap();
    let cleared = *dropped.value();
    let (generation, epoch) = (cleared.generation.get(), 2 * u64::from(cleared.attempts));
    assert_eq!((generation, epoch), (3, 4));
    let of = |generation: u64, epoch: u64| NamedCheckpoint {
        session: (generation << 32) | epoch,
        ..NAMED
    };
    let naming = |checkpoint| ShardRecord {
        checkpoint: Some(checkpoint),
        ancestry: Ancestry::default(),
        ..cleared
    };
    let mut fresh = client(&store);
    let reread = fresh.read::<ShardRecord>(key()).unwrap();
    let refused = Err(StoreError::Successor(SuccessorRule::Checkpoint));
    let requests = store.0.borrow().requests(&key());
    let foreign = [
        of(generation, epoch + 2),
        of(
            generation,
            u64::from(crate::net::ownership::ActivatedEpoch::MAX),
        ),
        of(generation - 1, epoch),
        of(generation + 1, epoch),
    ];
    for named in foreign {
        for (writer, read) in [(&mut owner, &dropped), (&mut fresh, &reread)] {
            assert_eq!(
                writer.replace(read, naming(named)).map(drop),
                refused,
                "{named:?}"
            );
            let all = writer.replace_all([(read, naming(named))]);
            assert_eq!(all.len(), 1);
            assert_eq!(
                all.into_iter().next().unwrap().map(drop),
                refused,
                "{named:?}"
            );
        }
    }
    assert_eq!(
        store.0.borrow().requests(&key()),
        requests,
        "each refusal comes before any request"
    );
    assert_eq!(stored(&store), cleared);
    let own = of(generation, epoch);
    let published = fresh.replace(&reread, naming(own)).unwrap();
    assert_eq!(published.value().checkpoint, Some(own));
    assert_eq!(stored(&store), naming(own));
}

/// One open client commits the clear of `NAMED` at attempt 2. Another writer then moves the record twice at that
/// attempt: a designation, and the record `candidate` returns for it. The client's next read finds that record two
/// versions above its acknowledged clear, at the same generation and `E`.
fn a_read_two_versions_above_an_acknowledged_clear(
    candidate: impl Fn(ShardRecord) -> ShardRecord,
) -> Observed {
    let store = named_store();
    let (mut owner, committed, session) = restarted(&store);
    let cleared = owner
        .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
        .unwrap();
    assert_eq!(cleared.value().checkpoint, None, "the clear committed");
    let designated = ShardRecord {
        standby: Some(Host::new(78).unwrap()),
        ..*cleared.value()
    };
    put(&store, designated);
    let named = candidate(designated);
    put(&store, named);
    let item = store.0.borrow().current(&key()).cloned().unwrap();
    assert!(
        item.version > cleared.version(),
        "a strictly higher version"
    );
    assert_eq!(
        (named.generation, named.attempts),
        (cleared.value().generation, cleared.value().attempts),
        "the same generation and E, so no value mark refuses the read"
    );
    let read = owner.read::<ShardRecord>(key()).map(drop);
    (read, owner.alarm())
}

/// A client that observed an unnamed record at a nonzero `E` refuses a later record of the generation that names a
/// checkpoint of an older session than that record's: the exact checkpoint it saw cleared, with its slot and
/// units, which the adopted floor admits as its own. A capture of the observed tenure is admitted.
#[test]
fn a_record_that_names_the_cleared_checkpoint_again_above_the_observed_clear_withdraws_the_client()
{
    let again = a_read_two_versions_above_an_acknowledged_clear(|unnamed| ShardRecord {
        checkpoint: Some(NAMED),
        ancestry: Ancestry::default(),
        ..unnamed
    });
    assert_eq!(
        again,
        (
            Err(StoreError::Regression(Regression::Checkpoint(shard()))),
            Alarm::Checkpoint
        ),
        "the exact cleared checkpoint at a higher version"
    );
    let restored = named_record();
    let whole = a_read_two_versions_above_an_acknowledged_clear(|unnamed| ShardRecord {
        checkpoint: restored.checkpoint,
        cut: restored.cut,
        ancestry: restored.ancestry,
        ..unnamed
    });
    assert_eq!(
        whole,
        (
            Err(StoreError::Regression(Regression::Checkpoint(shard()))),
            Alarm::Checkpoint
        ),
        "the cleared checkpoint with its cut and ancestry"
    );
    let captured = a_read_two_versions_above_an_acknowledged_clear(|unnamed| {
        let session = (unnamed.generation.get() << 32) | u64::from(2 * unnamed.attempts);
        ShardRecord {
            checkpoint: Some(NamedCheckpoint { session, ..NAMED }),
            ancestry: Ancestry::default(),
            ..unnamed
        }
    });
    assert_eq!(
        captured,
        (Ok(()), Alarm::Clear),
        "a capture of the observed tenure"
    );
}

/// The checkpoint a tenure of attempt 2 captured, which the client of these cases observes and never adopts.
const NEWER: NamedCheckpoint = NamedCheckpoint {
    session: (3 << 32) | 4,
    ..NAMED
};

/// The client adopts `NAMED` by its own bump to attempt 2 and then reads a record another writer committed, which
/// names `NEWER`. `then` writes the store's next state from the record that named `NEWER` and the store's state
/// before that record, and the client reads once more.
fn a_read_behind_an_observed_newer_checkpoint(
    then: impl FnOnce(&Shared, ShardRecord, crate::storage::store::sim::SimStore),
) -> Observed {
    let store = named_store();
    let (mut owner, committed, _) = restarted(&store);
    let before = store.0.borrow().clone();
    let renamed = ShardRecord {
        checkpoint: Some(NEWER),
        ..*committed.value()
    };
    put(&store, renamed);
    let observed = owner.read::<ShardRecord>(key()).unwrap();
    assert_eq!(observed.value().checkpoint, Some(NEWER));
    assert_eq!(owner.alarm(), Alarm::Clear);
    then(&store, renamed, before);
    let read = owner.read::<ShardRecord>(key()).map(drop);
    (read, owner.alarm())
}

/// `NAMED` again, on the record that named `NEWER`, under another standby.
fn older_again(renamed: ShardRecord) -> ShardRecord {
    ShardRecord {
        checkpoint: Some(NAMED),
        standby: Some(Host::new(78).unwrap()),
        ..renamed
    }
}

/// The client compares the whole checkpoint it last observed, apart from the one it adopted. With `NAMED` adopted
/// and `NEWER` only observed, a record that names `NAMED` at the version and `(g, E)` of the one that named `NEWER`
/// withdraws the client at that read, and so does one at a higher version of the generation, and one that names
/// `NEWER`'s `(session, capture)` under another slot.
#[test]
fn a_record_that_names_an_older_checkpoint_than_the_one_last_observed_withdraws_the_client() {
    let refused = (
        Err(StoreError::Regression(Regression::Checkpoint(shard()))),
        Alarm::Checkpoint,
    );
    let at_the_version = a_read_behind_an_observed_newer_checkpoint(|store, renamed, before| {
        let marked = store.0.borrow().current(&key()).cloned().unwrap().version;
        *store.0.borrow_mut() = before;
        put(store, older_again(renamed));
        let item = store.0.borrow().current(&key()).cloned().unwrap();
        assert_eq!(item.version, marked, "the observed record's version");
    });
    assert_eq!(at_the_version, refused, "the adopted one at the version");
    let above = a_read_behind_an_observed_newer_checkpoint(|store, renamed, _| {
        put(store, older_again(renamed));
    });
    assert_eq!(above, refused, "the adopted one at a higher version");
    let reslotted = a_read_behind_an_observed_newer_checkpoint(|store, renamed, _| {
        let other = NamedCheckpoint {
            slot: NEWER.slot + 1,
            ..NEWER
        };
        put(
            store,
            ShardRecord {
                checkpoint: Some(other),
                standby: Some(Host::new(78).unwrap()),
                ..renamed
            },
        );
    });
    assert_eq!(
        reslotted, refused,
        "the observed capture under another slot"
    );
    let variants = [
        (
            "an earlier capture of the observed session",
            NamedCheckpoint {
                capture: NEWER.capture - 1,
                ..NEWER
            },
        ),
        (
            "the observed capture under another unit count",
            NamedCheckpoint {
                units: NEWER.units + 1,
                ..NEWER
            },
        ),
    ];
    for (row, variant) in variants {
        assert!(
            (variant.session, variant.capture) > (NAMED.session, NAMED.capture),
            "{row}: later than the adopted checkpoint"
        );
        let above = a_read_behind_an_observed_newer_checkpoint(|store, renamed, _| {
            let standby = Some(Host::new(78).unwrap());
            put(
                store,
                ShardRecord {
                    checkpoint: Some(variant),
                    standby,
                    ..renamed
                },
            );
        });
        assert_eq!(above, refused, "{row}");
    }
    let at_the_version = a_read_behind_an_observed_newer_checkpoint(|store, renamed, before| {
        let marked = store.0.borrow().current(&key()).cloned().unwrap().version;
        *store.0.borrow_mut() = before;
        let other = NamedCheckpoint {
            slot: NEWER.slot + 1,
            ..NEWER
        };
        put(
            store,
            ShardRecord {
                checkpoint: Some(other),
                ..renamed
            },
        );
        let item = store.0.borrow().current(&key()).cloned().unwrap();
        assert_eq!(item.version, marked, "the observed record's version");
    });
    assert_eq!(
        at_the_version, refused,
        "the observed capture under another slot at the marked version"
    );
}

/// The controls of the comparison with the last observed checkpoint: a repeated read of the same record, a later
/// capture of the observed session, and a clear behind the observed checkpoint's capturing attempt are admitted.
#[test]
fn control_the_observed_checkpoint_admits_its_own_record_a_later_capture_and_its_clear() {
    let admitted = (Ok(()), Alarm::Clear);
    let repeated = a_read_behind_an_observed_newer_checkpoint(|_, _, _| {});
    assert_eq!(repeated, admitted, "the same record again");
    let later = a_read_behind_an_observed_newer_checkpoint(|store, renamed, _| {
        let later = NamedCheckpoint {
            capture: NEWER.capture + 1,
            ..NEWER
        };
        put(
            store,
            ShardRecord {
                checkpoint: Some(later),
                ..renamed
            },
        );
    });
    assert_eq!(later, admitted, "a later capture");
    let cleared = a_read_behind_an_observed_newer_checkpoint(|store, renamed, _| {
        let bumped = ShardRecord {
            attempts: 3,
            ..renamed
        };
        put(store, bumped);
        put(store, cleared_of(&bumped));
    });
    assert_eq!(cleared, admitted, "a clear behind the capturing attempt");
}

struct History {
    store: Shared,
    observer: Client<Shared, MemLog>,
    writer: Client<Shared, MemLog>,
    mark: Read<ShardRecord>,
}

impl History {
    fn behind_an_acknowledged_clear() -> Self {
        let store = named_store();
        let (mut observer, committed, session) = restarted(&store);
        let cleared = observer
            .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
            .unwrap();
        assert_eq!(cleared.value().checkpoint, None, "the clear committed");
        let writer = client(&store);
        Self {
            store,
            observer,
            writer,
            mark: cleared,
        }
    }

    fn behind_an_observed_name() -> Self {
        let store = named_store();
        let (observer, cleared, _) = restarted(&store);
        assert_eq!(cleared.value().checkpoint, Some(NAMED), "the name stands");
        assert_eq!(observer.alarm(), Alarm::Clear);
        let writer = client(&store);
        Self {
            store,
            observer,
            writer,
            mark: cleared,
        }
    }

    fn written(&mut self) -> Read<ShardRecord> {
        self.writer.read::<ShardRecord>(key()).unwrap()
    }

    fn flip(&mut self) {
        let read = self.written();
        self.writer.flip(&read).unwrap();
    }

    fn bump(&mut self) {
        let read = self.written();
        self.writer.bump(&read).unwrap();
    }

    fn own_capture(record: &ShardRecord) -> NamedCheckpoint {
        NamedCheckpoint {
            session: (record.generation.get() << 32) | u64::from(2 * record.attempts.max(1)),
            ..NAMED
        }
    }

    fn publish(&mut self) -> NamedCheckpoint {
        let capture = Self::own_capture(self.written().value());
        self.publish_of(capture)
    }

    fn publish_of(&mut self, capture: NamedCheckpoint) -> NamedCheckpoint {
        let read = self.written();
        let suffixes = read.value().ancestry;
        let next = ShardRecord {
            checkpoint: Some(capture),
            ancestry: Ancestry::new(suffixes.as_slice()).unwrap(),
            ..*read.value()
        };
        self.writer.replace(&read, next).unwrap();
        capture
    }

    fn raw(&mut self, edit: impl FnOnce(ShardRecord) -> ShardRecord) {
        put(&self.store, edit(stored(&self.store)));
    }

    fn observe(&mut self) -> ShardRecord {
        let read = self.observer.read::<ShardRecord>(key()).unwrap();
        assert_eq!(self.observer.alarm(), Alarm::Clear);
        *read.value()
    }

    fn gain(&self) -> u64 {
        let item = self.store.0.borrow().current(&key()).cloned().unwrap();
        item.version.get() - self.mark.version().get()
    }

    fn read(mut self) -> Observed {
        assert!(stored(&self.store).checkpoint.is_some(), "a named record");
        let before = self.observer.watermark().clone();
        let read = self.observer.read::<ShardRecord>(key()).map(drop);
        assert!(
            read.is_ok() || *self.observer.watermark() == before,
            "a refused read leaves the mark as it was"
        );
        (read, self.observer.alarm())
    }
}

fn naming(capture: NamedCheckpoint) -> impl FnOnce(ShardRecord) -> ShardRecord {
    move |unnamed| ShardRecord {
        checkpoint: Some(capture),
        ancestry: Ancestry::default(),
        ..unnamed
    }
}

fn withdrawn() -> Observed {
    (
        Err(StoreError::Regression(Regression::Checkpoint(shard()))),
        Alarm::Checkpoint,
    )
}

const ADMITTED: Observed = (Ok(()), Alarm::Clear);

#[test]
fn a_record_of_the_next_generation_that_names_the_cleared_checkpoint_withdraws_the_client_that_cleared_it()
 {
    let mut history = History::behind_an_acknowledged_clear();
    history.flip();
    history.raw(naming(NAMED));
    assert_eq!(history.gain(), 2, "the flip's commit, then the name's");
    assert_eq!(
        history.read(),
        withdrawn(),
        "a session below the observed clear's g·2^32 + 2E, named at generation g + 1 and E = 0"
    );
}

#[test]
fn a_record_that_names_the_cleared_checkpoint_behind_an_observed_flip_withdraws_the_client() {
    let mut history = History::behind_an_acknowledged_clear();
    history.flip();
    let flipped = history.observe();
    assert_eq!((flipped.attempts, flipped.checkpoint), (0, None));
    history.raw(naming(NAMED));
    assert_eq!(
        history.read(),
        withdrawn(),
        "a session below (g + 1)·2^32, named behind the observed unnamed record of g + 1 at E = 0"
    );
    let mut history = History::behind_an_acknowledged_clear();
    let generation = history.mark.value().generation.get();
    let displaced = NamedCheckpoint {
        session: (generation << 32) | 200,
        ..NAMED
    };
    let floor = (generation << 32) | u64::from(2 * history.mark.value().attempts);
    assert!(displaced.session >= floor, "at or above the clear's floor");
    history.flip();
    history.observe();
    history.raw(|flipped| ShardRecord {
        standby: Some(Host::new(78).unwrap()),
        ..flipped
    });
    history.raw(naming(displaced));
    assert_eq!(history.gain(), 3, "the name, two versions above the flip");
    assert_eq!(
        history.read(),
        withdrawn(),
        "a session of generation g that the clear's floor admits, behind the observed flip"
    );
}

#[test]
fn a_record_of_the_next_generation_that_names_a_session_of_the_displaced_generation_withdraws_the_client()
 {
    let mut history = History::behind_an_acknowledged_clear();
    let displaced = NamedCheckpoint {
        session: (history.mark.value().generation.get() << 32) | 200,
        ..NAMED
    };
    let floor = (history.mark.value().generation.get() << 32) | 4;
    assert!(
        displaced.session >= floor,
        "above the observed clear's floor"
    );
    history.flip();
    history.raw(naming(displaced));
    assert_eq!(history.gain(), 2, "the flip's commit, then the name's");
    assert_eq!(
        history.read(),
        withdrawn(),
        "a session of generation g above the clear's floor, named at generation g + 1"
    );
}

#[test]
fn a_record_of_the_next_generation_that_names_the_cleared_checkpoint_behind_an_observed_publication_withdraws_the_client()
 {
    let mut history = History::behind_an_acknowledged_clear();
    let published = history.publish();
    assert_eq!(history.observe().checkpoint, Some(published));
    history.flip();
    history.raw(naming(NAMED));
    assert_eq!(
        history.read(),
        withdrawn(),
        "the cleared checkpoint named at g + 1 behind an observed capture of generation g"
    );
}

#[test]
fn a_record_of_the_next_generation_that_names_the_observed_checkpoint_of_the_displaced_generation_withdraws_the_client()
 {
    let mut history = History::behind_an_observed_name();
    history.flip();
    history.raw(naming(NAMED));
    assert_eq!(history.gain(), 2, "the flip's commit, then the name's");
    assert_eq!(
        history.read(),
        withdrawn(),
        "the observed checkpoint of generation g named at generation g + 1"
    );
}

#[test]
fn a_bump_that_names_a_checkpoint_one_version_above_an_observed_unnamed_record_withdraws_the_client()
 {
    let mut history = History::behind_an_acknowledged_clear();
    history.raw(|unnamed| {
        let bumped = bumped(&unnamed).unwrap();
        naming(History::own_capture(&bumped))(bumped)
    });
    assert_eq!(
        history.gain(),
        1,
        "one commit raises E and names a checkpoint"
    );
    assert_eq!(
        history.read(),
        withdrawn(),
        "a capture of the bumped session, one version above the unnamed record"
    );
}

#[test]
fn a_flip_that_names_a_checkpoint_one_version_above_an_observed_unnamed_record_withdraws_the_client()
 {
    let mut history = History::behind_an_acknowledged_clear();
    history.raw(|unnamed| {
        let flipped = flipped(&unnamed).unwrap();
        naming(History::own_capture(&flipped))(flipped)
    });
    assert_eq!(
        history.gain(),
        1,
        "one commit raises g and names a checkpoint"
    );
    assert_eq!(
        history.read(),
        withdrawn(),
        "a session of generation g + 1, one version above the unnamed record of g"
    );
}

#[test]
fn a_bump_that_names_another_checkpoint_one_version_above_an_observed_name_withdraws_the_client() {
    let mut history = History::behind_an_observed_name();
    history.raw(|named| {
        let bumped = bumped(&named).unwrap();
        naming(History::own_capture(&bumped))(bumped)
    });
    assert_eq!(
        history.gain(),
        1,
        "one commit raises E and names a checkpoint"
    );
    let named = stored(&history.store).checkpoint.expect("a name");
    assert!(
        (named.session, named.capture) > (NAMED.session, NAMED.capture),
        "a later capture than the observed one, which the floors admit"
    );
    assert_eq!(
        history.read(),
        withdrawn(),
        "a capture of the bumped session, one version above the observed name"
    );
}

#[test]
fn a_flip_that_names_a_checkpoint_one_version_above_an_observed_name_withdraws_the_client() {
    let mut history = History::behind_an_observed_name();
    history.raw(|named| {
        let flipped = flipped(&named).unwrap();
        naming(History::own_capture(&flipped))(flipped)
    });
    assert_eq!(
        history.gain(),
        1,
        "one commit raises g and names a checkpoint"
    );
    let stored = stored(&history.store);
    assert_eq!(
        stored.checkpoint.map(|named| named.session >> 32),
        Some(stored.generation.get()),
        "a session of the new generation, which the floors admit"
    );
    assert_eq!(
        history.read(),
        withdrawn(),
        "a session of generation g + 1, one version above the observed name of g"
    );
}

#[test]
fn a_successor_write_that_keeps_the_observed_checkpoint_withdraws_the_client_that_wrote_it() {
    use crate::failover::loss::tests::single_reach::single;
    use crate::failover::loss::tests::{Plant, with_plant};
    let named = ShardRecord {
        checkpoint: Some(NAMED),
        cut: 5,
        ..single(Reach::Instance)
    };
    let volume = VolumeId::new("vol-0c").unwrap();
    for kept in [false, true] {
        let store = seeded();
        put(&store, named);
        let mut decider = client(&store);
        let read = decider.read::<ShardRecord>(key()).unwrap();
        assert_eq!(decider.alarm(), Alarm::Clear, "the name stands");
        let commits = store.0.borrow().commit_count(&key());
        let written = match kept {
            true => with_plant(Plant::KeepsCheckpoint, || {
                decider.supersede(&read, volume, named.owner)
            }),
            false => decider.supersede(&read, volume, named.owner),
        }
        .map(drop);
        assert_eq!(
            store.0.borrow().commit_count(&key()),
            commits + 1,
            "the store commits the successor write, kept checkpoint: {kept}"
        );
        let after = stored(&store);
        assert_eq!(
            (after.generation.get(), after.attempts, after.checkpoint),
            (named.generation.get() + 1, 0, kept.then_some(NAMED)),
            "the stored record of g + 1 at E = 0, kept checkpoint: {kept}"
        );
        let expected = match kept {
            true => withdrawn(),
            false => ADMITTED,
        };
        assert_eq!(
            (written, decider.alarm()),
            expected,
            "the observed checkpoint of generation g named at generation g + 1 by the client's own write: {kept}"
        );
        assert_eq!(decider.withdrawn(), kept);
    }
}

#[test]
fn control_each_first_name_a_writer_commits_above_an_observed_record_is_admitted() {
    type Steps = fn(&mut History);
    let rows: [(&str, Steps); 9] = [
        ("the dropping attempt's publication, adjacent", |h| {
            h.publish();
        }),
        ("a bump and its publication, the bump unread", |h| {
            h.bump();
            h.publish();
        }),
        ("a flip, a bump and its publication, all unread", |h| {
            h.flip();
            h.bump();
            h.publish();
        }),
        ("a flip, two bumps and a publication, all unread", |h| {
            h.flip();
            h.bump();
            h.bump();
            h.publish();
        }),
        ("an observed flip, then a bump and its publication", |h| {
            h.flip();
            h.observe();
            h.bump();
            h.publish();
        }),
        ("an observed flip, then two bumps and a publication", |h| {
            h.flip();
            h.observe();
            h.bump();
            h.bump();
            h.publish();
        }),
        ("a flip and a first name of its generation at E = 0", |h| {
            h.flip();
            h.publish();
        }),
        (
            "an observed flip, then a first name of its generation's lowest session",
            |h| {
                h.flip();
                let base = h.observe().generation.get() << 32;
                let lowest = NamedCheckpoint {
                    session: base,
                    ..NAMED
                };
                assert_eq!(h.publish_of(lowest).session, base);
            },
        ),
        (
            "an observed publication, then a flip, a bump and a publication",
            |h| {
                h.publish();
                h.observe();
                h.flip();
                h.bump();
                h.publish();
            },
        ),
    ];
    for (row, steps) in rows {
        let mut history = History::behind_an_acknowledged_clear();
        steps(&mut history);
        assert_eq!(history.read(), ADMITTED, "{row}");
    }
    let mut history = History::behind_an_observed_name();
    history.flip();
    history.bump();
    history.publish();
    assert_eq!(
        history.read(),
        ADMITTED,
        "behind an observed name: a flip, a bump and a publication"
    );
    let mut history = History::behind_an_observed_name();
    history.bump();
    history.publish();
    assert_eq!(
        history.gain(),
        2,
        "the bump's commit, then the publication's"
    );
    assert_eq!(
        history.read(),
        ADMITTED,
        "behind an observed name: a bump and its publication"
    );
    let mut history = History::behind_an_observed_name();
    history.flip();
    history.publish();
    assert_eq!(history.gain(), 2, "the flip's commit, then the name's");
    assert_eq!(
        history.read(),
        ADMITTED,
        "behind an observed name: a flip and a first name of its generation"
    );
    let mut history = History::behind_an_observed_name();
    history.bump();
    assert_eq!(stored(&history.store).checkpoint, Some(NAMED));
    assert_eq!(history.gain(), 1, "the bump's commit");
    assert_eq!(
        history.read(),
        ADMITTED,
        "behind an observed name: a bump that carries the checkpoint"
    );
}

#[test]
fn a_drop_refuses_a_read_of_another_shard_or_another_active_volume_before_any_request() {
    use crate::failover::records::Record;
    use crate::storage::store::{Outcome, Store, Write};
    let stale = Err(StoreError::Stale(crate::failover::retire::Stale::Target));
    let other = Shard::new(shard().get() + 1).unwrap();
    let requests = |store: &Shared| {
        let store = store.0.borrow();
        (store.requests(&key()), store.requests(&Key::Shard(other)))
    };

    let store = named_store();
    let (mut owner, committed, session) = restarted(&store);
    let foreign = ShardRecord {
        shard: other,
        ..*committed.value()
    };
    let created = store
        .clone()
        .write(&Key::Shard(other), &Write::Create(foreign.encode()));
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    let read = owner.read::<ShardRecord>(Key::Shard(other)).unwrap();
    assert_eq!(
        (
            Target::of(read.value()),
            read.value().checkpoint,
            read.value().active
        ),
        (session.target(), Some(NAMED), session.active()),
        "premise: the other shard's read equals the tenure's in every field but the shard"
    );
    let before = requests(&store);
    assert_eq!(
        owner
            .drop_checkpoint(&read, &session, NAMED, ACCOUNT)
            .map(drop),
        stale,
        "a read of another shard"
    );
    assert_eq!(requests(&store), before, "the refusal precedes any request");
    let stored_other = owner.read::<ShardRecord>(Key::Shard(other)).unwrap();
    assert_eq!(
        (*stored_other.value(), stored(&store)),
        (foreign, *committed.value()),
        "neither shard's record changed"
    );

    let moved = ShardRecord {
        active: crate::failover::records::VolumeId::new("vol-0c").unwrap(),
        ..*committed.value()
    };
    put(&store, moved);
    let read = owner.read::<ShardRecord>(key()).unwrap();
    assert_eq!(
        (
            read.value().shard,
            Target::of(read.value()),
            read.value().checkpoint
        ),
        (session.shard(), session.target(), Some(NAMED)),
        "premise: the read equals the tenure's in every field but the active volume"
    );
    let before = requests(&store);
    assert_eq!(
        owner
            .drop_checkpoint(&read, &session, NAMED, ACCOUNT)
            .map(drop),
        stale,
        "a read that names another active volume"
    );
    assert_eq!(requests(&store), before, "the refusal precedes any request");
    assert_eq!(stored(&store), moved, "the record keeps its checkpoint");

    let store = named_store();
    let (mut owner, committed, session) = restarted(&store);
    let dropped = owner.drop_checkpoint(&committed, &session, NAMED, ACCOUNT);
    assert_eq!(
        dropped.map(|read| *read.value()),
        Ok(cleared_of(committed.value())),
        "control: the tenure's own read drops"
    );
}

#[test]
fn a_plain_replace_over_a_named_record_names_only_an_activated_session_of_the_generation_up_to_the_current_one()
 {
    use crate::failover::records::{Record, SuccessorRule};
    use crate::storage::store::{Outcome, Store, Write};
    let refused = Err(StoreError::Successor(SuccessorRule::Checkpoint));
    let other = Shard::new(shard().get() + 1).unwrap();
    let store = named_store();
    let beside = ShardRecord {
        shard: other,
        ..record()
    };
    let created = store
        .clone()
        .write(&Key::Shard(other), &Write::Create(beside.encode()));
    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    let unrelated = |client: &mut Client<Shared, MemLog>| {
        (client.read::<ShardRecord>(Key::Shard(other))).map(|read| *read.value())
    };
    let presence = |client: &mut Client<Shared, MemLog>| {
        (client.read::<ShardRecord>(key())).map(|read| read.value().checkpoint)
    };
    let of_epoch = |epoch: u64| NamedCheckpoint {
        session: (3 << 32) | epoch,
        ..NAMED
    };

    let log = MemLog::default();
    let mut adopter = Client::open(store.clone(), log.clone()).unwrap();
    let read = adopter.read::<ShardRecord>(key()).unwrap();
    assert_eq!(
        (read.value().attempts, read.value().checkpoint),
        (1, Some(NAMED)),
        "premise: the record stands at E = 1 and names the session of epoch 2"
    );
    let unactivated = [
        ("an odd epoch", of_epoch(3)),
        ("a session above the current one", of_epoch(4)),
        (
            "a session of the next generation",
            NamedCheckpoint {
                session: (4 << 32) | 2,
                ..NAMED
            },
        ),
        (
            "a session of the reserved generation",
            NamedCheckpoint {
                session: (u64::from(u32::MAX) << 32) | 2,
                ..NAMED
            },
        ),
    ];
    let requests = store.0.borrow().requests(&key());
    for (what, named) in unactivated {
        let renamed = ShardRecord {
            checkpoint: Some(named),
            ..*read.value()
        };
        assert_eq!(
            adopter.replace(&read, renamed).map(drop),
            refused,
            "{what}: {named:?}"
        );
        let all = adopter.replace_all([(&read, renamed)]);
        assert_eq!(
            all.into_iter().map(|one| one.map(drop)).collect::<Vec<_>>(),
            vec![refused],
            "{what}, through replace_all: {named:?}"
        );
    }
    assert_eq!(
        store.0.borrow().requests(&key()),
        requests,
        "each refusal comes before any request"
    );
    assert_eq!(stored(&store), *read.value(), "the record keeps its name");
    assert_eq!(adopter.alarm(), Alarm::Clear);

    let later = NamedCheckpoint {
        capture: NAMED.capture + 1,
        ..NAMED
    };
    let recaptured = ShardRecord {
        checkpoint: Some(later),
        ..*read.value()
    };
    let acknowledged = adopter.replace(&read, recaptured).unwrap();
    assert_eq!(
        acknowledged.value().checkpoint,
        Some(later),
        "a later capture of the named session commits"
    );
    let mut reader = client(&store);
    assert_eq!(presence(&mut reader), Ok(Some(later)));

    let mut writer = client(&store);
    let read = writer.read::<ShardRecord>(key()).unwrap();
    let bumped = writer.bump(&read).unwrap().committed().clone();
    let current = of_epoch(4);
    let renamed = ShardRecord {
        checkpoint: Some(current),
        ..*bumped.value()
    };
    let published = writer.replace(&bumped, renamed).unwrap();
    assert_eq!(
        published.value().checkpoint,
        Some(current),
        "behind the bump the current session's capture commits over the older session's name"
    );
    let (committed, session) = activated_by(&mut writer, &published);
    let dropped = writer
        .drop_checkpoint(&committed, &session, current, ACCOUNT)
        .unwrap();
    assert_eq!(*dropped.value(), cleared_of(committed.value()));

    let mut reopened = Client::open(store.clone(), log).unwrap();
    let clients = [
        ("the reader that skipped the replacement", &mut reader),
        (
            "the client whose own replace adopted the older name",
            &mut adopter,
        ),
        ("that client reopened on its log", &mut reopened),
    ];
    for (who, client) in clients {
        assert_eq!(presence(client), Ok(None), "{who} admits the clear");
        assert_eq!(client.alarm(), Alarm::Clear, "{who}");
        assert_eq!(unrelated(client), Ok(beside), "{who} reads another shard");
    }
}

/// The single-reach format encodes a record whose standby and spare are unset, so `single_reach` clears both.
fn single_reach(record: ShardRecord) -> ShardRecord {
    ShardRecord {
        reach: crate::failover::records::Reach::Instance,
        standby: None,
        spare: None,
        ..record
    }
}

#[test]
fn a_create_names_only_an_activated_session_of_the_generation_up_to_the_current_one_and_its_creator_admits_a_later_clear()
 {
    use crate::failover::records::CodecError;
    let refused = Err(StoreError::Codec(CodecError::Field));
    let named = ShardRecord {
        attempts: 1,
        checkpoint: Some(NAMED),
        ..record()
    };
    let of_session = |session: u64| NamedCheckpoint { session, ..NAMED };
    let foreign = [
        (
            "a session of the generation before",
            of_session((2 << 32) | 2),
        ),
        ("an odd epoch", of_session((3 << 32) | 1)),
        ("a session above the current one", of_session((3 << 32) | 4)),
        (
            "a session of the next generation",
            of_session((4 << 32) | 2),
        ),
    ];
    for (what, checkpoint) in foreign {
        let store = Shared::new();
        let log = MemLog::default();
        let mut creator = Client::open(store.clone(), log.clone()).unwrap();
        let record = ShardRecord {
            checkpoint: Some(checkpoint),
            ..named
        };
        assert_eq!(
            creator.create_shard(record).map(drop),
            refused,
            "{what}: {checkpoint:?}"
        );
        assert_eq!(
            creator.create(key(), record).map(drop),
            refused,
            "{what}, through create: {checkpoint:?}"
        );
        assert_eq!(
            creator.create_shard(single_reach(record)).map(drop),
            refused,
            "{what}, a single-reach record: {checkpoint:?}"
        );
        assert_eq!(
            store.0.borrow().keys().count(),
            0,
            "{what}: each refusal comes before any write"
        );
        assert!(
            log.held().shard_mark(shard()).is_none() && creator.alarm() == Alarm::Clear,
            "{what}: the refused create raises no mark for the shard"
        );
    }

    let store = Shared::new();
    assert_eq!(
        client(&store).create_shard(single_reach(named)).map(drop),
        Err(StoreError::Codec(CodecError::Version)),
        "control: a single-reach record at generation 3 is refused for its generation, behind the check of its name"
    );
    let first = ShardRecord {
        generation: ShardGeneration::new(1).unwrap(),
        checkpoint: Some(of_session((1 << 32) | 2)),
        ..single_reach(named)
    };
    let created = client(&store).create_shard(first).unwrap();
    assert_eq!(
        (created.value().reach, created.value().checkpoint),
        (crate::failover::records::Reach::Instance, first.checkpoint),
        "control: a single-reach record at generation 1 that names its current session's capture is created"
    );

    let store = Shared::new();
    let log = MemLog::default();
    let mut creator = Client::open(store.clone(), log.clone()).unwrap();
    let created = creator.create_shard(named).unwrap();
    assert_eq!(
        created.value().checkpoint,
        Some(NAMED),
        "control: a capture of an activated session of the record's generation, at its current session, is created"
    );
    let mut writer = client(&store);
    let read = writer.read::<ShardRecord>(key()).unwrap();
    let bumped = writer.bump(&read).unwrap().committed().clone();
    let current = of_session((3 << 32) | 4);
    let renamed = ShardRecord {
        checkpoint: Some(current),
        ..*bumped.value()
    };
    let published = writer.replace(&bumped, renamed).unwrap();
    let (committed, session) = activated_by(&mut writer, &published);
    let dropped = writer
        .drop_checkpoint(&committed, &session, current, ACCOUNT)
        .unwrap();
    assert_eq!(*dropped.value(), cleared_of(committed.value()));
    let mut reopened = Client::open(store.clone(), log).unwrap();
    let clients = [
        ("the live creator", &mut creator),
        ("the creator reopened on its log", &mut reopened),
    ];
    for (who, client) in clients {
        let presence = (client.read::<ShardRecord>(key())).map(|read| read.value().checkpoint);
        assert_eq!(presence, Ok(None), "control: {who} admits the clear");
        assert_eq!(client.alarm(), Alarm::Clear, "control: {who}");
    }
}

#[test]
fn a_changed_name_within_an_earlier_generation_the_record_already_names_is_refused() {
    use crate::failover::records::SuccessorRule;
    let earlier = |epoch: u64| NamedCheckpoint {
        session: (2 << 32) | epoch,
        ..NAMED
    };
    let store = seeded();
    let stale = ShardRecord {
        attempts: 3,
        checkpoint: Some(earlier(2)),
        ..record()
    };
    put(&store, stale);
    let mut writer = client(&store);
    let read = writer.read::<ShardRecord>(key()).unwrap();
    assert_eq!(
        (read.value().generation.get(), read.value().checkpoint),
        (3, Some(earlier(2))),
        "premise: a stored record of generation 3 that names a session of generation 2 decodes"
    );
    let requests = store.0.borrow().requests(&key());
    let renamed = ShardRecord {
        checkpoint: Some(earlier(4)),
        ..*read.value()
    };
    assert_eq!(
        writer.replace(&read, renamed).map(drop),
        Err(StoreError::Successor(SuccessorRule::Checkpoint)),
        "a later, activated name of generation 2, below the current session, is of another generation than the record's"
    );
    assert_eq!(store.0.borrow().requests(&key()), requests);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OddName {
    FirstAtAttemptsZero,
    AlreadyStanding,
}

fn a_valid_clear_read_by_a_client_that_last_observed_an_odd_epoch_name(
    how: OddName,
) -> [Observed; 3] {
    let odd = NamedCheckpoint {
        session: (3 << 32) | 3,
        ..NAMED
    };
    let store = seeded();
    match how {
        OddName::FirstAtAttemptsZero => {
            let mut first = client(&store);
            let read = first.read::<ShardRecord>(key()).unwrap();
            assert_eq!((read.value().attempts, read.value().checkpoint), (0, None));
            let naming = ShardRecord {
                checkpoint: Some(odd),
                ..*read.value()
            };
            first
                .replace(&read, naming)
                .expect("a record at attempts 0 takes a first name of its generation");
        }
        OddName::AlreadyStanding => put(
            &store,
            ShardRecord {
                checkpoint: Some(odd),
                ..record()
            },
        ),
    }
    let log = MemLog::default();
    let mut reader = Client::open(store.clone(), log.clone()).unwrap();
    let observed = reader.read::<ShardRecord>(key()).unwrap();
    assert_eq!(observed.value().checkpoint, Some(odd), "{how:?}");

    let mut writer = client(&store);
    let read = writer.read::<ShardRecord>(key()).unwrap();
    let once = writer.bump(&read).unwrap().committed().clone();
    let twice = writer.bump(&once).unwrap().committed().clone();
    assert_eq!(
        (twice.value().attempts, twice.value().checkpoint),
        (2, Some(odd)),
        "{how:?}: each bump carries the name"
    );
    let current = NamedCheckpoint {
        session: (3 << 32) | 4,
        ..NAMED
    };
    let renamed = ShardRecord {
        checkpoint: Some(current),
        ..*twice.value()
    };
    let published = writer
        .replace(&twice, renamed)
        .expect("the current session's capture commits over the odd-epoch name");
    let (committed, session) = activated_by(&mut writer, &published);
    let dropped = writer
        .drop_checkpoint(&committed, &session, current, ACCOUNT)
        .expect("the tenure drops the checkpoint its record names");
    assert!(
        cleared(&current, dropped.value()) && stored(&store) == *dropped.value(),
        "{how:?}: the committed record is the clear of the checkpoint it named"
    );
    let parked = read_by(&mut reader);
    let mut reopened = Client::open(store.clone(), log.clone()).unwrap();
    let behind_the_restart = read_by(&mut reopened);
    let later = ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            session: session.get(),
            ..NAMED
        }),
        ancestry: Ancestry::default(),
        ..*dropped.value()
    };
    writer
        .replace(&dropped, later)
        .expect("the tenure publishes its own capture over the clear");
    let mut restored = Client::open(store.clone(), log).unwrap();
    [parked, behind_the_restart, read_by(&mut restored)]
}

#[test]
fn a_valid_clear_withdraws_a_client_that_last_observed_an_odd_epoch_name_taken_at_attempts_zero_or_already_standing()
 {
    for how in [OddName::FirstAtAttemptsZero, OddName::AlreadyStanding] {
        assert_eq!(
            a_valid_clear_read_by_a_client_that_last_observed_an_odd_epoch_name(how)[0],
            (
                Err(StoreError::Regression(Regression::Checkpoint(shard()))),
                Alarm::Checkpoint
            ),
            "{how:?}"
        );
    }
}

#[test]
fn a_client_opened_over_the_log_of_one_that_a_valid_clear_withdrew_behind_an_odd_epoch_name_is_refused_until_a_later_name_commits()
 {
    for how in [OddName::FirstAtAttemptsZero, OddName::AlreadyStanding] {
        assert_eq!(
            a_valid_clear_read_by_a_client_that_last_observed_an_odd_epoch_name(how),
            [withdrawn(), withdrawn(), ADMITTED],
            "{how:?}: the log keeps the observed name, and the tenure's next capture restores the client"
        );
    }
}

fn read_by(client: &mut Client<Shared, MemLog>) -> Observed {
    let read = client.read::<ShardRecord>(key()).map(drop);
    (read, client.alarm())
}

fn a_stale_designation_that_two_winners_apply_above_a_clear() -> [Observed; 3] {
    use crate::storage::store::sim::Arm;
    let store = named_store();
    let (mut dropper, committed, session) = restarted(&store);
    let mut stale = client(&store);
    let held = stale.read::<ShardRecord>(key()).unwrap();
    assert_eq!(held, committed, "both writers hold the read of one version");
    let cleared = dropper
        .drop_checkpoint(&committed, &session, NAMED, ACCOUNT)
        .unwrap();
    let mut observer = client(&store);
    let seen = observer.read::<ShardRecord>(key()).unwrap();
    assert_eq!(seen, cleared, "the observer reads the clear");
    let standby = Host::new(78).unwrap();
    store.schedule(Arm::DoubleWin);
    let designated = stale.designate(&held, Target::of(held.value()), standby);
    let named_again = ShardRecord {
        standby: Some(standby),
        ..*held.value()
    };
    assert_eq!(
        crate::storage::store_tests::stored(&store),
        (cleared.version().next().unwrap(), named_again),
        "the store applied the designation one version above the clear"
    );
    [
        (designated.map(drop), stale.alarm()),
        read_by(&mut dropper),
        read_by(&mut observer),
    ]
}

#[test]
fn a_stale_write_that_two_winners_apply_above_a_clear_withdraws_the_client_that_adopted_the_cleared_checkpoint_and_one_that_observed_the_clear()
 {
    let version = Err(StoreError::Regression(Regression::Value(key())));
    assert_eq!(
        a_stale_designation_that_two_winners_apply_above_a_clear(),
        [(version, Alarm::Regression), withdrawn(), withdrawn()],
        "the stale write's client, the clear's writer, a reader of the clear that adopted no checkpoint"
    );
}

const LATER: NamedCheckpoint = NamedCheckpoint {
    session: (3 << 32) | 4,
    ..NAMED
};

struct ThreeWrites {
    store: Shared,
    across: Client<Shared, MemLog>,
    owner: Client<Shared, MemLog>,
    dropped: Result<(), StoreError>,
    two_winners: Option<(Client<Shared, MemLog>, Client<Shared, MemLog>)>,
}

impl ThreeWrites {
    fn above_an_observed_name(two_winners: bool) -> Self {
        use crate::storage::store::sim::Arm;
        let store = named_store();
        let mut across = client(&store);
        let observed = across.read::<ShardRecord>(key()).unwrap();
        assert_eq!(
            (observed.value().attempts, observed.value().checkpoint),
            (1, Some(NAMED))
        );
        let (mut owner, committed, session) = restarted(&store);
        if !two_winners {
            let confirmed = owner.confirm_shard(&committed).unwrap();
            assert_eq!(confirmed.read().value(), committed.value());
            let dropped = owner.drop_checkpoint(confirmed.read(), &session, NAMED, ACCOUNT);
            return Self {
                store,
                across,
                owner,
                dropped: dropped.map(drop),
                two_winners: None,
            };
        }
        let mut dropper = client(&store);
        let held = dropper.read::<ShardRecord>(key()).unwrap();
        assert_eq!(held, committed, "both writers hold the read of one version");
        let published = ShardRecord {
            checkpoint: Some(LATER),
            ..*committed.value()
        };
        owner.replace(&committed, published).unwrap();
        let mut observer = client(&store);
        let seen = observer.read::<ShardRecord>(key()).unwrap();
        assert_eq!(seen.value().checkpoint, Some(LATER));
        store.schedule(Arm::DoubleWin);
        let dropped = dropper.drop_checkpoint(&held, &session, NAMED, ACCOUNT);
        Self {
            store,
            across,
            owner,
            dropped: dropped.map(drop),
            two_winners: Some((dropper, observer)),
        }
    }
}

#[test]
fn limit_a_reader_across_three_versions_admits_a_stale_drop_that_erased_a_later_checkpoint_as_the_valid_clear_it_equals_at_both_ends()
 {
    use crate::storage::store_tests::stored as end;
    let honest = ThreeWrites::above_an_observed_name(false);
    let mut stale = ThreeWrites::above_an_observed_name(true);
    assert_eq!(honest.dropped, Ok(()), "the tenure's own drop commits");
    assert_eq!(
        end(&honest.store),
        end(&stale.store),
        "both histories end at one version and one record"
    );
    let unnamed = end(&stale.store).1;
    assert!(cleared(&NAMED, &unnamed) && !cleared(&LATER, &unnamed));
    let (dropper, mut observer) = stale.two_winners.take().unwrap();
    let version = Err(StoreError::Regression(Regression::Value(key())));
    assert_eq!(
        [
            (stale.dropped, dropper.alarm()),
            read_by(&mut stale.owner),
            read_by(&mut observer),
        ],
        [(version, Alarm::Regression), withdrawn(), withdrawn()],
        "control: the stale drop's client, the later checkpoint's publisher and a reader of it"
    );
    for (history, mut reader) in [("honest", honest.across), ("stale", stale.across)] {
        assert_eq!(read_by(&mut reader), ADMITTED, "{history}");
    }
}

const KEPT: NamedCheckpoint = NamedCheckpoint {
    session: (3 << 32) | 10,
    ..NAMED
};

/// The standby that the first record of [`TwoTakeovers`] names, and the one a designation names in its place.
fn standbys() -> (Host, Host) {
    (Host::new(77).unwrap(), Host::new(78).unwrap())
}

/// Two takeovers of one tenure. The first standby holds its read of the record at `E = 5` that names it and no
/// checkpoint, behind an earlier drop for [`ACCOUNT`]'s reason. Above that read the owner publishes [`KEPT`], and
/// `successor` takes over with the name kept: the first standby by a second read, or the other one behind a designation
/// that names it. A case then sends the takeover that the first read conditions, `late`, which carries the account that
/// a drop of [`KEPT`] for the same reason stores.
struct TwoTakeovers<S> {
    late: (Client<S, MemLog>, Read<ShardRecord>),
    winner: Client<S, MemLog>,
    taken: crate::storage::store::Bumped,
}

impl<S: crate::storage::store::Store + Clone> TwoTakeovers<S> {
    /// `through` is the store that the two standbys' clients reach `store` by.
    fn above_an_unnamed_record(store: &Shared, through: &S, successor: Host) -> Self {
        let (first, _) = standbys();
        let unnamed = ShardRecord {
            attempts: 5,
            standby: Some(first),
            ancestry: Ancestry::accounting(ACCOUNT).unwrap(),
            ..record()
        };
        put(store, unnamed);
        let open = || Client::open(through.clone(), MemLog::default()).unwrap();
        let mut late = open();
        let held = late.read::<ShardRecord>(key()).unwrap();
        let mut owner = client(store);
        let read = owner.read::<ShardRecord>(key()).unwrap();
        assert_eq!(held.value(), read.value());
        let mut named = owner.replace(&read, naming(KEPT)(unnamed)).unwrap();
        if successor != first {
            let target = Target::of(named.value());
            named = owner.designate(&named, target, successor).unwrap();
        }
        let mut winner = open();
        let read = winner.read::<ShardRecord>(key()).unwrap();
        assert_eq!(read.value(), named.value());
        let target = Target::of(read.value());
        let taken = winner.take_over(&read, target, successor).unwrap();
        Self {
            late: (late, held),
            winner,
            taken,
        }
    }

    /// Sends the takeover of the first read and returns its result with its client's alarm.
    fn send_late(&mut self) -> Observed {
        let (late, held) = &mut self.late;
        let (first, _) = standbys();
        let sent = late.take_over(held, Target::of(held.value()), first);
        (sent.map(drop), late.alarm())
    }
}

/// What a client observes whose write commits at another version than the one after its condition's, and one
/// that reads the shard record below its mark.
fn regressed() -> Observed {
    let value = Err(StoreError::Regression(Regression::Value(key())));
    (value, Alarm::Regression)
}

#[test]
fn limit_a_client_admits_a_stale_takeover_of_another_host_that_two_winners_apply_one_version_above_its_own_as_the_clear_of_the_checkpoint_it_kept_until_its_poll_deposes_it()
 {
    use crate::failover::poll::{Holder, Reads, Verdict};
    use crate::failover::poll_tests::{owner, polled};
    use crate::storage::store::sim::Arm;
    use crate::storage::store_tests::stored as end;
    let (first, second) = standbys();
    let (honest, stale) = (seeded(), seeded());
    let mut plain = TwoTakeovers::above_an_unnamed_record(&honest, &honest, second);
    let mut contended = TwoTakeovers::above_an_unnamed_record(&stale, &stale, second);
    let won = contended.taken.committed().clone();
    assert_eq!(&won, plain.taken.committed());
    let clear = cleared_of(won.value());
    put(&honest, clear);
    stale.schedule(Arm::DoubleWin);
    let late = contended.send_late();
    let above = won.version().next().unwrap();
    let other = ShardRecord {
        owner: first,
        ..clear
    };
    assert_eq!(
        [end(&honest), end(&stale)],
        [(above, clear), (above, other)],
        "one version above the winner's takeover: its clear, and a record that differs in the owner alone"
    );
    assert_eq!(
        [late, read_by(&mut plain.winner)],
        [regressed(), ADMITTED],
        "control: the stale write's client, and the winner's read of the clear of the checkpoint it kept"
    );
    assert_eq!(
        read_by(&mut contended.winner),
        ADMITTED,
        "limit: the winner's mark names no owner"
    );
    let holder = Holder {
        host: second,
        ..owner()
    };
    for (store, verdict) in [(&honest, Verdict::Unobserved), (&stale, Verdict::Deposed)] {
        let shard = stored(store);
        let reads = Reads {
            shard: Some(&shard),
            ..Reads::default()
        };
        assert_eq!(
            polled(&holder, Target::of(won.value()), Ok(()), &reads),
            verdict,
            "the winner's poll over the shard record alone"
        );
    }
}

#[test]
fn limit_a_client_admits_its_own_stale_takeover_that_two_winners_apply_above_its_second_one_as_the_clear_it_equals_byte_for_byte()
 {
    use crate::storage::store::sim::Arm;
    let (first, _) = standbys();
    let (honest, stale) = (seeded(), seeded());
    let mut plain = TwoTakeovers::above_an_unnamed_record(&honest, &honest, first);
    let mut contended = TwoTakeovers::above_an_unnamed_record(&stale, &stale, first);
    let won = plain.taken.committed().clone();
    assert_eq!(&won, contended.taken.committed());
    stale.schedule(Arm::DoubleWin);
    assert_eq!(
        [contended.send_late(), read_by(&mut contended.winner)],
        [regressed(), ADMITTED],
        "the stale write's client, and limit: the client whose second takeover kept the checkpoint"
    );
    let session = Session::activate(plain.taken).unwrap();
    let clear = plain.winner.drop_checkpoint(&won, &session, KEPT, ACCOUNT);
    assert_eq!(
        clear.map(|clear| clear.version()),
        Ok(won.version().next().unwrap()),
        "the tenure's own drop commits one version above its takeover"
    );
    let item = |store: &Shared| store.0.borrow().current(&key()).cloned().unwrap();
    assert_eq!(
        item(&stale),
        item(&honest),
        "control: the stale takeover stands at the version and with the bytes of the tenure's own drop"
    );
}

/// A store over a [`Shared`] that applies one write against that write's own version condition, as the write's
/// request states it. Once `unconditioned` is set, the next exact-version write replaces its record, whatever
/// version the record holds, at the version after the one the write expects: the `ver` that the production
/// request of that write stores. Every later read of the key returns that item.
#[derive(Clone)]
struct AsRequested {
    inner: Shared,
    unconditioned: std::rc::Rc<std::cell::Cell<bool>>,
    replaced: std::rc::Rc<std::cell::RefCell<Option<(Key, crate::storage::store::Item)>>>,
}

impl crate::storage::store::Store for AsRequested {
    fn read(
        &mut self,
        key: &Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        match &*self.replaced.borrow() {
            Some((of, item)) if of == key => Ok(Some(item.clone())),
            _ => self.inner.read(key),
        }
    }

    fn write(
        &mut self,
        key: &Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        use crate::storage::store::{Item, Outcome, Write};
        match write {
            Write::Exact { expect, value } if self.unconditioned.take() => {
                let version = expect.next().unwrap();
                let value = value.clone();
                *self.replaced.borrow_mut() = Some((*key, Item { version, value }));
                Outcome::Committed(version)
            }
            _ => self.inner.write(key, write),
        }
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

#[test]
fn a_stale_takeover_that_the_store_applies_at_the_version_its_request_carries_stands_below_the_mark_of_the_client_that_won_above_it_and_withdraws_that_client()
 {
    use crate::failover::records::Record;
    let (first, second) = standbys();
    let store = seeded();
    let table = AsRequested {
        inner: store.clone(),
        unconditioned: Default::default(),
        replaced: Default::default(),
    };
    let mut contended = TwoTakeovers::above_an_unnamed_record(&store, &table, second);
    let (held, won) = (&contended.late.1, contended.taken.committed().clone());
    let requested = held.version().next().unwrap();
    let other = ShardRecord {
        owner: first,
        ..cleared_of(won.value())
    };
    table.unconditioned.set(true);
    assert_eq!(
        contended.send_late(),
        ADMITTED,
        "the reply names the version the write expects to commit at, and its client keeps it"
    );
    let (_, replaced) = table.replaced.borrow().clone().unwrap();
    assert_eq!(
        (replaced.version, ShardRecord::decode(&replaced.value).ok()),
        (requested, Some(other)),
        "the store holds the stale takeover at the version after its read"
    );
    assert!(requested < won.version(), "below the winner's mark");
    let read = contended.winner.read::<ShardRecord>(key()).map(drop);
    assert_eq!(
        (read, contended.winner.alarm()),
        regressed(),
        "the winner's next read"
    );
}
