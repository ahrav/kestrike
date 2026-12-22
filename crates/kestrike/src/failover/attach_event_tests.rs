//! `Reconciler::record_attach` over a simulated store gives a provisioned volume one attach event for life.
//! After the first call the record is fresh with that event. A replay that names another host or another
//! era is refused `Conflict` and leaves the record and its commit count as they were; the exact replay
//! returns the same witness with no write. A provisioning record that is not the one provisioning wrote,
//! and an attached record another writer changed, are refused `Conflict` with no write as well.
//!
//! Each test reads what the calls did into a value and asserts afterwards, so a failure ends in the test's
//! own result line.

use crate::failover::evidence::Pair;
use crate::failover::identity::{Epoch, Exhid, Incarnation, Key as ReservationKey};
use crate::failover::reconcile::{ReconcileError, Reconciler};
use crate::failover::records::{
    AttachmentEvent, CreationSource, ERA, EventKind, Layout, Lineage, Modification, Record,
    RecordedPair, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::sim::{host, layout};
use crate::storage::store::sim::{AsReconciler, MemLog, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::store_tests::{OWNER, SPARE, client};

type Steps = Reconciler<AsReconciler<Shared>, MemLog>;

/// The volume every case attaches.
fn volume() -> VolumeId {
    VolumeId::new("vol-0c").unwrap()
}

/// The long-running reconciler, over the store as its principal reaches it.
fn reconciler(store: &Shared) -> Steps {
    Reconciler::new(Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap())
}

#[unit_fixture]
/// The attach event of `holder` at `era`.
fn attach_event(holder: u64, era: u32) -> AttachmentEvent {
    AttachmentEvent {
        seq: 0,
        kind: EventKind::Attach,
        host: host(holder),
        era,
        instance: None,
    }
}

#[unit_fixture]
/// The record `provision` and then `record_attach(volume(), host(OWNER), ERA)` leave.
fn attached_record() -> VolumeRecord {
    VolumeRecord {
        volume: volume(),
        state: VolumeState::Fresh,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: layout(),
        next: 1,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: vec![attach_event(OWNER, ERA)],
        shard: None,
    }
}

/// The commits the store holds for the volume record and the record stored now.
fn held(store: &Shared) -> (usize, VolumeRecord) {
    let inner = store.0.borrow();
    let key = Key::Volume(volume());
    let item = inner.current(&key).unwrap();
    (
        inner.commit_count(&key),
        VolumeRecord::decode(&item.value).unwrap(),
    )
}

/// A store whose volume record `provision` created, with no event.
fn provisioned() -> (Shared, Steps) {
    let store = Shared::new();
    let mut steps = reconciler(&store);
    steps.provision(volume(), layout()).unwrap();
    (store, steps)
}

/// A store whose volume `record_attach` attached to the owner at `ERA`.
fn attached() -> (Shared, Steps) {
    let (store, mut steps) = provisioned();
    steps.record_attach(volume(), host(OWNER), ERA).unwrap();
    (store, steps)
}

#[unit_fixture]
/// Replaces the volume record with `edit` of it, as another writer.
fn edit_volume(store: &Shared, edit: fn(&VolumeRecord) -> VolumeRecord) {
    let mut other = client(store);
    let read = other.read::<VolumeRecord>(Key::Volume(volume())).unwrap();
    let next = edit(read.value());
    other.replace(&read, next).unwrap();
}

/// What one `record_attach` call left: its result without the witness, the commits it added to the volume
/// record, and whether the stored record is the one the call found.
type Left = (Result<(), ReconcileError>, usize, bool);

#[unit_fixture]
/// Calls `record_attach` for `holder` at `era` and reads what it left in `store`.
fn record_attach(store: &Shared, steps: &mut Steps, holder: u64, era: u32) -> Left {
    let (commits, found) = held(store);
    let result = steps.record_attach(volume(), host(holder), era).map(drop);
    let (after, stored) = held(store);
    (result, after - commits, stored == found)
}

const REFUSED: Left = (Err(ReconcileError::Conflict), 0, true);

/// A volume recorded attached to the owner at `ERA` holds that event for life: a replay naming another host,
/// another era, or both is refused `Conflict`, and the record and its commit count stay as the attach left
/// them. One store per replay, so no replay rests on what another left.
#[test]
fn a_replay_with_another_host_or_another_era_is_refused_conflict_with_no_write() {
    let replays = [
        ("another host", SPARE, ERA),
        ("another era", OWNER, ERA + 1),
        ("another host and era", SPARE, ERA + 1),
    ];
    let observed = replays.map(|(case, holder, era)| {
        let (store, mut steps) = attached();
        let before = held(&store);
        let left = record_attach(&store, &mut steps, holder, era);
        (case, before, left, held(&store))
    });
    let fresh = (2, attached_record());
    assert_eq!(
        observed,
        replays.map(|(case, _, _)| (case, fresh.clone(), REFUSED, fresh.clone()))
    );
}

/// Without a foreign name the first call writes the record fresh with its one event, and the
/// exact replay, era included, returns the same witness and writes nothing.
#[test]
fn the_exact_replay_returns_the_witness_with_no_write() {
    let (store, mut steps) = provisioned();
    let provisioning = held(&store);
    let first = steps.record_attach(volume(), host(OWNER), ERA);
    let recorded = held(&store);
    let replay = steps.record_attach(volume(), host(OWNER), ERA);
    let replayed = held(&store);
    let fresh = (2, attached_record());
    assert_eq!(
        provisioning,
        (
            1,
            VolumeRecord {
                state: VolumeState::Provisioning,
                next: 0,
                events: Vec::new(),
                ..attached_record()
            }
        ),
        "premise: provision wrote a provisioning record with no event"
    );
    assert!(first.is_ok(), "the first attach: {first:?}");
    assert_eq!(recorded, fresh);
    assert_eq!(replay, first);
    assert_eq!(replayed, fresh);
}

#[unit_fixture]
fn foreign(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        source: CreationSource::Foreign,
        ..held.clone()
    }
}

fn snapshot(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        lineage: Lineage::Snapshot,
        ..held.clone()
    }
}

#[unit_fixture]
fn cloned(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        lineage: Lineage::Clone,
        ..held.clone()
    }
}

#[unit_fixture]
fn modifying(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        modification: Some(Modification::InProgress),
        ..held.clone()
    }
}

#[unit_fixture]
fn modified(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        modification: Some(Modification::Completed),
        ..held.clone()
    }
}

#[unit_fixture]
/// `held` with a layout one unit below the floor `Layout::check_floor` admits.
fn below_floor(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        layout: Layout {
            units: 17,
            ..held.layout
        },
        ..held.clone()
    }
}

#[unit_fixture]
/// `held` with its first retained event numbered one, as after a compaction.
fn compacted(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        next: held.next + 1,
        events: (held.events.iter())
            .map(|event| AttachmentEvent {
                seq: event.seq + 1,
                ..*event
            })
            .collect(),
        ..held.clone()
    }
}

#[unit_fixture]
/// `held` with a recorded pair of the owner pinned to its first attach event.
fn registered(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        pairs: vec![RecordedPair {
            host: host(OWNER),
            pair: Pair {
                exhid: Exhid::new([0xE1; 16]).unwrap(),
                key: ReservationKey::new(Epoch::new(2).unwrap(), Incarnation::new(1).unwrap()),
            },
            attach: held.events[0].seq,
        }],
        ..held.clone()
    }
}

/// `held` with its fence raised to the session `(1, 2)`.
fn fenced(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        fence: crate::net::ownership::session_of(1, 2),
        ..held.clone()
    }
}

#[unit_fixture]
/// `held` with a detach event of the owner after its attach event.
fn detached(held: &VolumeRecord) -> VolumeRecord {
    let mut next = held.clone();
    next.push(EventKind::Detach, host(OWNER), ERA);
    next
}

fn active(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        state: VolumeState::Active,
        ..held.clone()
    }
}

fn retired(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        state: VolumeState::Retired,
        ..held.clone()
    }
}

#[unit_fixture]
fn deleted(held: &VolumeRecord) -> VolumeRecord {
    VolumeRecord {
        state: VolumeState::Deleted,
        ..held.clone()
    }
}

type Edit = (&'static str, fn(&VolumeRecord) -> VolumeRecord);

/// A store whose volume record another writer created as `record`. The store's successor rules let no
/// replacement change a record's source, lineage or layout, so a record that differs in one of them exists
/// only by its creation.
fn created(record: VolumeRecord) -> (Shared, Steps) {
    let store = Shared::new();
    client(&store)
        .create(Key::Volume(volume()), record)
        .unwrap();
    let steps = reconciler(&store);
    (store, steps)
}

/// A provisioning record with no event that is not the one provisioning wrote takes no attach event: created
/// with a foreign source, a lineage, a modification record, a layout below the floor or a nonzero fence, it
/// refuses the first `record_attach` with `Conflict` and nothing is written. One store per case.
#[test]
fn a_provisioning_record_provisioning_did_not_write_takes_no_event() {
    let cases: [Edit; 7] = [
        ("a foreign source", foreign),
        ("a snapshot lineage", snapshot),
        ("a clone lineage", cloned),
        ("a modification in progress", modifying),
        ("a completed modification", modified),
        ("a layout below the floor", below_floor),
        ("a nonzero fence", fenced),
    ];
    let provisioning = VolumeRecord {
        state: VolumeState::Provisioning,
        next: 0,
        events: Vec::new(),
        ..attached_record()
    };
    let observed = cases.map(|(case, edit)| {
        let (store, mut steps) = created(edit(&provisioning));
        (case, record_attach(&store, &mut steps, OWNER, ERA))
    });
    assert_eq!(observed, cases.map(|(case, _)| (case, REFUSED)));
}

/// An attached record another writer changed no longer returns its witness: moved past fresh, or holding a
/// second event, a modification record, a compacted history, a recorded pair or a nonzero fence, it refuses
/// the exact replay with `Conflict` and nothing is written. One store per case.
#[test]
fn an_attached_record_another_writer_changed_refuses_the_exact_replay() {
    let cases: [Edit; 9] = [
        ("the active state", active),
        ("the retired state", retired),
        ("the deleted state", deleted),
        ("a second attachment event", detached),
        ("a modification in progress", modifying),
        ("a completed modification", modified),
        ("a compacted attachment history", compacted),
        ("a recorded pair", registered),
        ("a nonzero fence", fenced),
    ];
    let observed = cases.map(|(case, edit)| {
        let (store, mut steps) = attached();
        edit_volume(&store, edit);
        (case, record_attach(&store, &mut steps, OWNER, ERA))
    });
    assert_eq!(observed, cases.map(|(case, _)| (case, REFUSED)));
}

/// A fresh record that holds exactly this event but was created with another source, a lineage or a layout
/// below the floor is not a provisioned one: it refuses the exact replay with `Conflict` and nothing is
/// written. One store per case.
#[test]
fn a_fresh_record_of_another_origin_refuses_the_exact_replay() {
    let cases: [Edit; 4] = [
        ("a foreign source", foreign),
        ("a snapshot lineage", snapshot),
        ("a clone lineage", cloned),
        ("a layout below the floor", below_floor),
    ];
    let observed = cases.map(|(case, edit)| {
        let (store, mut steps) = created(edit(&attached_record()));
        (case, record_attach(&store, &mut steps, OWNER, ERA))
    });
    assert_eq!(observed, cases.map(|(case, _)| (case, REFUSED)));
}
