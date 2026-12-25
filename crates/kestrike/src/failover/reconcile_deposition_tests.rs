//! The tests exercise takeover-fence refusals directly through `Reconciler` steps.

use crate::failover::attachments::{InstanceId, Peer};
use crate::failover::reconcile::{
    Deposition, Listing, ReconcileError, Reconciler, Settle, StandbyGate,
};
use crate::failover::records::{
    AttachmentEvent, ERA, EventKind, Host, Namespace, Reach, Record, RecordedPair, ShardRecord,
    VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::restart::Check;
use crate::failover::restart::tests::{self as restart_tests, shard_now};
use crate::failover::retire::Target;
use crate::failover::takeover::tests::{
    GENERATED, b_host, b_pair, c_host, d_host, instance_of, rewrite, shard_record, volume_now,
    with_c, with_c_and_b,
};
use crate::net::ownership::Shard;
use crate::storage::store::sim::{Arm, AsReconciler, MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome, Refusal, Store, StoreError, Unavailable, Write,
};
use crate::storage::store_tests::{client, shard};

type Steps = Reconciler<AsReconciler<Shared>, MemLog>;

fn steps(store: &Shared) -> Steps {
    Reconciler::new(Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap())
}

/// A, the owner, and C, the named standby, attached and enrolled. C's entry binds C's instance, as the attach
/// write of a standby binds it (BIND-AT-ATTACH); A's entry binds none until its end binds one.
fn world() -> Shared {
    let mut volume = with_c();
    let standby = volume
        .events
        .iter_mut()
        .find(|event| event.host == c_host());
    standby.unwrap().instance = Some(instance_of(c_host()));
    restart_tests::store(shard_record(), volume)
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
        &[],
        &[],
    )
}

fn ended() -> (Shared, Steps, Deposition) {
    let store = world();
    let mut steps = steps(&store);
    let first = witness(&mut steps, &store).unwrap();
    let owner = shard_now(&store).owner;
    steps
        .end_deposed(
            &StandbyGate::qualified(),
            &first,
            Some(instance_of(owner)),
            &[],
            &shown(),
            (&[], &[]),
        )
        .unwrap();
    let behind = witness(&mut steps, &store).unwrap();
    (store, steps, behind)
}

fn shown() -> [String; 1] {
    [instance_of(c_host()).as_str().to_owned()]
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
    mark_with(steps, witness, &[], rows, timing)
}

/// [`mark`] with `peers`, the instance the caller's directory lists for each host it names.
fn mark_with(
    steps: &mut Steps,
    witness: &Deposition,
    peers: &[Peer],
    rows: [(u64, &[String]); 2],
    timing: Settle,
) -> Result<(), ReconcileError> {
    mark_stated(steps, witness, (peers, &[]), rows, timing)
}

fn mark_stated(
    steps: &mut Steps,
    witness: &Deposition,
    (peers, stated): (&[Peer], &[Peer]),
    rows: [(u64, &[String]); 2],
    timing: Settle,
) -> Result<(), ReconcileError> {
    let listings = rows.map(|(at, instances)| Listing { at, instances });
    let gate = StandbyGate::qualified();
    steps.mark_deposed(&gate, witness, peers, &listings, stated, timing)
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

/// ATTACH-OUTSIDE-DESIRED-STATE at the mark: D has no entry on the volume, so a listing that shows D's instance
/// shows an attachment the record's events never recorded, in either of the two listings.
#[test]
fn a_listing_that_shows_an_instance_no_entry_binds_writes_no_mark() {
    let unrecorded = [instance_of(d_host()).as_str().to_owned()];
    for rows in [
        [(15, &unrecorded[..]), (20, &[][..])],
        [(15, &[][..]), (20, &unrecorded[..])],
    ] {
        let (store, mut steps, witness) = ended();
        let wrote = mark(&mut steps, &witness, rows, SETTLE);
        assert_eq!(
            (wrote, marked(&store)),
            (Err(ReconcileError::Conflict), false)
        );
    }
}

/// A gone entry binds no instance for the mark: two settled listings showed B's instance detached, so a listing
/// that shows it again shows a late-landing attachment, and the mark waits for its detach.
#[test]
fn a_listing_that_shows_the_instance_of_a_gone_entry_writes_no_mark() {
    let (store, mut steps, witness) = ended();
    rewrite_volume(&store, |volume| {
        let seq = volume.push(EventKind::Gone, b_host(), ERA).unwrap();
        let gone = volume.events.iter_mut().find(|event| event.seq == seq);
        gone.unwrap().instance = Some(instance_of(b_host()));
    });
    let relisted = [instance_of(b_host()).as_str().to_owned()];
    let wrote = mark(&mut steps, &witness, [(15, &relisted), (20, &[])], SETTLE);
    assert_eq!(
        (wrote, marked(&store)),
        (Err(ReconcileError::Conflict), false)
    );
}

/// C's attach entry binds no instance by its own field, and a listing shows C's instance. The entry binds the
/// instance the caller's lookup names for C, as the owner's judges read it: the mark is written under a lookup
/// that names the listed instance, and refused with no row for C or with a row that names another instance.
#[test]
fn an_entry_that_binds_no_instance_binds_the_listed_instance_its_hosts_lookup_names() {
    let peer = |instance| Peer {
        host: c_host(),
        instance,
    };
    let listed = instance_of(c_host());
    let lookups = [
        (vec![peer(listed)], Ok(())),
        (Vec::new(), Err(ReconcileError::Conflict)),
        (
            vec![peer(instance_of(d_host()))],
            Err(ReconcileError::Conflict),
        ),
        (
            vec![peer(listed), peer(instance_of(d_host()))],
            Err(ReconcileError::Conflict),
        ),
    ];
    for (peers, expected) in lookups {
        let (store, mut steps, witness) = ended();
        rewrite_volume(&store, |volume| {
            let standby = volume
                .events
                .iter_mut()
                .find(|event| event.host == c_host());
            standby.unwrap().instance = None;
        });
        let rows = [listed.as_str().to_owned()];
        let wrote = mark_with(
            &mut steps,
            &witness,
            &peers,
            [(15, &rows), (20, &rows)],
            SETTLE,
        );
        assert_eq!(
            (wrote, marked(&store)),
            (expected, expected.is_ok()),
            "{peers:?}"
        );
    }
}

/// A lookup binds an instance only through an entry of the record: D has no entry on the volume, so a row of the
/// lookup for D admits no listed instance, and neither does a row for C, whose entry binds its own.
#[test]
fn a_lookup_for_a_host_with_no_unbound_entry_admits_no_listed_instance() {
    let unrecorded = instance_of(d_host());
    for host in [d_host(), c_host()] {
        let (store, mut steps, witness) = ended();
        let peers = [Peer {
            host,
            instance: unrecorded,
        }];
        let rows = [unrecorded.as_str().to_owned()];
        let wrote = mark_with(
            &mut steps,
            &witness,
            &peers,
            [(15, &rows), (20, &[])],
            SETTLE,
        );
        assert_eq!(
            (wrote, marked(&store)),
            (Err(ReconcileError::Conflict), false),
            "{host:?}"
        );
    }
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
    moved_record_writes_no_mark(|record| ShardRecord {
        active: other_volume(),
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
    steps
        .deposition(&gate, shard(), target, standby, &[], &[])
        .err()
}

#[test]
fn a_deposition_reads_for_the_records_standby_alone() {
    let store = restart_tests::store(shard_record(), with_c_and_b());
    let mut steps = steps(&store);
    let target = Target::of(&shard_now(&store));
    let gate = StandbyGate::qualified();
    let refused = steps
        .deposition(&gate, shard(), target, b_host(), &[], &[])
        .err();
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

/// `witness` returns `ReconcileError::Conflict` when the owner's entry binds the standby's instance, before and
/// after the owner's entry becomes `EventKind::Ended`, and a witness when it binds the owner's own instance.
#[test]
fn a_deposition_refuses_an_owner_entry_whose_instance_the_standby_s_entry_binds() {
    for (shares, refused) in [(true, Some(ReconcileError::Conflict)), (false, None)] {
        let store = world();
        let owner = shard_now(&store).owner;
        let bound = match shares {
            true => instance_of(c_host()),
            false => instance_of(owner),
        };
        rewrite_volume(&store, |volume| {
            let own = volume.events.iter_mut().rfind(|event| event.host == owner);
            own.unwrap().instance = Some(bound);
        });
        let mut steps = steps(&store);
        let read = witness(&mut steps, &store);
        assert_eq!(
            read.as_ref().err().copied(),
            refused,
            "live, shares {shares}"
        );
        rewrite_volume(&store, |volume| {
            let own = volume.events.iter_mut().rfind(|event| event.host == owner);
            own.unwrap().kind = EventKind::Ended;
        });
        let read = witness(&mut steps, &store);
        assert_eq!(
            read.as_ref().err().copied(),
            refused,
            "ended, shares {shares}"
        );
    }
}

fn depositions_under(
    bound: InstanceId,
    edit: impl FnOnce(&mut VolumeRecord),
    peers: &[Peer],
) -> [Option<ReconcileError>; 2] {
    let store = world();
    let owner = shard_now(&store).owner;
    rewrite_volume(&store, |volume| {
        edit(volume);
        let own = volume.events.iter_mut().find(|event| event.host == owner);
        own.unwrap().instance = Some(bound);
    });
    let mut steps = steps(&store);
    let gate = StandbyGate::qualified();
    let target = Target::of(&shard_now(&store));
    let live = steps.deposition(&gate, shard(), target, c_host(), peers, &[]);
    rewrite_volume(&store, |volume| {
        let own = volume.events.iter_mut().find(|event| event.host == owner);
        own.unwrap().kind = EventKind::Ended;
    });
    assert!(volume_now(&store).pinned(owner, 0).is_some());
    let ended = steps.deposition(&gate, shard(), target, c_host(), peers, &[]);
    [live.err(), ended.err()]
}

fn row(host: Host, instance: InstanceId) -> Peer {
    Peer { host, instance }
}

/// B's recorded attach pair keeps B eligible for lookup after `EventKind::Detach` or `EventKind::Force`. The
/// deposition returns `ReconcileError::Conflict` when B's row names the instance a live or ended owner entry
/// binds, and succeeds when B's row names another instance.
#[test]
fn a_deposition_refuses_an_owner_instance_a_paired_host_holds_through_the_lookup_behind_its_marker()
{
    use crate::failover::records::RecordedPair;
    use crate::failover::takeover::tests::b_pair;
    let held = instance_of(b_host());
    for marker in [EventKind::Detach, EventKind::Force] {
        let behind = |volume: &mut VolumeRecord| {
            let attach = volume.push(EventKind::Attach, b_host(), ERA).unwrap();
            let pair = b_pair();
            (volume.pairs).push(RecordedPair {
                host: b_host(),
                pair,
                attach,
            });
            volume.push(marker, b_host(), ERA).unwrap();
            assert!(volume.live(b_host()).is_none() && volume.bound_by_lookup(b_host()));
        };
        let shared = depositions_under(held, behind, &[row(b_host(), held)]);
        assert_eq!(shared, [Some(ReconcileError::Conflict); 2], "{marker:?}");
        let apart = depositions_under(held, behind, &[row(b_host(), instance_of(d_host()))]);
        assert_eq!(apart, [None; 2], "{marker:?}");
    }
}

/// The deposition returns `ReconcileError::Conflict` in either row order when either C row names the instance a
/// live or ended owner entry binds. The deposition succeeds when both C rows agree on another instance.
#[test]
fn a_deposition_reads_lookup_rows_that_disagree_as_a_hold_of_each_instance_they_name() {
    let unbound = |volume: &mut VolumeRecord| {
        let standby = volume
            .events
            .iter_mut()
            .find(|event| event.host == c_host());
        standby.unwrap().instance = None;
    };
    let (held, other) = (instance_of(c_host()), instance_of(d_host()));
    for rows in [
        [row(c_host(), held), row(c_host(), other)],
        [row(c_host(), other), row(c_host(), held)],
    ] {
        let shared = depositions_under(held, unbound, &rows);
        assert_eq!(shared, [Some(ReconcileError::Conflict); 2], "{rows:?}");
    }
    let agreed = [row(c_host(), other), row(c_host(), other)];
    assert_eq!(depositions_under(held, unbound, &agreed), [None; 2]);
}

/// BIND-STATED at the fence's guard. The owner's entry binds its instance and no row gives that instance to
/// another host. A fresh report of the standby, which is live and paired, or of B, whose pair the record holds
/// behind its detach marker, states the instance, so the fence's detach would remove the stating host's
/// attachment: the deposition refuses for the live and for the ended owner entry, and the fenced end refuses
/// with no write. The owner's own report, a report of a host with no entry in the record and a report of
/// another instance hold nothing. A guard that reads rows alone gives the witness and ends the entry under the
/// standby's statement.
#[test]
fn a_deposition_and_a_fenced_end_refuse_a_bound_owner_instance_that_another_live_or_paired_host_states()
 {
    use crate::failover::records::RecordedPair;
    use crate::failover::takeover::tests::b_pair;
    let owner = shard_record().owner;
    let own = instance_of(owner);
    let gate = StandbyGate::qualified();
    let scene = || {
        let store = world();
        rewrite_volume(&store, |volume| {
            let attach = volume.push(EventKind::Attach, b_host(), ERA).unwrap();
            let pair = b_pair();
            (volume.pairs).push(RecordedPair {
                host: b_host(),
                pair,
                attach,
            });
            volume.push(EventKind::Detach, b_host(), ERA).unwrap();
            let entry = volume.events.iter_mut().find(|event| event.host == owner);
            entry.unwrap().instance = Some(own);
        });
        store
    };
    let depositions = |stated: &[Peer]| {
        let store = scene();
        let mut steps = steps(&store);
        let target = Target::of(&shard_now(&store));
        let live = steps.deposition(&gate, shard(), target, c_host(), &[], stated);
        rewrite_volume(&store, |volume| {
            let entry = volume.events.iter_mut().find(|event| event.host == owner);
            entry.unwrap().kind = EventKind::Ended;
        });
        let ended = steps.deposition(&gate, shard(), target, c_host(), &[], stated);
        [live.err(), ended.err()]
    };
    let split_end = |fresh: &[Peer], last: &[Peer]| {
        let store = scene();
        let mut steps = steps(&store);
        let read = witness(&mut steps, &store).unwrap();
        let (before, written) = (volume_now(&store), commits(&store));
        let listing = [own.as_str().to_owned(), shown()[0].clone()];
        let ended = steps.end_deposed(&gate, &read, Some(own), &[], &listing, (fresh, last));
        let unwritten = volume_now(&store) == before && commits(&store) == written;
        (ended.err(), unwritten)
    };
    let fenced_end = |stated: &[Peer]| split_end(stated, stated);
    let held = Some(ReconcileError::Conflict);
    let cases: [(&str, Peer, Option<ReconcileError>); 5] = [
        ("the owner states its instance", row(owner, own), None),
        ("the standby states it", row(c_host(), own), held),
        ("a paired host states it", row(b_host(), own), held),
        ("a host with no entry states it", row(d_host(), own), None),
        (
            "the standby states its own instance",
            row(c_host(), instance_of(c_host())),
            None,
        ),
    ];
    assert_eq!(depositions(&[]), [None; 2]);
    assert_eq!(fenced_end(&[]), (None, false));
    for (what, statement, refused) in cases {
        assert_eq!(depositions(&[statement]), [refused; 2], "{what}");
        let unwritten = refused.is_some();
        assert_eq!(fenced_end(&[statement]), (refused, unwritten), "{what}");
        assert_eq!(split_end(&[], &[statement]), (refused, unwritten), "{what}");
        assert_eq!(
            split_end(&[statement], &[]),
            (None, false),
            "{what}: fresh alone"
        );
    }
}

/// BIND-STATED at the fence's guard of an owner's entry that binds no instance. The rows name the owner's
/// instance and the standby's report states that same instance. The deposition gives its witness, since the
/// guard of such an entry reads the rows alone, and the fenced end, which would bind the row, refuses
/// `RowMismatch` with no write. A guard that reads the statements for this entry too refuses the deposition
/// `Conflict`, and the plan then names the end with the listing's alarm in place of the mismatch's.
#[test]
fn an_unbound_owner_entry_whose_row_the_standby_states_gives_its_deposition_and_refuses_its_end() {
    let owner = shard_record().owner;
    let own = instance_of(owner);
    let gate = StandbyGate::qualified();
    let store = world();
    let mut steps = steps(&store);
    let (rows, stated) = ([row(owner, own)], [row(c_host(), own)]);
    let entry = volume_now(&store)
        .latest(owner)
        .map(|(_, entry)| entry.instance);
    assert_eq!(entry, Some(None));
    let target = Target::of(&shard_now(&store));
    let read = steps.deposition(&gate, shard(), target, c_host(), &rows, &stated);
    let read = read.expect("the deposition of an unbound owner entry");
    let (before, written) = (volume_now(&store), commits(&store));
    let ended = steps.end_deposed(&gate, &read, Some(own), &rows, &shown(), (&stated, &stated));
    assert_eq!(ended, Err(ReconcileError::RowMismatch));
    assert_eq!((volume_now(&store), commits(&store)), (before, written));
}

/// C's attach resolves its instance through the caller's lookup, and the owner's entry binds C's instance. The
/// deposition returns `ReconcileError::Conflict` when C's lookup row names the owner's instance, and succeeds when
/// the row names another instance.
#[test]
fn a_deposition_refuses_an_owner_instance_the_standby_holds_through_the_lookup() {
    let unbound = |volume: &mut VolumeRecord| {
        let standby = volume
            .events
            .iter_mut()
            .find(|event| event.host == c_host());
        standby.unwrap().instance = None;
    };
    let held = instance_of(c_host());
    let shared = depositions_under(held, unbound, &[row(c_host(), held)]);
    assert_eq!(shared, [Some(ReconcileError::Conflict); 2]);
    let apart = depositions_under(held, unbound, &[row(c_host(), instance_of(d_host()))]);
    assert_eq!(apart, [None; 2]);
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

/// The end under a witness read before `edit` moved the shard record returns `refusal` and ends nothing.
fn end_refuses(edit: impl FnOnce(ShardRecord) -> ShardRecord, refusal: ReconcileError) {
    let store = world();
    let mut steps = steps(&store);
    let read = witness(&mut steps, &store).unwrap();
    rewrite(&store, edit);
    let owner = read.owner();
    let gate = StandbyGate::qualified();
    let ended = steps.end_deposed(
        &gate,
        &read,
        Some(instance_of(owner)),
        &[],
        &shown(),
        (&[], &[]),
    );
    let live = volume_now(&store).live(owner).is_some();
    assert_eq!((ended, live), (Err(refusal), true));
}

fn moved_record_ends_nothing(edit: impl FnOnce(ShardRecord) -> ShardRecord) {
    end_refuses(edit, ReconcileError::Stale);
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

/// The retry of the mark answers for the mark of the witness's own entry alone. The planted defect
/// `mark-retry-any` returns `Ok` under any standing mark of the owner: here the mark stands behind an entry that
/// binds D's instance, which is no entry the witness names.
#[test]
fn a_mark_behind_an_entry_that_binds_another_instance_answers_no_retry() {
    let (store, mut steps, witness) = ended();
    let owner = witness.owner();
    rewrite_volume(&store, |volume| {
        let own = volume.events.iter_mut().find(|event| event.host == owner);
        own.unwrap().instance = Some(instance_of(d_host()));
        volume.push(EventKind::Detach, owner, ERA).unwrap();
    });
    let standing = volume_now(&store).deposed(owner);
    let other = standing.map(|(_, instance)| instance);
    let wrote = clean_mark(&mut steps, &witness);
    assert_eq!(
        (other, wrote),
        (Some(instance_of(d_host())), Err(ReconcileError::Conflict))
    );
}

/// A takeover-fence mark requires a `Detach` with `instance == None` after the owner's ended entry.
#[test]
fn only_a_detach_with_no_instance_behind_the_ended_entry_is_the_fence_mark() {
    let (store, _steps, read) = ended();
    let owner = read.owner();
    let record = volume_now(&store);
    let followed_by = |kind: EventKind, instance: Option<InstanceId>| {
        let mut volume = record.clone();
        let seq = volume.push(kind, owner, ERA).unwrap();
        let marker = volume.events.iter_mut().find(|event| event.seq == seq);
        marker.unwrap().instance = instance;
        volume.deposed(owner).map(|(_, instance)| instance)
    };
    let bound = owner_instance(&store);
    assert_eq!(followed_by(EventKind::Detach, None), Some(bound));
    assert_eq!(followed_by(EventKind::Detach, Some(bound)), None);
    assert_eq!(followed_by(EventKind::Force, None), None);
}

/// A record of single reach refuses as every reconciler step refuses it. The planted defect `deposition-shared`
/// drops that check, and the record, which names no standby, then refuses `Conflict`.
#[test]
fn a_deposition_refuses_a_record_of_single_reach_as_single_reach() {
    let store = world();
    rewrite(&store, |record| ShardRecord {
        spare: None,
        standby: None,
        reach: Reach::Instance,
        ..record
    });
    let mut steps = steps(&store);
    let target = Target::of(&shard_now(&store));
    let gate = StandbyGate::qualified();
    let refused = steps
        .deposition(&gate, shard(), target, c_host(), &[], &[])
        .err();
    assert_eq!(refused, Some(ReconcileError::SingleReach));
}

/// A record of no attempt holds no owner tenure to depose, so a deposition refuses it though it names the
/// standby and the asked target is its own. The planted defect `deposition-attempts` drops that check and the
/// step returns a witness.
#[test]
fn a_deposition_refuses_a_record_of_no_attempt() {
    let store = world();
    rewrite(&store, |_| ShardRecord {
        standby: Some(c_host()),
        ..restart_tests::shard_record(0)
    });
    let mut steps = steps(&store);
    let record = shard_now(&store);
    let gate = StandbyGate::qualified();
    let read = steps.deposition(&gate, shard(), Target::of(&record), c_host(), &[], &[]);
    assert_eq!(
        (record.attempts, read.err()),
        (0, Some(ReconcileError::Conflict))
    );
}

/// The reconciler's store with one outside write of the shard record behind the first volume write it commits:
/// the record moves between a step's write and its reread.
struct MovedBehindWrite {
    store: Shared,
    edit: Option<fn(ShardRecord) -> ShardRecord>,
}

impl Store for MovedBehindWrite {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        AsReconciler(self.store.clone()).read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let outcome = AsReconciler(self.store.clone()).write(key, write);
        let ended = matches!((key, &outcome), (Key::Volume(_), Outcome::Committed(_)));
        if let Some(edit) = self.edit.take_if(|_| ended) {
            rewrite(&self.store, edit);
        }
        outcome
    }

    fn namespace(&self) -> Namespace {
        AsReconciler(self.store.clone()).namespace()
    }
}

#[test]
fn an_end_whose_shard_record_moved_behind_its_write_returns_conflict() {
    let store = world();
    let moved = MovedBehindWrite {
        store: store.clone(),
        edit: Some(|record| ShardRecord {
            attempts: record.attempts + 1,
            ..record
        }),
    };
    let mut steps = Reconciler::new(Client::open(moved, MemLog::default()).unwrap());
    let target = Target::of(&shard_now(&store));
    let gate = StandbyGate::qualified();
    let read = steps
        .deposition(&gate, shard(), target, c_host(), &[], &[])
        .unwrap();
    let owner = read.owner();
    let ended = steps.end_deposed(
        &gate,
        &read,
        Some(instance_of(owner)),
        &[],
        &shown(),
        (&[], &[]),
    );
    let live = volume_now(&store).live(owner).is_some();
    assert_eq!((ended, live), (Err(ReconcileError::Conflict), false));
}

#[test]
fn a_restart_bump_submitted_ahead_of_the_owners_end_is_refused_behind_it() {
    let store = world();
    let read = shard_now(&store);
    for arm in [Arm::Pass, Arm::Pass, Arm::Pass, Arm::Hold] {
        store.schedule(arm);
    }
    let mut card = restart_tests::Card::new();
    let restarted = restart_tests::restart()
        .run(&mut client(&store), &restart_tests::sample(), &mut card)
        .expect_err("the restart's bump is parked");
    assert_eq!(restarted.check, Check::Bump(StoreError::Unknown));
    let mut steps = steps(&store);
    let fence = witness(&mut steps, &store).unwrap();
    let owner = fence.owner();
    let gate = StandbyGate::qualified();
    steps
        .end_deposed(
            &gate,
            &fence,
            Some(instance_of(owner)),
            &[],
            &shown(),
            (&[], &[]),
        )
        .unwrap();
    assert_eq!(
        store.release(),
        [Outcome::NotCommitted(Refusal::Condition)],
        "the parked bump"
    );
    assert_eq!(shard_now(&store), read);
    let behind = witness(&mut steps, &store).unwrap();
    mark(
        &mut steps,
        &behind,
        [(20, &shown()), (25, &shown())],
        SETTLE,
    )
    .unwrap();
    assert!(marked(&store));
}

/// A retry behind the mark of the witness's own entry returns `Ok` and writes nothing.
#[test]
fn a_retry_behind_the_mark_of_the_witnesses_entry_writes_nothing() {
    let (store, mut steps, witness) = ended();
    let first = clean_mark(&mut steps, &witness);
    let marked = volume_now(&store);
    let again = clean_mark(&mut steps, &witness);
    assert_eq!((first, again, volume_now(&store)), (Ok(()), Ok(()), marked));
}

/// `mark_deposed` takes exactly two listings: a third clean listing between two settled ones writes no mark.
#[test]
fn three_listings_write_no_mark() {
    let (store, mut steps, witness) = ended();
    let gate = StandbyGate::qualified();
    let listings = [15, 20, 25].map(|at| Listing { at, instances: &[] });
    let wrote = steps.mark_deposed(&gate, &witness, &[], &listings, &[], SETTLE);
    assert_eq!(
        (wrote, marked(&store)),
        (Err(ReconcileError::Conflict), false)
    );
}

/// The mark follows the owner's latest entry alone: a later ended entry of the owner than the witness's, bound to
/// the same instance, takes no mark under the earlier entry's witness.
#[test]
fn an_owner_with_a_later_entry_than_the_witnesses_takes_no_mark() {
    let (store, mut steps, witness) = ended();
    let owner = witness.owner();
    rewrite_volume(&store, |volume| {
        let seq = volume.push(EventKind::Ended, owner, ERA).unwrap();
        let later = volume.events.iter_mut().find(|event| event.seq == seq);
        later.unwrap().instance = Some(instance_of(owner));
    });
    let wrote = clean_mark(&mut steps, &witness);
    assert_eq!(
        (wrote, marked(&store)),
        (Err(ReconcileError::Conflict), false)
    );
}

/// A deposition reads for a standby whose pair is pinned to its live attach: a standby whose entry is ended
/// keeps its recorded pair and is refused.
#[test]
fn a_deposition_refuses_a_standby_whose_attach_is_ended() {
    let ended = |volume: &mut VolumeRecord| {
        let standby = volume
            .events
            .iter_mut()
            .find(|event| event.host == c_host());
        standby.unwrap().kind = EventKind::Ended;
    };
    let refused = refused_deposition(ended, |target| (target, c_host()));
    assert_eq!(refused, Some(ReconcileError::Conflict));
}

/// If the standby's live entry ends after the deposition while its pair remains recorded, `end_deposed` returns
/// `Err(ReconcileError::Stale)` and leaves the volume unchanged with the owner still live.
#[test]
fn an_end_behind_a_standby_whose_attach_ended_after_the_deposition_ends_nothing() {
    let (store, mut steps, read) = first_witness();
    let owner = read.owner();
    rewrite_volume(&store, |volume| {
        let standby = volume
            .events
            .iter_mut()
            .find(|event| event.host == c_host());
        standby.unwrap().kind = EventKind::Ended;
    });
    let before = volume_now(&store);
    assert!(before.records_pair_of(c_host()) && before.enrolled(c_host()).is_none());
    let gate = StandbyGate::qualified();
    let ended = steps.end_deposed(
        &gate,
        &read,
        Some(instance_of(owner)),
        &[],
        &shown(),
        (&[], &[]),
    );
    let after = volume_now(&store);
    assert_eq!((ended, &after), (Err(ReconcileError::Stale), &before));
    assert!(after.live(owner).is_some());
}

/// `mark_room` at the cap counts a gone entry on the owner's own instance as room while a listing shows that
/// instance and the owner's live entry binds it; a record whose next sequence number is `u32::MAX` has no room;
/// below `MAX_EVENTS`, an unused event slot provides room when `next` is less than `u32::MAX`.
#[test]
fn the_mark_s_room_reads_the_owner_s_own_gone_entry_the_sequence_limit_and_the_cap() {
    use crate::failover::reconcile::mark_room;
    use crate::failover::records::MAX_EVENTS;
    let owner = shard_record().owner;
    let own = instance_of(owner);
    let below = with_c();
    let mut own_gone = below.clone();
    let at = own_gone.live(owner).unwrap();
    let entry = own_gone.events.iter_mut().find(|entry| entry.seq == at);
    let entry = entry.unwrap();
    (entry.kind, entry.instance) = (EventKind::Gone, Some(own));
    let again = own_gone.push(EventKind::Attach, owner, ERA).unwrap();
    let entry = own_gone.events.iter_mut().find(|entry| entry.seq == again);
    entry.unwrap().instance = Some(own);
    while own_gone.events.len() < MAX_EVENTS {
        own_gone.push(EventKind::Detach, d_host(), ERA).unwrap();
    }
    let exhausted = VolumeRecord {
        next: u32::MAX,
        ..below.clone()
    };
    let shows = [own.as_str().to_owned()];
    let rows = [
        (
            "the owner's own listed gone entry at the cap",
            &own_gone,
            true,
        ),
        ("the sequence limit", &exhausted, false),
        ("below the cap", &below, true),
    ];
    for (row, held, room) in rows {
        assert!(held.events.len() < MAX_EVENTS || held == &own_gone, "{row}");
        let found = mark_room(held, owner, Some(own), &[], &shows);
        assert_eq!(found, room, "{row}");
    }
}

fn first_witness() -> (Shared, Steps, Deposition) {
    let store = world();
    let mut steps = steps(&store);
    let read = witness(&mut steps, &store).unwrap();
    (store, steps, read)
}

/// END-BINDS at the deposed end: the owner's entry binds no instance and the caller's directory lists none for
/// it, so the end has no instance to bind and ends nothing.
#[test]
fn an_end_with_no_instance_to_bind_ends_nothing() {
    let (store, mut steps, read) = first_witness();
    let ended = steps.end_deposed(
        &StandbyGate::qualified(),
        &read,
        None,
        &[],
        &shown(),
        (&[], &[]),
    );
    let live = volume_now(&store).live(read.owner()).is_some();
    assert_eq!((ended, live), (Err(ReconcileError::Conflict), true));
}

#[test]
fn a_fenced_end_binds_no_owner_entry_by_a_row_that_a_fresh_report_contradicts() {
    let owner = shard_record().owner;
    let own = instance_of(owner);
    let other = instance_of(d_host());
    let mismatch = Some(ReconcileError::RowMismatch);
    let cases: [(&str, &[Peer], Option<ReconcileError>); 5] = [
        ("no statement", &[], None),
        (
            "the owner states its row's instance",
            &[row(owner, own)],
            None,
        ),
        (
            "the owner states another instance",
            &[row(owner, other)],
            mismatch,
        ),
        (
            "another host states the row's instance",
            &[row(d_host(), own)],
            mismatch,
        ),
        (
            "another host states its own instance",
            &[row(d_host(), other)],
            None,
        ),
    ];
    let gate = StandbyGate::qualified();
    for (what, stated, refused) in cases {
        let (store, mut steps, read) = first_witness();
        let before = volume_now(&store);
        assert!(
            before.bound_by_lookup(owner),
            "{what}: the entry binds none"
        );
        let ended = steps.end_deposed(&gate, &read, Some(own), &[], &shown(), (stated, stated));
        assert_eq!(ended.err(), refused, "{what}");
        let held = volume_now(&store);
        let (_, entry) = held.latest(owner).unwrap();
        match refused {
            Some(_) => assert_eq!(held, before, "{what}: the refusal writes nothing"),
            None => assert_eq!(
                (entry.kind, entry.instance),
                (EventKind::Ended, Some(own)),
                "{what}"
            ),
        }
    }
    // `end_deposed` uses the entry's bound instance even when the owner reports a different instance.
    let (store, mut steps, _) = first_witness();
    rewrite_volume(&store, |volume| {
        let entry = volume.events.iter_mut().find(|event| event.host == owner);
        entry.unwrap().instance = Some(own);
    });
    let read = witness(&mut steps, &store).unwrap();
    let ended = steps.end_deposed(
        &gate,
        &read,
        None,
        &[],
        &shown(),
        (&[row(owner, other)], &[row(owner, other)]),
    );
    let held = volume_now(&store);
    let (_, entry) = held.latest(owner).unwrap();
    assert_eq!(
        (ended, entry.kind, entry.instance),
        (Ok(()), EventKind::Ended, Some(own))
    );
}

/// `end_deposed` returns `Err(ReconcileError::Stale)` and leaves the volume unchanged when the listing is `UNREAD`
/// or shows only the owner's instance from the owner and standby pair.
#[test]
fn an_end_whose_listing_omits_the_standby_s_instance_ends_nothing() {
    use crate::failover::reconcile::UNREAD;
    let owner = shard_record().owner;
    let own = instance_of(owner).as_str().to_owned();
    let other = instance_of(d_host()).as_str().to_owned();
    let alone = [own.clone()];
    let beside = [own, other.clone()];
    let rows: [(&str, &[String]); 3] = [
        ("the owner alone", &alone),
        ("the owner and another", &beside),
        ("unread", UNREAD),
    ];
    for (row, listing) in rows {
        let (store, mut steps, read) = first_witness();
        let before = volume_now(&store);
        let gate = StandbyGate::qualified();
        let ended = steps.end_deposed(
            &gate,
            &read,
            Some(instance_of(owner)),
            &[],
            listing,
            (&[], &[]),
        );
        let after = volume_now(&store);
        assert_eq!(
            (ended, &after),
            (Err(ReconcileError::Stale), &before),
            "{row}"
        );
        let shown = shown();
        let ended = steps.end_deposed(
            &gate,
            &read,
            Some(instance_of(owner)),
            &[],
            &shown,
            (&[], &[]),
        );
        assert_eq!(ended, Ok(()), "{row}");
        assert!(volume_now(&store).live(owner).is_none(), "{row}");
    }
    let rows: [(&str, &[String]); 2] = [("empty", &[]), ("another recorded alone", &[other])];
    for (row, listing) in rows {
        let (store, mut steps, read) = first_witness();
        rewrite_volume(&store, |volume| {
            let seq = volume.push(EventKind::Ended, d_host(), ERA).unwrap();
            let ended = volume.events.iter_mut().find(|event| event.seq == seq);
            ended.unwrap().instance = Some(instance_of(d_host()));
        });
        let gate = StandbyGate::qualified();
        let ended = steps.end_deposed(
            &gate,
            &read,
            Some(instance_of(owner)),
            &[],
            listing,
            (&[], &[]),
        );
        assert_eq!(ended, Ok(()), "{row}");
        assert!(volume_now(&store).live(owner).is_none(), "{row}");
    }
}

/// ATTACH-OUTSIDE-DESIRED-STATE: `end_deposed` requires each listed instance to match an instance bound by an
/// attach or ended entry in the volume record.
#[test]
fn an_end_whose_listing_shows_an_unrecorded_instance_ends_nothing() {
    let owner = shard_record().owner;
    let standby = instance_of(c_host()).as_str().to_owned();
    let stray = instance_of(d_host()).as_str().to_owned();
    let beside = [standby, stray.clone()];
    let alone = [stray];
    let rows: [(&str, &[String]); 2] = [("beside the standby", &beside), ("alone", &alone)];
    for (row, listing) in rows {
        let (store, mut steps, read) = first_witness();
        let before = volume_now(&store);
        let gate = StandbyGate::qualified();
        let ended = steps.end_deposed(
            &gate,
            &read,
            Some(instance_of(owner)),
            &[],
            listing,
            (&[], &[]),
        );
        assert_eq!(
            (ended, &volume_now(&store)),
            (Err(ReconcileError::Conflict), &before),
            "{row}"
        );
        let ended = steps.end_deposed(
            &gate,
            &read,
            Some(instance_of(owner)),
            &[],
            &shown(),
            (&[], &[]),
        );
        assert_eq!(ended, Ok(()), "{row}");
        assert!(volume_now(&store).live(owner).is_none(), "{row}");
    }
}

/// END-BINDS at the deposed end: the instance the caller's directory lists for the owner is the one C's attach
/// entry binds, and the end refuses `Conflict` as each of the step's own refusals does.
#[test]
fn an_end_whose_lookup_another_attach_entry_binds_ends_nothing() {
    let (store, mut steps, read) = first_witness();
    let taken = Some(instance_of(c_host()));
    let ended = steps.end_deposed(
        &StandbyGate::qualified(),
        &read,
        taken,
        &[],
        &shown(),
        (&[], &[]),
    );
    let live = volume_now(&store).live(read.owner()).is_some();
    assert_eq!((ended, live), (Err(ReconcileError::Conflict), true));
}

#[test]
fn a_fence_whose_unbound_owner_and_another_unbound_attach_share_one_row_instance_ends_nothing() {
    let owner = shard_record().owner;
    let own = instance_of(owner);
    let shared = [row(owner, own), row(d_host(), own)];
    let apart = [row(owner, own), row(d_host(), instance_of(d_host()))];
    for (rows, refused) in [(shared, Some(ReconcileError::Conflict)), (apart, None)] {
        let (store, mut steps, read) = first_witness();
        rewrite_volume(&store, |volume| {
            volume.push(EventKind::Attach, d_host(), ERA).unwrap();
        });
        let before = volume_now(&store);
        let unbound = |host| before.live(host).is_some() && before.bound_by_lookup(host);
        assert!(unbound(owner) && unbound(d_host()));
        let gate = StandbyGate::qualified();
        let target = Target::of(&shard_now(&store));
        let witness = steps.deposition(&gate, shard(), target, c_host(), &rows, &[]);
        assert_eq!(witness.err(), refused, "{rows:?}: the witness");
        let ended = steps.end_deposed(&gate, &read, Some(own), &rows, &shown(), (&[], &[]));
        assert_eq!(
            (ended.err(), volume_now(&store) == before),
            (refused, refused.is_some()),
            "{rows:?}: the end"
        );
    }
}

/// The end is of the witness's entry alone: the owner holds a later live entry than the one the witness read,
/// and the end under that witness ends neither.
#[test]
fn an_end_under_a_witness_of_an_earlier_entry_ends_nothing() {
    let (store, mut steps, read) = first_witness();
    let owner = read.owner();
    rewrite_volume(&store, |volume| {
        volume.push(EventKind::Attach, owner, ERA).unwrap();
    });
    let later = volume_now(&store).live(owner);
    let ended = steps.end_deposed(
        &StandbyGate::qualified(),
        &read,
        Some(instance_of(owner)),
        &[],
        &shown(),
        (&[], &[]),
    );
    assert_eq!(
        (ended, volume_now(&store).live(owner)),
        (Err(ReconcileError::Conflict), later)
    );
}

/// An end under a witness read behind the mark refuses: the owner's latest event is the mark, which is no entry
/// an end moves.
#[test]
fn an_end_under_a_witness_read_behind_the_mark_refuses() {
    let (store, mut steps, witness) = ended();
    clean_mark(&mut steps, &witness).unwrap();
    let behind = self::witness(&mut steps, &store).unwrap();
    let owner = behind.owner();
    let ended = steps.end_deposed(
        &StandbyGate::qualified(),
        &behind,
        Some(instance_of(owner)),
        &[],
        &shown(),
        (&[], &[]),
    );
    assert_eq!(ended, Err(ReconcileError::Conflict));
}

/// The end's first read refuses a record on another active volume `Conflict`, ahead of the witness's comparison.
#[test]
fn an_end_over_another_active_volume_refuses_conflict_and_ends_nothing() {
    let moved = |record| ShardRecord {
        active: other_volume(),
        ..record
    };
    end_refuses(moved, ReconcileError::Conflict);
}

/// The end's first read refuses a record of single reach `SingleReach`, as every reconciler step refuses it.
#[test]
fn an_end_over_a_record_of_single_reach_refuses_single_reach_and_ends_nothing() {
    let single = |record| ShardRecord {
        spare: None,
        standby: None,
        reach: Reach::Instance,
        ..record
    };
    end_refuses(single, ReconcileError::SingleReach);
}

#[test]
fn a_fence_step_over_a_volume_record_that_names_another_shard_refuses_foreign_volume() {
    let another = Shard::new(shard().get() + 1).unwrap();
    let foreign = ReconcileError::ForeignVolume;
    for (named, refused) in [
        (None, None),
        (Some(shard()), None),
        (Some(another), Some(foreign)),
    ] {
        let name = |store: &Shared| rewrite_volume(store, |volume| volume.shard = named);

        let (store, mut steps, read) = first_witness();
        name(&store);
        let before = volume_now(&store);
        assert_eq!(
            witness(&mut steps, &store).err(),
            refused,
            "naming {named:?}: the witness"
        );
        let lookup = Some(owner_instance(&store));
        let gate = StandbyGate::qualified();
        let end = steps.end_deposed(&gate, &read, lookup, &[], &shown(), (&[], &[]));
        assert_eq!(
            (end.err(), volume_now(&store) == before),
            (refused, refused.is_some()),
            "naming {named:?}: the end"
        );

        let (store, mut steps, behind) = ended();
        name(&store);
        let before = volume_now(&store);
        let wrote = clean_mark(&mut steps, &behind);
        assert_eq!(
            (wrote.err(), marked(&store), volume_now(&store) == before),
            (refused, refused.is_none(), refused.is_some()),
            "naming {named:?}: the mark"
        );
    }
}

/// A volume the shard record's fixture does not name.
fn other_volume() -> VolumeId {
    VolumeId::new("vol-0d").unwrap()
}

/// The scene of a listed instance that one row alone accounts for: the owner's entry binds none and its row
/// names an instance that holds no attachment, D holds an older ended entry that binds none, and D's row names
/// the instance the listing shows beside the standby's. Returns the store, the steps, the rows and that listing.
fn row_accounted() -> (Shared, Steps, [Peer; 2], [String; 2]) {
    let (store, steps, _) = first_witness();
    let owner = shard_record().owner;
    rewrite_volume(&store, |volume| {
        volume.push(EventKind::Ended, d_host(), ERA).unwrap();
    });
    let attached = instance_of(owner);
    let rows = [row(owner, instance_of(b_host())), row(d_host(), attached)];
    let listed = [attached.as_str().to_owned(), shown()[0].clone()];
    (store, steps, rows, listed)
}

/// BIND-STATED at the fenced end's listing: a row that its host's fresh report contradicts accounts for no
/// listed instance. An end that judges the listing over every row binds the owner's entry to its own row's
/// instance while the listed attachment stands under the contradicted row.
#[test]
fn a_fenced_end_counts_no_listed_instance_by_a_row_that_a_fresh_report_contradicts() {
    let owner = shard_record().owner;
    let (attached, wrong) = (instance_of(owner), instance_of(b_host()));
    let moved = InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap();
    let mismatch = Some(ReconcileError::RowMismatch);
    let cases: [(&str, bool, &[Peer], Option<ReconcileError>); 4] = [
        ("no statement", true, &[], None),
        (
            "the row's host states the row's instance",
            true,
            &[row(d_host(), attached)],
            None,
        ),
        (
            "the row's host states another instance",
            true,
            &[row(d_host(), moved)],
            mismatch,
        ),
        (
            "the row's instance is detached",
            false,
            &[row(d_host(), moved)],
            None,
        ),
    ];
    let gate = StandbyGate::qualified();
    let mut read = Vec::new();
    for (what, shows, stated, _) in cases {
        let (store, mut steps, rows, listed) = row_accounted();
        let listing = if shows { &listed[..] } else { &listed[1..] };
        let witness = witness(&mut steps, &store).unwrap();
        let before = volume_now(&store);
        let ended = steps.end_deposed(
            &gate,
            &witness,
            Some(wrong),
            &rows,
            listing,
            (stated, stated),
        );
        let held = volume_now(&store);
        let (_, entry) = held.latest(owner).unwrap();
        let wrote = match held == before {
            true => None,
            false => Some((entry.kind, entry.instance)),
        };
        read.push((what, ended.err(), wrote));
    }
    let ends = Some((EventKind::Ended, Some(wrong)));
    let held = cases.map(|(what, .., refused)| (what, refused, ends.filter(|_| refused.is_none())));
    assert_eq!(read, held);
}

/// BIND-STATED at the fence's mark: the end bound the owner's entry under no statement, and a report that
/// contradicts the row behind a listed instance arrives ahead of the mark. Each of the two listings is judged
/// over the rows that no statement contradicts, so the mark waits while either shows that instance. A mark that
/// judges its listings over every row is written while the listed attachment stands under the contradicted row.
#[test]
fn a_mark_counts_no_listed_instance_by_a_row_that_a_fresh_report_contradicts() {
    let owner = shard_record().owner;
    let (attached, wrong) = (instance_of(owner), instance_of(b_host()));
    let moved = InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap();
    let mismatch = Some(ReconcileError::RowMismatch);
    type Reading<'a> = (&'a str, [bool; 2], &'a [Peer], Option<ReconcileError>);
    let cases: [Reading<'_>; 5] = [
        ("no statement", [true, true], &[], None),
        (
            "the row's host states the row's instance",
            [true, true],
            &[row(d_host(), attached)],
            None,
        ),
        (
            "the row's host states another instance",
            [true, true],
            &[row(d_host(), moved)],
            mismatch,
        ),
        (
            "the first listing alone shows the row's instance",
            [true, false],
            &[row(d_host(), moved)],
            mismatch,
        ),
        (
            "the row's instance is detached in both",
            [false, false],
            &[row(d_host(), moved)],
            None,
        ),
    ];
    let gate = StandbyGate::qualified();
    let mut read = Vec::new();
    for (what, shows, stated, _) in cases {
        let (store, mut steps, rows, listed) = row_accounted();
        let first = witness(&mut steps, &store).unwrap();
        let ended = steps.end_deposed(&gate, &first, Some(wrong), &rows, &listed, (&[], &[]));
        assert_eq!(ended, Ok(()), "{what}");
        let behind = witness(&mut steps, &store).unwrap();
        let before = volume_now(&store);
        let listing = |shows: bool| if shows { &listed[..] } else { &listed[1..] };
        let listings = [(15, listing(shows[0])), (20, listing(shows[1]))];
        let wrote = mark_stated(&mut steps, &behind, (&rows, stated), listings, SETTLE);
        let unwritten = volume_now(&store) == before;
        read.push((what, wrote.err(), marked(&store), unwritten));
    }
    let held =
        cases.map(|(what, .., refused)| (what, refused, refused.is_none(), refused.is_some()));
    assert_eq!(read, held);
}

/// BIND-LISTED at the deposed end. A's entry binds no instance, and A's lookup row names the instance that an
/// unpinned gone entry binds. While the listing shows that instance and the gone entry is D's, the instance is
/// attached for D: the end refuses `RowUnlisted` and writes nothing, so A's entry stays live and gives no detach
/// witness. The same lookup binds where the listing omits the instance, and where the gone entry is A's own.
/// An entry of A that already binds the instance ends with it, listed or not.
#[test]
fn a_fenced_end_binds_no_relisted_instance_of_another_host_s_gone_entry() {
    let owner = shard_record().owner;
    let instance = instance_of(d_host());
    let another = instance_of(b_host());
    let (owns, moved, theirs) = (
        [row(owner, instance)],
        [row(owner, another)],
        [row(d_host(), instance)],
    );
    type Fenced<'a> = (&'a str, Host, bool, bool, &'a [Peer], bool);
    let cases: [Fenced<'_>; 7] = [
        (
            "D's gone entry, relisted",
            d_host(),
            false,
            true,
            &[],
            false,
        ),
        ("D's gone entry, omitted", d_host(), false, false, &[], true),
        (
            "A's own gone entry, relisted",
            owner,
            false,
            true,
            &[],
            true,
        ),
        (
            "D's gone entry, relisted, A bound",
            d_host(),
            true,
            true,
            &[],
            true,
        ),
        (
            "D's gone entry, relisted, A states the instance",
            d_host(),
            false,
            true,
            &owns,
            true,
        ),
        (
            "D's gone entry, relisted, A states another instance",
            d_host(),
            false,
            true,
            &moved,
            false,
        ),
        (
            "D's gone entry, relisted, D states the instance",
            d_host(),
            false,
            true,
            &theirs,
            false,
        ),
    ];
    for (case, gone_host, bound, relisted, stated, ends) in cases {
        let store = world();
        rewrite_volume(&store, |volume| {
            let live = volume.live(owner).unwrap();
            if gone_host == owner {
                let again = volume.push(EventKind::Attach, owner, ERA).unwrap();
                let pairs = volume.pairs.iter_mut();
                pairs
                    .filter(|pair| pair.host == owner)
                    .for_each(|pair| pair.attach = again);
            } else {
                volume.push(EventKind::Attach, gone_host, ERA).unwrap();
            }
            for entry in &mut volume.events {
                let gone = match gone_host == owner {
                    true => entry.seq == live,
                    false => entry.host == gone_host,
                };
                if gone {
                    (entry.kind, entry.instance) = (EventKind::Gone, Some(instance));
                } else if bound && entry.host == owner {
                    entry.instance = Some(instance);
                }
            }
        });
        let before = volume_now(&store);
        let (seq, entry) = before.latest(owner).unwrap();
        assert_eq!(
            (
                entry.kind,
                entry.instance,
                before.pinned(owner, seq).is_some()
            ),
            (EventKind::Attach, bound.then_some(instance), true),
            "{case}"
        );
        let mut steps = steps(&store);
        let read = witness(&mut steps, &store).unwrap();
        let rows = [row(owner, instance)];
        let mut listing = shown().to_vec();
        if relisted {
            listing.push(instance.as_str().to_owned());
        }
        let gate = StandbyGate::qualified();
        let ended = steps.end_deposed(
            &gate,
            &read,
            Some(instance),
            &rows,
            &listing,
            (stated, stated),
        );
        let after = volume_now(&store);
        let detach = steps.detachable(&shard_now(&store), before.volume, owner, &rows, &[]);
        if ends {
            let entry = after.event(seq).unwrap();
            assert_eq!(
                (ended, entry.kind, entry.instance),
                (Ok(()), EventKind::Ended, Some(instance)),
                "{case}"
            );
        } else {
            assert_eq!(
                (ended, &after, detach.err()),
                (
                    Err(ReconcileError::RowUnlisted),
                    &before,
                    Some(ReconcileError::Conflict)
                ),
                "{case}"
            );
        }
    }
}

fn event(kind: EventKind, host: Host, instance: Option<InstanceId>) -> AttachmentEvent {
    AttachmentEvent {
        seq: 0,
        kind,
        host,
        era: ERA,
        instance,
    }
}

type Events<'a> = &'a [AttachmentEvent];

fn version(store: &Shared) -> crate::storage::store::Version {
    let key = Key::Volume(shard_now(store).active);
    store.0.borrow().current(&key).unwrap().version
}

fn commits(store: &Shared) -> [usize; 2] {
    let keys = [Key::Volume(shard_now(store).active), Key::Shard(shard())];
    keys.map(|key| store.0.borrow().commit_count(&key))
}

fn capped(
    front: &[AttachmentEvent],
    behind: &[AttachmentEvent],
    len: usize,
    ended: bool,
) -> Shared {
    let store = world();
    let owner = shard_now(&store).owner;
    rewrite_volume(&store, |volume| {
        let shift = front.len() as u32;
        (volume.pairs.iter_mut()).for_each(|pair| pair.attach += shift);
        volume.events.splice(0..0, front.iter().copied());
        volume.events.extend(behind);
        (volume.events.iter_mut().zip(0..)).for_each(|(entry, seq)| entry.seq = seq);
        volume.next = volume.events.len() as u32;
        while volume.events.len() < len {
            volume.push(EventKind::Detach, d_host(), ERA).unwrap();
        }
        if ended {
            let live = |entry: &&mut AttachmentEvent| {
                entry.host == owner && entry.kind == EventKind::Attach
            };
            let own = volume.events.iter_mut().find(live).unwrap();
            (own.kind, own.instance) = (EventKind::Ended, Some(instance_of(owner)));
        }
    });
    store
}

fn rows_of(ids: &[InstanceId]) -> Vec<String> {
    ids.iter().map(|id| id.as_str().to_owned()).collect()
}

#[test]
fn the_mark_at_the_cap_drops_the_leading_run_or_one_gone_entry_and_refuses_with_neither() {
    use EventKind::{Detach, Ended, Gone};
    let (b, c) = (instance_of(b_host()), instance_of(c_host()));
    let (shows_c, shows_both) = (rows_of(&[c]), rows_of(&[b, c]));
    let (shows_c, shows_both, none) = (shows_c.as_slice(), shows_both.as_slice(), &[][..]);
    let gone_b = event(Gone, b_host(), Some(b));
    let mark_b = event(Detach, b_host(), None);
    let gone_c = event(Gone, c_host(), Some(c));
    let ended_b = event(Ended, b_host(), Some(b));
    type Row<'a> = (
        &'a str,
        Events<'a>,
        Events<'a>,
        usize,
        [&'a [String]; 2],
        Option<usize>,
    );
    let rows: [Row<'_>; 10] = [
        (
            "an orphaned mark",
            &[mark_b],
            &[],
            16,
            [shows_c; 2],
            Some(1),
        ),
        (
            "a gone entry and its mark",
            &[gone_b, mark_b],
            &[],
            16,
            [shows_c; 2],
            Some(2),
        ),
        (
            "no run and one gone entry",
            &[],
            &[gone_b],
            16,
            [shows_c; 2],
            Some(1),
        ),
        ("no run and no gone entry", &[], &[], 16, [shows_c; 2], None),
        (
            "a run below the cap",
            &[gone_b, mark_b],
            &[],
            15,
            [shows_c; 2],
            Some(0),
        ),
        (
            "a mark behind an ended entry",
            &[ended_b, mark_b],
            &[],
            16,
            [shows_both; 2],
            None,
        ),
        (
            "a gone entry the first listing shows",
            &[gone_c],
            &[],
            16,
            [shows_c, none],
            None,
        ),
        (
            "a gone entry the second listing shows",
            &[gone_c],
            &[],
            16,
            [none, shows_c],
            None,
        ),
        (
            "a gone entry no listing shows",
            &[gone_c],
            &[],
            16,
            [none; 2],
            Some(1),
        ),
        (
            "a listed gone entry behind an orphaned mark",
            &[mark_b, gone_c],
            &[],
            16,
            [shows_c; 2],
            Some(1),
        ),
    ];
    for (row, front, behind, len, listed, dropped) in rows {
        let store = capped(front, behind, len, true);
        let mut steps = steps(&store);
        let witness = witness(&mut steps, &store).unwrap();
        let (before, at) = (volume_now(&store), version(&store));
        let [volume_commits, shard_commits] = commits(&store);
        assert_eq!(before.events.len(), len, "{row}");
        let wrote = mark(
            &mut steps,
            &witness,
            [(15, listed[0]), (20, listed[1])],
            SETTLE,
        );
        let after = volume_now(&store);
        let Some(dropped) = dropped else {
            assert_eq!(wrote, Err(ReconcileError::Conflict), "{row}");
            assert_eq!((&after, version(&store)), (&before, at), "{row}: a write");
            assert_eq!(commits(&store), [volume_commits, shard_commits], "{row}");
            continue;
        };
        assert_eq!((wrote, marked(&store)), (Ok(()), true), "{row}");
        let one_write = [volume_commits + 1, shard_commits];
        assert_eq!(commits(&store), one_write, "{row}: the mark's one write");
        let kept: Vec<&AttachmentEvent> = match front.is_empty() {
            true => (before.events.iter())
                .filter(|entry| entry.kind != Gone)
                .collect(),
            false => before.events[dropped..].iter().collect(),
        };
        let (mark, earlier) = after.events.split_last().unwrap();
        assert_eq!(earlier.iter().collect::<Vec<_>>(), kept, "{row}");
        let pushed = (mark.kind, mark.host, mark.seq, mark.instance);
        assert_eq!(
            pushed,
            (Detach, witness.owner(), before.next, None),
            "{row}"
        );
        assert_eq!(
            (after.next, &after.pairs),
            (before.next + 1, &before.pairs),
            "{row}"
        );
    }
}

#[test]
fn a_mark_behind_an_ended_entry_at_a_full_record_s_start_stays_through_a_later_mark() {
    use EventKind::{Detach, Ended, Gone};
    let b = instance_of(b_host());
    let front = [
        event(Ended, b_host(), Some(b)),
        event(Detach, b_host(), None),
    ];
    let behind = [event(Gone, d_host(), Some(instance_of(d_host())))];
    let store = capped(&front, &behind, 16, true);
    rewrite_volume(&store, |volume| {
        volume.pairs.push(RecordedPair {
            host: b_host(),
            pair: b_pair(),
            attach: 0,
        });
    });
    let mut steps = steps(&store);
    let witness = witness(&mut steps, &store).unwrap();
    let before = volume_now(&store);
    assert_eq!(before.deposed(b_host()), Some((0, b)));
    let shown = rows_of(&[b, instance_of(c_host())]);
    let wrote = mark(&mut steps, &witness, [(15, &shown), (20, &shown)], SETTLE);
    let after = volume_now(&store);
    assert_eq!((wrote, marked(&store)), (Ok(()), true));
    assert_eq!(after.deposed(b_host()), Some((0, b)));
    assert_eq!(after.events[..2], before.events[..2]);
    assert!(!after.events.iter().any(|entry| entry.kind == Gone));
}

#[test]
fn the_mark_s_room_at_the_cap_counts_the_leading_run_under_the_end_s_listing() {
    use crate::failover::reconcile::{UNREAD, mark_room};
    use EventKind::{Detach, Gone};
    let owner = shard_record().owner;
    let (own, b, c) = (
        instance_of(owner),
        instance_of(b_host()),
        instance_of(c_host()),
    );
    let (shows_c, shows_b, shows_own) = (rows_of(&[c]), rows_of(&[b, c]), rows_of(&[own, c]));
    let (shows_c, shows_b, shows_own) =
        (shows_c.as_slice(), shows_b.as_slice(), shows_own.as_slice());
    let mark_b = event(Detach, b_host(), None);
    let gone_b = event(Gone, b_host(), Some(b));
    let rows: [(&str, &[AttachmentEvent], &[String], bool); 9] = [
        ("an orphaned mark", &[mark_b], shows_c, true),
        (
            "an orphaned mark under an unread listing",
            &[mark_b],
            UNREAD,
            true,
        ),
        ("an unlisted gone entry", &[gone_b], shows_c, true),
        ("a listed gone entry", &[gone_b], shows_b, false),
        (
            "a gone entry under an unread listing",
            &[gone_b],
            UNREAD,
            false,
        ),
        (
            "a gone entry on the standby's instance",
            &[event(Gone, c_host(), Some(c))],
            &[],
            false,
        ),
        (
            "a gone entry on the owner's listed instance",
            &[event(Gone, owner, Some(own))],
            shows_own,
            true,
        ),
        (
            "a gone entry with no instance",
            &[event(Gone, b_host(), None)],
            shows_c,
            false,
        ),
        ("no run", &[], shows_c, false),
    ];
    let peers = [Peer {
        host: owner,
        instance: own,
    }];
    for (row, front, listing, room) in rows {
        let store = capped(front, &[], 16, false);
        let held = volume_now(&store);
        assert!(
            held.live(owner).is_some() && held.events.len() == 16,
            "{row}"
        );
        assert_eq!(
            mark_room(&held, owner, Some(own), &peers, listing),
            room,
            "{row}"
        );
        let mut steps = steps(&store);
        let read = witness(&mut steps, &store).unwrap();
        let gate = StandbyGate::qualified();
        let written = commits(&store);
        let ended = steps.end_deposed(&gate, &read, Some(own), &peers, listing, (&[], &[]));
        let expected = match (listing == UNREAD, room) {
            (true, _) => Err(ReconcileError::Stale),
            (false, true) => Ok(()),
            (false, false) => Err(ReconcileError::Conflict),
        };
        assert_eq!(ended, expected, "{row}");
        let one = usize::from(ended.is_ok());
        let expected = written.map(|commits| commits + one);
        assert_eq!(commits(&store), expected, "{row}: volume and shard commits");
        assert_eq!(
            volume_now(&store).live(owner).is_none(),
            ended.is_ok(),
            "{row}"
        );
    }
    let mut mixed = rows_of(&[c]);
    mixed.push("a row with no instance ID".to_owned());
    for (row, len, exhausted, refusal) in [
        (
            "a mixed listing at the cap",
            16,
            false,
            ReconcileError::Stale,
        ),
        (
            "a mixed listing below the cap",
            15,
            false,
            ReconcileError::Stale,
        ),
        (
            "an exhausted sequence number",
            16,
            true,
            ReconcileError::Conflict,
        ),
    ] {
        let store = capped(&[mark_b], &[], len, false);
        if exhausted {
            rewrite_volume(&store, |volume| volume.next = u32::MAX);
        }
        let listing = match exhausted {
            true => shows_c,
            false => mixed.as_slice(),
        };
        let held = volume_now(&store);
        let room = mark_room(&held, owner, Some(own), &peers, listing);
        assert_eq!(room, !exhausted, "{row}");
        let mut steps = steps(&store);
        let read = witness(&mut steps, &store).unwrap();
        let (written, at) = (commits(&store), version(&store));
        let gate = StandbyGate::qualified();
        let ended = steps.end_deposed(&gate, &read, Some(own), &peers, listing, (&[], &[]));
        assert_eq!(ended, Err(refusal), "{row}");
        assert_eq!((commits(&store), version(&store)), (written, at), "{row}");
        assert_eq!(volume_now(&store), held, "{row}: a write");
    }
}

#[test]
fn an_end_whose_standby_has_two_rows_that_differ_commits_nothing_in_either_order() {
    let owner = shard_record().owner;
    let (own, standby, other) = (
        instance_of(owner),
        instance_of(c_host()),
        instance_of(d_host()),
    );
    let planted = || {
        let (store, steps, read) = first_witness();
        rewrite_volume(&store, |volume| {
            let seq = volume.live(c_host()).unwrap();
            let entry = volume.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = None;
            volume.push(EventKind::Ended, d_host(), ERA).unwrap();
            volume.events.last_mut().unwrap().instance = Some(other);
        });
        (store, steps, read)
    };
    let gate = StandbyGate::qualified();
    let (own_row, right, wrong) = (
        row(owner, own),
        row(c_host(), standby),
        row(c_host(), other),
    );
    let listing = rows_of(&[own, other]);
    for rows in [[own_row, wrong, right], [own_row, right, wrong]] {
        let (store, mut steps, read) = planted();
        let (before, written) = (volume_now(&store), commits(&store));
        let ended = steps.end_deposed(&gate, &read, Some(own), &rows, &listing, (&[], &[]));
        assert_eq!(ended, Err(ReconcileError::Stale), "{rows:?}");
        assert_eq!(commits(&store), written, "{rows:?}: a commit");
        assert_eq!(volume_now(&store), before, "{rows:?}");
    }
    let (store, mut steps, read) = planted();
    let written = commits(&store);
    let (rows, listing) = ([own_row, right], rows_of(&[own, standby]));
    let ended = steps.end_deposed(&gate, &read, Some(own), &rows, &listing, (&[], &[]));
    assert_eq!(ended, Ok(()), "the standby's one row, listed");
    assert_eq!(commits(&store), written.map(|commits| commits + 1));
}

/// BIND-STATED at the fenced end's proof of the standby. The standby's entry binds no instance, its row names an
/// instance that an ended entry of D binds, and the listing shows that instance beside the owner's. Under no
/// report, and under the standby's report of its row's instance, the row proves the standby attached and the
/// end commits. Under the standby's report of another instance the row proves nothing: the end refuses
/// `RowMismatch` with no write, while a listing that shows the stated instance proves the standby attached. An
/// end that asks the row alone commits under the contradicting report and ends the owner's entry.
#[test]
fn a_fenced_end_takes_no_standby_row_that_the_standby_s_own_report_contradicts() {
    use crate::failover::reconcile::standby_listed;
    let owner = shard_record().owner;
    let (own, stated, named) = (
        instance_of(owner),
        instance_of(c_host()),
        instance_of(d_host()),
    );
    let planted = || {
        let (store, steps, read) = first_witness();
        rewrite_volume(&store, |volume| {
            let seq = volume.live(c_host()).unwrap();
            let entry = volume.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = None;
            volume.push(EventKind::Ended, d_host(), ERA).unwrap();
            volume.events.last_mut().unwrap().instance = Some(named);
        });
        (store, steps, read)
    };
    let gate = StandbyGate::qualified();
    let rows = [row(owner, own), row(c_host(), named)];
    let listing = rows_of(&[own, named]);
    let ended = |report: &[Peer]| {
        let (store, mut steps, read) = planted();
        let (before, written) = (volume_now(&store), commits(&store));
        let ended = steps.end_deposed(&gate, &read, Some(own), &rows, &listing, (report, report));
        let unwritten = commits(&store) == written && volume_now(&store) == before;
        (ended, unwritten)
    };
    assert_eq!(ended(&[]), (Ok(()), false));
    assert_eq!(ended(&[row(c_host(), named)]), (Ok(()), false));
    let contradicting = [row(c_host(), stated)];
    let mismatch = Err(ReconcileError::RowMismatch);
    assert_eq!(ended(&contradicting), (mismatch, true));

    let held = volume_now(&planted().0);
    let proves = |listing: &[String], report: &[Peer]| {
        standby_listed(&held, c_host(), Some(own), &rows, listing, report)
    };
    assert!(proves(&listing, &[]));
    assert!(!proves(&listing, &contradicting));
    assert!(proves(&rows_of(&[own, stated]), &contradicting));
}

/// BIND-STATED at the fenced end's proof of the standby, where the standby states its instance. The standby's
/// entry binds no instance, its row names an instance that nothing lists, and its report states the instance
/// that the listing shows beside the owner's and that an ended entry of D binds. The statement proves the
/// standby attached and the end commits. An end that asks the row as well refuses `Stale` here on every call,
/// where the plan, which asks the statement, plans the end again.
#[test]
fn a_fenced_end_takes_the_standby_s_stated_instance_where_its_row_names_an_unlisted_one() {
    let owner = shard_record().owner;
    let (own, stated, named) = (
        instance_of(owner),
        instance_of(c_host()),
        instance_of(b_host()),
    );
    let (store, mut steps, read) = first_witness();
    rewrite_volume(&store, |volume| {
        let seq = volume.live(c_host()).unwrap();
        let entry = volume.events.iter_mut().find(|entry| entry.seq == seq);
        entry.unwrap().instance = None;
        volume.push(EventKind::Ended, d_host(), ERA).unwrap();
        volume.events.last_mut().unwrap().instance = Some(stated);
    });
    let gate = StandbyGate::qualified();
    let rows = [row(owner, own), row(c_host(), named)];
    let listing = rows_of(&[own, stated]);
    let report = [row(c_host(), stated)];
    let written = commits(&store);
    let ended = steps.end_deposed(&gate, &read, Some(own), &rows, &listing, (&report, &report));
    assert_eq!(ended, Ok(()));
    assert_eq!(commits(&store), written.map(|commits| commits + 1));
    assert!(volume_now(&store).live(owner).is_none());
}

/// BIND-STATED at the fenced end's proof of the standby, under another host's statement. The standby's entry
/// binds no instance and states none, its row names an instance that an ended entry of D binds, and the listing
/// shows that instance beside the owner's. A report of B that states the row's instance contradicts the row:
/// the row proves nothing and the end refuses `RowMismatch` with no write. An end whose fallback row reads no
/// statement commits, since D's entry accounts for the listed instance.
#[test]
fn a_fenced_end_takes_no_standby_row_that_another_host_s_report_contradicts() {
    let owner = shard_record().owner;
    let (own, named) = (instance_of(owner), instance_of(d_host()));
    let planted = || {
        let (store, steps, read) = first_witness();
        rewrite_volume(&store, |volume| {
            let seq = volume.live(c_host()).unwrap();
            let entry = volume.events.iter_mut().find(|entry| entry.seq == seq);
            entry.unwrap().instance = None;
            volume.push(EventKind::Ended, d_host(), ERA).unwrap();
            volume.events.last_mut().unwrap().instance = Some(named);
        });
        (store, steps, read)
    };
    let gate = StandbyGate::qualified();
    let rows = [row(owner, own), row(c_host(), named)];
    let listing = rows_of(&[own, named]);
    let ended = |report: &[Peer]| {
        let (store, mut steps, read) = planted();
        let (before, written) = (volume_now(&store), commits(&store));
        let ended = steps.end_deposed(&gate, &read, Some(own), &rows, &listing, (report, report));
        let unwritten = commits(&store) == written && volume_now(&store) == before;
        (ended, unwritten)
    };
    assert_eq!(ended(&[]), (Ok(()), false));
    let mismatch = Err(ReconcileError::RowMismatch);
    assert_eq!(ended(&[row(b_host(), named)]), (mismatch, true));
}

#[test]
fn a_retry_over_the_owner_s_ended_entry_writes_the_shard_record_back_under_any_listing() {
    use crate::failover::reconcile::UNREAD;
    let owner = shard_record().owner;
    let own = instance_of(owner);
    let mut mixed = rows_of(&[instance_of(c_host())]);
    mixed.push("a row with no instance ID".to_owned());
    let gate = StandbyGate::qualified();
    for (row, listing) in [("mixed", mixed.as_slice()), ("unread", UNREAD)] {
        let (store, mut steps, read) = first_witness();
        let (live, written) = (volume_now(&store), commits(&store));
        let ended = steps.end_deposed(&gate, &read, Some(own), &[], listing, (&[], &[]));
        assert_eq!(ended, Err(ReconcileError::Stale), "{row}: a live entry");
        assert_eq!((commits(&store), volume_now(&store)), (written, live));
        rewrite_volume(&store, |volume| {
            let seq = volume.live(owner).unwrap();
            let entry = volume.events.iter_mut().find(|entry| entry.seq == seq);
            let entry = entry.unwrap();
            (entry.kind, entry.instance) = (EventKind::Ended, Some(own));
        });
        let (held, [volume, shard]) = (volume_now(&store), commits(&store));
        let retried = steps.end_deposed(&gate, &read, Some(own), &[], listing, (&[], &[]));
        assert_eq!(retried, Ok(()), "{row}: an ended entry");
        assert_eq!(commits(&store), [volume, shard + 1], "{row}");
        assert_eq!(volume_now(&store), held, "{row}");
    }
}

#[test]
fn a_host_whose_two_events_leave_is_admitted_and_one_whose_mark_stays_alone_reads_own_entry() {
    use crate::failover::standbys::{Attach, Closed};
    use EventKind::{Detach, Gone};
    let bounds = crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits());
    let gone_b = event(Gone, b_host(), Some(instance_of(b_host())));
    let mark_b = event(Detach, b_host(), None);
    let other = Host::new(shard_record().owner.get() + GENERATED).unwrap();
    let gone_other = event(Gone, other, Some(instance_of(other)));
    let rows: [(&str, Events<'_>, Events<'_>, Option<Closed>); 3] = [
        (
            "the mark stays alone beside another unlisted gone entry",
            &[gone_b],
            &[mark_b, gone_other],
            Some(Closed::OwnEntry),
        ),
        ("both events leave", &[gone_b, mark_b], &[], None),
        (
            "the mark stays alone",
            &[gone_b],
            &[mark_b],
            Some(Closed::OwnEntry),
        ),
    ];
    for (row, front, behind, closed) in rows {
        let store = capped(front, behind, 16, true);
        let mut steps = steps(&store);
        let witness = witness(&mut steps, &store).unwrap();
        let before = volume_now(&store);
        assert_eq!(Closed::of(&before, b_host(), &bounds), None, "{row}");
        let shown = rows_of(&[instance_of(c_host())]);
        let wrote = mark(&mut steps, &witness, [(15, &shown), (20, &shown)], SETTLE);
        assert_eq!((wrote, marked(&store)), (Ok(()), true), "{row}");
        let after = volume_now(&store);
        let left = after.events.iter().filter(|entry| entry.host == b_host());
        assert_eq!(
            left.count(),
            usize::from(closed.is_some()),
            "{row}: {after:?}"
        );
        assert_eq!(Closed::of(&after, b_host(), &bounds), closed, "{row}");
        let stays = |entry: &&AttachmentEvent| entry.kind == Gone;
        let kept = after.events.iter().filter(stays).count();
        assert_eq!(
            kept,
            behind.iter().filter(stays).count(),
            "{row}: {after:?}"
        );
        let attach = match closed {
            None => Attach::Open,
            Some(_) => Attach::Closed,
        };
        assert_eq!(Attach::of(&after, b_host(), &bounds), attach, "{row}");
    }
}

#[test]
fn a_removed_gone_entry_s_relisted_instance_takes_no_detach_witness_and_retires_the_owner_s_poll() {
    use crate::failover::attachments::Mismatch;
    use crate::failover::evidence_tests::{entry, report};
    use crate::failover::poll::{Holder, Reads, Verdict, poll};
    use crate::failover::retire::{Retirement, Role, Trigger};
    use crate::failover::takeover::tests::c_pair;
    use EventKind::{Detach, Gone};
    let b = instance_of(b_host());
    let front = [
        event(Gone, b_host(), Some(b)),
        event(Detach, b_host(), None),
    ];
    let store = capped(&front, &[], 16, true);
    let mut steps = steps(&store);
    let active = shard_now(&store).active;
    let relisted = |steps: &mut Steps| {
        let found = steps.relisted(&shard_now(&store), active, b_host(), &[], &[], &[]);
        found.map(|witness| witness.instance())
    };
    assert_eq!(relisted(&mut steps), Ok(b), "the retained gone entry");
    let witness = witness(&mut steps, &store).unwrap();
    let shown = rows_of(&[instance_of(c_host())]);
    let wrote = mark(&mut steps, &witness, [(15, &shown), (20, &shown)], SETTLE);
    assert_eq!((wrote, marked(&store)), (Ok(()), true));
    assert_eq!(relisted(&mut steps), Err(ReconcileError::Conflict));
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    (owner.take_over(&read, Target::of(read.value()), c_host())).unwrap();
    let (tenure, held) = (shard_now(&store), volume_now(&store));
    let listed = rows_of(&[instance_of(c_host()), b]);
    let entries = [entry(1, c_pair(), true)];
    let holder = Holder {
        volume: active,
        host: c_host(),
        instance: instance_of(c_host()),
    };
    let reads = Reads {
        shard: Some(&tenure),
        volume: Some(&held),
        listed: Some(&listed),
        peers: &[],
    };
    let bounds = crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits());
    let target = Target::of(&tenure);
    let polled = |reads: &Reads<'_>| {
        let (own, live) = (c_pair(), held.live(c_host()));
        poll(
            &holder,
            target,
            own,
            live,
            Ok(&report(&entries)),
            reads,
            &bounds,
        )
    };
    let foreign = Trigger::Attachment(Mismatch::Foreign(b.as_str().to_owned()));
    let retires = Retirement::new(active, Role::Active, target, foreign).unwrap();
    assert_eq!(polled(&reads), Verdict::Retire(retires));
    let clean = Reads {
        listed: Some(&shown),
        ..reads
    };
    assert_eq!(
        polled(&clean),
        Verdict::Continue,
        "the listing without the instance"
    );
}

#[test]
fn a_gone_entry_behind_an_older_entry_of_its_host_is_no_shed_candidate() {
    use crate::failover::reconcile::admits;
    use crate::failover::standbys::Closed;
    use EventKind::{Attach, Detach, Ended, Gone};
    let bounds = crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits());
    let (older, newer) = (instance_of(b_host()), instance_of(d_host()));
    let own = |kind, instance| event(kind, b_host(), instance);
    let (gone, mark_b) = (own(Gone, Some(newer)), own(Detach, None));
    let between = event(Detach, d_host(), None);
    let fronts: [(&str, Events<'_>, bool); 6] = [
        (
            "an unbound ended entry, the gone entry and a mark",
            &[own(Ended, None), gone, mark_b],
            false,
        ),
        (
            "a pinned ended entry and the gone entry as the last event",
            &[own(Ended, Some(older)), gone],
            true,
        ),
        (
            "an unbound attach, the gone entry and a detach",
            &[own(Attach, None), gone, mark_b],
            false,
        ),
        (
            "an unbound attach behind its detach, the gone entry and a mark",
            &[own(Attach, None), mark_b, gone, mark_b],
            false,
        ),
        (
            "a pinned ended entry, the gone entry and a mark",
            &[own(Ended, Some(older)), gone, mark_b],
            true,
        ),
        (
            "a pinned ended entry, the gone entry and a mark, each behind another host's event",
            &[own(Ended, Some(older)), between, gone, between, mark_b],
            true,
        ),
    ];
    let other = Host::new(shard_record().owner.get() + GENERATED).unwrap();
    let second = [
        event(Gone, other, Some(instance_of(other))),
        event(Detach, other, None),
    ];
    let peers = [row(b_host(), newer)];
    let pinned = RecordedPair {
        host: b_host(),
        pair: b_pair(),
        attach: 0,
    };
    for (row, front, pins) in fronts {
        let at = front.iter().position(|entry| entry.kind == Gone).unwrap();
        let shown = match pins {
            true => rows_of(&[older, instance_of(c_host())]),
            false => rows_of(&[instance_of(c_host())]),
        };
        for behind in [&[][..], &second] {
            let store = capped(front, behind, 16, true);
            if pins {
                rewrite_volume(&store, |volume| volume.pairs.push(pinned));
            }
            let before = volume_now(&store);
            let decoded = VolumeRecord::decode(&before.encode());
            assert_eq!(decoded.as_ref(), Ok(&before), "{row}");
            let read = |held: &VolumeRecord| {
                assert!(!held.bound_by_lookup(b_host()), "{row}: {held:?}");
                assert!(!admits(held, &peers, newer), "{row}: {held:?}");
                let entry = held.latest_entry(b_host()).map(|(seq, _)| seq);
                assert_eq!(entry, Some(at as u32), "{row}: {held:?}");
                let fenced = (held.deposed(b_host()), held.preemptable(&pinned));
                assert_eq!(fenced, (None, false), "{row}: {held:?}");
            };
            read(&before);
            let leaves = (!behind.is_empty()).then_some(front.len() + 2);
            let candidates: Vec<usize> = before.removable_gone(c_host()).collect();
            assert_eq!(candidates, Vec::from_iter(leaves), "{row}");
            let own: Vec<usize> = before.removable_gone(b_host()).collect();
            assert_eq!(own, Vec::from_iter([at].into_iter().chain(leaves)), "{row}");
            let closed = leaves.is_none().then_some(Closed::EntryCap);
            let third = Host::new(other.get() + 1).unwrap();
            assert_eq!(Closed::of(&before, third, &bounds), closed, "{row}");

            let mut steps = steps(&store);
            let witness = witness(&mut steps, &store).unwrap();
            let [volume, shard] = commits(&store);
            let listings = [(15, &shown[..]), (20, &shown[..])];
            let wrote = mark_with(&mut steps, &witness, &peers, listings, SETTLE);
            let after = volume_now(&store);
            read(&after);
            assert_eq!(after.events[..front.len()], before.events[..front.len()]);
            let Some(left) = leaves else {
                assert_eq!(wrote, Err(ReconcileError::Conflict), "{row}");
                assert_eq!((commits(&store), after), ([volume, shard], before), "{row}");
                continue;
            };
            assert_eq!((wrote, marked(&store)), (Ok(()), true), "{row}");
            assert_eq!(commits(&store), [volume + 1, shard], "{row}");
            assert_eq!(after.event(left as u32), None, "{row}: {after:?}");
            assert_eq!(after.events.len(), before.events.len(), "{row}");
        }
    }
}
