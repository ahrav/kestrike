//! The tests exercise takeover-fence refusals directly through `Reconciler` steps.

use crate::failover::attachments::InstanceId;
use crate::failover::reconcile::{
    Deposition, Listing, ReconcileError, Reconciler, Settle, StandbyGate,
};
use crate::failover::records::{EventKind, Host, Record, ShardRecord, VolumeRecord, VolumeState};
use crate::failover::restart::tests::{self as restart_tests, shard_now};
use crate::failover::retire::Target;
use crate::failover::takeover::tests::{
    b_host, c_host, d_host, instance_of, rewrite, shard_record, volume_now, with_c, with_c_and_b,
};
use crate::storage::store::sim::{AsReconciler, MemLog, Shared};
use crate::storage::store::{Client, Key, Outcome, Store, Write};
use crate::storage::store_tests::shard;

type Steps = Reconciler<AsReconciler<Shared>, MemLog>;

fn steps(store: &Shared) -> Steps {
    Reconciler::new(Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap())
}

fn world() -> Shared {
    restart_tests::store(shard_record(), with_c())
}

/// One exact-version write of the active volume's record with `edit` applied, as a writer outside the
/// reconciler under test makes it.
fn rewrite_volume(store: &Shared, edit: impl FnOnce(&mut VolumeRecord)) {
    let key = Key::Volume(shard_now(store).active);
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let mut record = VolumeRecord::decode(&item.value).unwrap();
    edit(&mut record);
    let write = Write::Exact {
        expect: item.version,
        value: record.encode(),
    };
    let committed = Store::write(&mut store.clone(), &key, &write);
    assert!(matches!(committed, Outcome::Committed(_)));
}

fn witness(steps: &mut Steps, store: &Shared) -> Result<Deposition, ReconcileError> {
    let record = shard_now(store);
    let standby = record.standby.unwrap_or(c_host());
    steps.deposition(
        &StandbyGate::qualified(),
        shard(),
        Target::of(&record),
        standby,
    )
}

fn ended() -> (Shared, Steps, Deposition) {
    let store = world();
    let mut steps = steps(&store);
    let first = witness(&mut steps, &store).unwrap();
    let owner = shard_now(&store).owner;
    steps
        .end_deposed(&StandbyGate::qualified(), &first, Some(instance_of(owner)))
        .unwrap();
    let behind = witness(&mut steps, &store).unwrap();
    (store, steps, behind)
}

fn owner_instance(store: &Shared) -> InstanceId {
    instance_of(shard_now(store).owner)
}

const SETTLE: Settle = Settle {
    requested: 10,
    settle: 5,
};

fn mark(
    steps: &mut Steps,
    witness: &Deposition,
    rows: [(u64, &[String]); 2],
    timing: Settle,
) -> Result<(), ReconcileError> {
    let listings = rows.map(|(at, instances)| Listing { at, instances });
    steps.mark_deposed(&StandbyGate::qualified(), witness, &listings, timing)
}

fn marked(store: &Shared) -> bool {
    let owner = shard_now(store).owner;
    volume_now(store).deposed(owner).is_some()
}

#[test]
fn two_settled_listings_that_omit_the_owners_instance_write_the_mark() {
    let (store, mut steps, witness) = ended();
    let other = [instance_of(c_host()).as_str().to_owned()];
    let wrote = mark(&mut steps, &witness, [(15, &other), (20, &other)], SETTLE);
    assert_eq!((wrote, marked(&store)), (Ok(()), true));
}

#[test]
fn a_first_listing_that_shows_the_owners_instance_writes_no_mark() {
    let (store, mut steps, witness) = ended();
    let shown = [owner_instance(&store).as_str().to_owned()];
    let wrote = mark(&mut steps, &witness, [(15, &shown), (20, &[])], SETTLE);
    assert_eq!(
        (wrote, marked(&store)),
        (Err(ReconcileError::Conflict), false)
    );
}

#[test]
fn a_second_listing_that_shows_the_owners_instance_writes_no_mark() {
    let (store, mut steps, witness) = ended();
    let shown = [owner_instance(&store).as_str().to_owned()];
    let wrote = mark(&mut steps, &witness, [(15, &[]), (20, &shown)], SETTLE);
    assert_eq!(
        (wrote, marked(&store)),
        (Err(ReconcileError::Conflict), false)
    );
}

#[test]
fn a_listing_with_a_row_that_is_no_instance_id_writes_no_mark() {
    let (store, mut steps, witness) = ended();
    let unread = [String::new()];
    let wrote = mark(&mut steps, &witness, [(15, &unread), (20, &[])], SETTLE);
    assert_eq!(
        (wrote, marked(&store)),
        (Err(ReconcileError::Conflict), false)
    );
}

#[test]
fn two_listings_closer_than_the_settle_time_write_no_mark() {
    let (store, mut steps, witness) = ended();
    let wrote = mark(&mut steps, &witness, [(15, &[]), (19, &[])], SETTLE);
    assert_eq!(
        (wrote, marked(&store)),
        (Err(ReconcileError::Conflict), false)
    );
}

#[test]
fn a_listing_inside_the_settle_time_of_the_last_request_writes_no_mark() {
    let (store, mut steps, witness) = ended();
    let wrote = mark(&mut steps, &witness, [(14, &[]), (20, &[])], SETTLE);
    assert_eq!(
        (wrote, marked(&store)),
        (Err(ReconcileError::Conflict), false)
    );
}

#[test]
fn a_settle_time_of_zero_writes_no_mark() {
    let (store, mut steps, witness) = ended();
    let timing = Settle {
        requested: 10,
        settle: 0,
    };
    let wrote = mark(&mut steps, &witness, [(15, &[]), (20, &[])], timing);
    assert_eq!(
        (wrote, marked(&store)),
        (Err(ReconcileError::Conflict), false)
    );
}

fn clean_mark(steps: &mut Steps, witness: &Deposition) -> Result<(), ReconcileError> {
    mark(steps, witness, [(15, &[]), (20, &[])], SETTLE)
}

fn moved_record_writes_no_mark(edit: impl FnOnce(ShardRecord) -> ShardRecord) {
    let (store, mut steps, witness) = ended();
    rewrite(&store, edit);
    let wrote = clean_mark(&mut steps, &witness);
    let owner = witness.owner();
    let marked = volume_now(&store).deposed(owner).is_some();
    assert_eq!((wrote, marked), (Err(ReconcileError::Stale), false));
}

#[test]
fn a_shard_record_at_another_attempt_count_writes_no_mark() {
    moved_record_writes_no_mark(|record| ShardRecord {
        attempts: record.attempts + 1,
        ..record
    });
}

#[test]
fn a_shard_record_that_names_another_standby_writes_no_mark() {
    moved_record_writes_no_mark(|record| ShardRecord {
        standby: Some(d_host()),
        ..record
    });
}

#[test]
fn a_shard_record_on_another_active_volume_writes_no_mark() {
    let other = crate::failover::records::VolumeId::new("vol-0d").unwrap();
    moved_record_writes_no_mark(|record| ShardRecord {
        active: other,
        ..record
    });
}

fn changed_entry_takes_no_mark(edit: impl FnOnce(&mut VolumeRecord)) {
    let (store, mut steps, witness) = ended();
    rewrite_volume(&store, edit);
    let wrote = clean_mark(&mut steps, &witness);
    assert_eq!(wrote, Err(ReconcileError::Conflict));
}

#[test]
fn an_owner_entry_whose_pair_is_dropped_takes_no_mark() {
    let owner = shard_record().owner;
    changed_entry_takes_no_mark(|volume| volume.pairs.retain(|pair| pair.host != owner));
}

#[test]
fn an_owner_entry_that_binds_another_instance_takes_no_mark() {
    let owner = shard_record().owner;
    changed_entry_takes_no_mark(|volume| {
        let own = volume.events.iter_mut().find(|event| event.host == owner);
        own.unwrap().instance = Some(instance_of(d_host()));
    });
}

#[test]
fn an_owner_entry_that_reads_live_again_takes_no_mark() {
    let owner = shard_record().owner;
    changed_entry_takes_no_mark(|volume| {
        let own = volume.events.iter_mut().find(|event| event.host == owner);
        own.unwrap().kind = EventKind::Attach;
    });
}

fn refused_deposition(
    volume: impl FnOnce(&mut VolumeRecord),
    asked: impl FnOnce(Target) -> (Target, Host),
) -> Option<ReconcileError> {
    let store = world();
    rewrite_volume(&store, volume);
    let (target, standby) = asked(Target::of(&shard_now(&store)));
    let mut steps = steps(&store);
    let gate = StandbyGate::qualified();
    steps.deposition(&gate, shard(), target, standby).err()
}

#[test]
fn a_deposition_reads_for_the_records_standby_alone() {
    let store = restart_tests::store(shard_record(), with_c_and_b());
    let mut steps = steps(&store);
    let target = Target::of(&shard_now(&store));
    let gate = StandbyGate::qualified();
    let refused = steps.deposition(&gate, shard(), target, b_host()).err();
    assert_eq!(refused, Some(ReconcileError::Conflict));
}

#[test]
fn a_deposition_refuses_a_standby_with_no_enrolled_pair() {
    let unenrolled = |volume: &mut VolumeRecord| volume.pairs.retain(|pair| pair.host != c_host());
    let refused = refused_deposition(unenrolled, |target| (target, c_host()));
    assert_eq!(refused, Some(ReconcileError::Conflict));
}

#[test]
fn a_deposition_refuses_a_retired_volume() {
    let retired = |volume: &mut VolumeRecord| volume.state = VolumeState::Retired;
    let refused = refused_deposition(retired, |target| (target, c_host()));
    assert_eq!(refused, Some(ReconcileError::Conflict));
}

#[test]
fn a_deposition_refuses_another_target_as_stale() {
    let later = |target: Target| {
        let asked = Target {
            attempts: target.attempts + 1,
            ..target
        };
        (asked, c_host())
    };
    let refused = refused_deposition(|_| (), later);
    assert_eq!(refused, Some(ReconcileError::Stale));
}

#[test]
fn a_live_owner_entry_gives_no_detach_witness() {
    let store = world();
    let owner = shard_now(&store).owner;
    rewrite_volume(&store, |volume| {
        let own = volume.events.iter_mut().find(|event| event.host == owner);
        own.unwrap().instance = Some(instance_of(owner));
    });
    let mut steps = steps(&store);
    let read = witness(&mut steps, &store).unwrap();
    assert_eq!(read.ended().map(|bound| bound.seq()), None);
}

#[test]
fn an_ended_owner_entry_with_no_pair_gives_no_detach_witness() {
    let (store, mut steps, read) = ended();
    let owner = read.owner();
    rewrite_volume(&store, |volume| {
        volume.pairs.retain(|pair| pair.host != owner)
    });
    let behind = witness(&mut steps, &store).unwrap();
    assert_eq!(behind.ended().map(|bound| bound.seq()), None);
}

fn moved_record_ends_nothing(edit: impl FnOnce(ShardRecord) -> ShardRecord) {
    let store = world();
    let mut steps = steps(&store);
    let read = witness(&mut steps, &store).unwrap();
    rewrite(&store, edit);
    let owner = read.owner();
    let gate = StandbyGate::qualified();
    let ended = steps.end_deposed(&gate, &read, Some(instance_of(owner)));
    let live = volume_now(&store).live(owner).is_some();
    assert_eq!((ended, live), (Err(ReconcileError::Stale), true));
}

#[test]
fn an_end_under_a_witness_of_an_earlier_attempt_count_ends_nothing() {
    moved_record_ends_nothing(|record| ShardRecord {
        attempts: record.attempts + 1,
        ..record
    });
}

#[test]
fn an_end_under_a_witness_of_another_standby_ends_nothing() {
    moved_record_ends_nothing(|record| ShardRecord {
        standby: Some(d_host()),
        ..record
    });
}
