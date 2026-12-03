use super::plant::{BREAK, Break};
use super::*;
use crate::failover::records::Suffix;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Alarm, Client, Key, Read, Refusal, Regression, StoreError};
use crate::storage::store_tests::{client, record, seeded, shard};

const NAMED: NamedCheckpoint = NamedCheckpoint {
    slot: 1,
    session: (3 << 32) | 2,
    capture: 1,
    units: 4,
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

fn restarted(store: &Shared) -> (Client<Shared, MemLog>, Read<ShardRecord>) {
    let mut owner = client(store);
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let bumped = owner.bump(&read).unwrap();
    let committed = bumped.committed().clone();
    (owner, committed)
}

fn cleared_of(read: &ShardRecord) -> ShardRecord {
    ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..*read
    }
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
    let written = dropped(&read, target, NAMED);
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
            dropped(&read, target, named),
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
    let (mut owner, committed) = restarted(&store);
    let target = Target::of(committed.value());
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
            .drop_checkpoint(&committed, target, NamedCheckpoint { slot: 9, ..NAMED })
            .map(drop),
        Err(StoreError::Stale(crate::failover::retire::Stale::Target))
    );
    assert_eq!(
        store.0.borrow().requests(&key()),
        requests,
        "each refusal comes before any request"
    );
    let commits = store.0.borrow().commit_count(&key());
    let dropped = owner.drop_checkpoint(&committed, target, NAMED).unwrap();
    assert_eq!(*dropped.value(), cleared_of(committed.value()));
    assert_eq!(dropped.version(), committed.version().next().unwrap());
    assert_eq!(stored(&store), cleared_of(committed.value()));
    assert_eq!(store.0.borrow().commit_count(&key()), commits + 1);
    assert_eq!(
        owner.drop_checkpoint(&committed, target, NAMED).map(drop),
        Err(StoreError::Refused(Refusal::Condition)),
        "the same read drops once"
    );
    assert_eq!(
        owner.drop_checkpoint(&dropped, target, NAMED).map(drop),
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
    let (mut owner, committed) = restarted(&store);
    let target = Target::of(committed.value());
    let dropped = owner.drop_checkpoint(&committed, target, NAMED).unwrap();
    let cleared = *dropped.value();
    let naming = |checkpoint| ShardRecord {
        checkpoint: Some(checkpoint),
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
    let (mut owner, committed) = restarted(&store);
    let target = Target::of(committed.value());
    let standby = Host::new(77).unwrap();
    let mut reconciler = client(&store);
    let read = reconciler.read::<ShardRecord>(key()).unwrap();
    let designated = reconciler
        .designate(&read, target, Host::new(78).unwrap())
        .unwrap();
    assert_eq!(
        owner.drop_checkpoint(&committed, target, NAMED).map(drop),
        Err(StoreError::Refused(Refusal::Condition)),
        "a designation moved the record"
    );
    assert_eq!(stored(&store), *designated.value());

    for drop_first in [true, false] {
        let store = named_store();
        let (mut owner, committed) = restarted(&store);
        let target = Target::of(committed.value());
        let mut successor = client(&store);
        let read = successor.read::<ShardRecord>(key()).unwrap();
        assert_eq!(read.version(), committed.version());
        let commits = store.0.borrow().commit_count(&key());
        let (dropped, taken) = if drop_first {
            let dropped = owner.drop_checkpoint(&committed, target, NAMED).map(drop);
            (
                dropped,
                successor.take_over(&read, target, standby).map(drop),
            )
        } else {
            let taken = successor.take_over(&read, target, standby).map(drop);
            (
                owner.drop_checkpoint(&committed, target, NAMED).map(drop),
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
    let (mut owner, committed) = restarted(&store);
    let target = Target::of(committed.value());
    let other = Key::Shard(crate::net::ownership::Shard::new(shard().get() + 1).unwrap());
    reconciler
        .create_shard(ShardRecord {
            shard: crate::net::ownership::Shard::new(shard().get() + 1).unwrap(),
            ..record()
        })
        .map_err(|error| format!("{error:?}"))?;
    owner
        .drop_checkpoint(&committed, target, NAMED)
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
                ..cleared
            },
        );
        let read = client.read::<ShardRecord>(key()).map(drop);
        if read != Err(StoreError::Regression(Regression::Checkpoint(shard()))) {
            return Err(format!("{name}: {named:?} behind the clear read {read:?}"));
        }
        put(&store, cleared);
    }
    Ok(())
}

#[test]
fn a_withdrawn_client_refuses_the_drop_before_its_rule_and_before_any_request() {
    let store = named_store();
    let (mut owner, committed) = restarted(&store);
    let target = Target::of(committed.value());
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
            owner.drop_checkpoint(&committed, target, refused).map(drop),
            Err(StoreError::Withdrawn),
            "{refused:?}"
        );
    }
    assert_eq!(store.0.borrow().requests(&key()), requests);
    assert_eq!(stored(&store), *committed.value());
    let mut fresh = client(&store);
    let read = fresh.read::<ShardRecord>(key()).unwrap();
    assert!(fresh.drop_checkpoint(&read, target, NAMED).is_ok());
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
        let committed = owner.bump(&read).unwrap().committed().clone();
        let target = Target::of(committed.value());
        assert_eq!(committed.value().attempts, 2, "epoch {epoch}");
        let unnamed = cleared_of(committed.value());
        assert!(!cleared(&impossible, &unnamed), "epoch {epoch}");
        let requests = store.0.borrow().requests(&key());
        assert_eq!(
            owner
                .drop_checkpoint(&committed, target, impossible)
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
    let (mut owner, committed) = restarted(&store);
    let target = Target::of(committed.value());
    let standby = Host::new(78).unwrap();
    let cleared = cleared_of(committed.value());
    let designated = ShardRecord {
        standby: Some(standby),
        ..*committed.value()
    };
    store.schedule(Arm::LostWrite);
    let (acknowledged, other) = match clears_first {
        true => (owner.drop_checkpoint(&committed, target, NAMED), designated),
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

#[test]
fn a_client_opened_behind_the_acknowledged_clear_takes_its_first_observed_presence_as_given() {
    use crate::storage::store::sim::Arm;
    use crate::storage::store_tests::Counted;
    let store = named_store();
    let log = Counted::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let committed = owner.bump(&read).unwrap().committed().clone();
    let target = Target::of(committed.value());
    store.schedule(Arm::LostWrite);
    let acknowledged = owner.drop_checkpoint(&committed, target, NAMED).unwrap();
    let designated = ShardRecord {
        standby: Some(Host::new(78).unwrap()),
        ..*committed.value()
    };
    put(&store, designated);
    let mut reopened = Client::open(store.clone(), log.clone()).unwrap();
    let writes = log.writes.get();
    let read = reopened.read::<ShardRecord>(key()).unwrap();
    assert_eq!(
        (read.version(), *read.value()),
        (acknowledged.version(), designated)
    );
    assert_eq!(reopened.alarm(), Alarm::Clear);
    assert_eq!(
        log.writes.get(),
        writes,
        "a read at the marked version and value writes no log record"
    );
    assert_eq!(
        owner.read::<ShardRecord>(key()).map(drop),
        Err(StoreError::Regression(Regression::Checkpoint(shard()))),
        "the client that holds the acknowledged clear refuses the same record"
    );
}

fn a_clear_read_behind_a_newer_observed_checkpoint(attempts: u32) -> Observed {
    let store = named_store();
    let (mut owner, committed) = restarted(&store);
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

fn a_reopened_client_reads_one_form_and_then_the_other_at_its_marked_version(
    clears_first: bool,
) -> Observed {
    use crate::storage::store::sim::Arm;
    use crate::storage::store_tests::Counted;
    let store = named_store();
    let log = Counted::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let read = owner.read::<ShardRecord>(key()).unwrap();
    let committed = owner.bump(&read).unwrap().committed().clone();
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
            owner.drop_checkpoint(&committed, target, NAMED),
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
    let mut reopened = Client::open(store.clone(), log.clone()).unwrap();
    let read = reopened.read::<ShardRecord>(key()).unwrap();
    assert_eq!(
        (read.version(), *read.value()),
        (acknowledged.version(), first)
    );
    assert_eq!(reopened.alarm(), Alarm::Clear);
    *store.0.borrow_mut() = predecessor;
    put(&store, second);
    let item = store.0.borrow().current(&key()).cloned().unwrap();
    assert_eq!(item.version, acknowledged.version());
    let read = reopened.read::<ShardRecord>(key()).map(drop);
    (read, reopened.alarm())
}

#[test]
fn a_read_at_the_marked_version_records_the_presence_a_reopened_client_then_compares() {
    for clears_first in [true, false] {
        assert_eq!(
            a_reopened_client_reads_one_form_and_then_the_other_at_its_marked_version(clears_first),
            (
                Err(StoreError::Regression(Regression::Checkpoint(shard()))),
                Alarm::Checkpoint
            ),
            "the clear acknowledged first: {clears_first}"
        );
    }
}

#[test]
fn a_plain_replace_over_a_flipped_record_names_no_checkpoint_of_the_generation_before() {
    use crate::failover::records::SuccessorRule;
    let store = named_store();
    let (mut owner, committed) = restarted(&store);
    let target = Target::of(committed.value());
    let dropped = owner.drop_checkpoint(&committed, target, NAMED).unwrap();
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
    let committed = owner.bump(&read).unwrap().committed().clone();
    let target = Target::of(committed.value());
    assert_eq!(
        (committed.value().attempts, committed.value().checkpoint),
        (2, Some(captured)),
        "{generation:?}"
    );
    let unnamed = cleared_of(committed.value());
    let requests = store.0.borrow().requests(&key());
    let dropped = owner.drop_checkpoint(&committed, target, captured);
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
    let (mut owner, committed) = restarted(&store);
    let target = Target::of(committed.value());
    let dropped = owner.drop_checkpoint(&committed, target, NAMED).unwrap();
    let cleared = *dropped.value();
    let (generation, epoch) = (cleared.generation.get(), 2 * u64::from(cleared.attempts));
    assert_eq!((generation, epoch), (3, 4));
    let of = |generation: u64, epoch: u64| NamedCheckpoint {
        session: (generation << 32) | epoch,
        ..NAMED
    };
    let naming = |checkpoint| ShardRecord {
        checkpoint: Some(checkpoint),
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
