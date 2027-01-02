use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::Open;
use super::super::capture_tests::{GetRun, policy_every, published, replaced};
use super::super::step_tests::{
    Held, STEP_US, fill, judged, settled_end, step_duties_on, tick_fills, warm_objects,
};
use super::super::tests::Filling;
use super::{
    Answer, Requested, Volume, at_open, own_alone, record_of, requested, transfer_request, warm,
};
use crate::failover::planned::ExitKind;
use crate::failover::records::{
    Ancestry, Host as HostId, NamedCheckpoint, ShardRecord, StatedLimits,
};
use crate::failover::report::{ExitStatus, RecoveryStatus, Resume};
use crate::failover::restart::tests::{host as owner_host, own};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, Event};
use crate::failover::takeover::tests::{
    attach_b, b_host, c_host, designate, rewrite, rewrite_volume,
};
use crate::host::fallback::reach_tests::Host;
use crate::host::fallback::tests::owner;
use crate::host::fallback::{Fallback, fall_back};
use crate::host::fencer_tests::commands;
use crate::host::recover_tests::Identity;
use crate::host::serve::loop_tests::{
    Rounds, TestOwner, staged_over_on, staged_restart_as_on, take_over,
};
use crate::host::serve::tests::{content, inline, warm_volume_wide};
use crate::host::{Exit, HostGate, Rerun};
use crate::net::Outcome as Fetched;
use crate::net::ownership::Shard;
use crate::storage::gate_fixture::Control;
use crate::storage::owner_fixture::residents;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{
    CAPS, checkpoint_entries, object_key, placed, stated, storage, storage_changed, storage_of,
    storage_sized,
};
use crate::storage::{
    CaptureEntry, ExtentLocator, LoadCause, LoadRefusal, MetadataOutcome, Quiesced, Readiness,
    ReservationCommand, Storage, WorkBudget,
};

/// The storage a target restarts over.
type Make = fn() -> Storage<TestPlatform>;

/// The answer to one GET: the object's number, how the GET ended and the bytes it surfaced.
type Get = (u8, Fetched, Vec<u8>);

/// The last placement window of the owner's pool of 64 slots runs from this slot to [`LAST_SLOT`].
const FIRST_SLOT: usize = 60;

/// The last slot of the owner's pool of 64.
const LAST_SLOT: usize = 63;

/// The pool slots of the fewer-slots case's target, whose pool therefore holds no slot [`LAST_SLOT`].
const TARGET_SLOTS: usize = LAST_SLOT;

/// The limits of a storage that a warm load over it reads: its pool slots, its payload units and the units its
/// reserve holds back from loaded extents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Limits {
    slots: usize,
    payload_units: u64,
    reserve_units: u64,
}

/// The limits of the owner's storage, which each owner tenure of these histories must have run on.
const OWNER: Limits = Limits {
    slots: LAST_SLOT + 1,
    payload_units: PAYLOAD_UNITS,
    reserve_units: 1,
};

/// The limits of `storage`, read from its live pool.
fn limits(storage: &Storage<TestPlatform>) -> Limits {
    let descriptor = storage.pool_report().expect("a live pool").descriptor;
    let floor = storage.floor_terms().expect("a live pool");
    Limits {
        slots: descriptor.slot_count,
        payload_units: descriptor.geometry.payload_units(),
        reserve_units: floor.reserve_units,
    }
}

/// Whether `served` answers one GET of each of `asked`, in order, as a tenure that holds exactly `held` answers it:
/// an object of `held` complete with its exact bytes, and any other key missing with no byte.
fn answers(served: &[Get], asked: impl Iterator<Item = u8>, held: &Held) -> bool {
    served.iter().map(|(n, ..)| *n).eq(asked)
        && (served.iter().cloned()).all(|get| judged(held, get).is_ok())
}

/// The keys the placement tenure fills, in order: the first `count` keys above the driver's key set whose placement
/// window is the last one of the owner's pool. A fill takes the lowest free slot of its key's window and the warm
/// volume's objects hold no slot of that window, so the `count`th key takes the window's `count`th slot; the case's
/// premise reads each slot back by a lookup.
fn last_window_keys(count: usize) -> Vec<u8> {
    let owner = storage(1);
    let above = *super::super::step_tests::KEYS.end() + 1..=u8::MAX;
    let keys: Vec<u8> = (above.filter(|&n| placed(&owner, n).1 == FIRST_SLOT))
        .take(count)
        .collect();
    assert_eq!(keys.len(), count, "premise: keys of the last window");
    keys
}

/// What the placement tenure left, with its readings as plain values.
struct Placement {
    volume: Volume,
    /// The limits of the storage the tenure ran on.
    ran: Limits,
    /// The record the store holds after the tenure.
    record: ShardRecord,
    /// How the tenure ended: stopped for a tenure that placed every key, and a fault that names the object and the
    /// refusal for one whose FILL the storage refused to publish.
    exit: Exit,
    /// The proof of the owner's shutdown; `None` where the teardown kept the owner.
    returned: Option<Quiesced>,
    /// The objects the owner holds at the tenure's end: the warm volume's and the placed keys'.
    held: Held,
    /// The placed keys in fill order, and the slot a lookup found each in once the last fill published.
    keys: Vec<u8>,
    slots: Vec<Option<usize>>,
    /// The turns on which the storage refused a fill's begin or its reservation. The key of a refused turn stays
    /// pending for the tenure's next fill turn, where the tenure reaches one.
    unbegun: u32,
    /// The answers to one GET of each held key, in key order, sent once the last fill published.
    served: Vec<Get>,
}

/// The placement tenure: the owner's tenure of a warm volume that holds `held`, on the 64-slot storage, whose duties
/// publish on their own. Behind its first Publish it fills `keys` in order, each once the fill before it published,
/// and reads the slot of each by a lookup. It then answers one GET of each object it holds and stops once the record
/// certifies its suffix to the log's durable end with the log idle, so the next tenure's load restores every placed
/// key.
///
/// A FILL whose publish the storage refuses ends the tenure on that turn. The tenure's exit is then a fault that
/// names the object and the refusal, unless an exit of the same turn takes precedence: the exit `serve` reads from
/// the owner's own state, and behind it the exit the duties returned. A turn on which the storage refuses a fill's
/// begin or reservation is counted, and the key stays pending for the tenure's next fill turn, where the tenure
/// reaches one. A tenure that neither settles nor is refused runs into the stage's round bound, whose panic `serve`
/// contains; the stage then asserts that its rounds stayed below that bound, and the case fails there, ahead of any
/// reading of this function.
fn placement_tenure((volume, mut held): (Volume, Held), keys: &[u8]) -> Placement {
    held.extend(keys.iter().map(|&n| (n, content(n, n))));
    let asked: Vec<u8> = held.keys().copied().collect();
    staged_over_on(
        volume,
        own_alone(),
        || storage(1),
        |mut stage| {
            let policy = Some(policy_every(1_000_000));
            let mut duties = step_duties_on(&stage, stage.store.clone(), policy, STEP_US);
            let (storage, store) = (stage.storage, stage.store.clone());
            let ran = limits(storage);
            let session = (stage.owner.as_ref().expect("a live owner")).tenure().get();
            let mut reader = storage.register().expect("a registration");
            let mut filling: Filling<'_> = None;
            let (mut at, mut slots, mut unbegun) = (0, Vec::new(), 0);
            let (filled, settled) = (Cell::new(false), Cell::new(false));
            let mut gets = GetRun::new(&asked);
            let (served, _) = stage.serve_until(
                |rounds, _, stop| {
                    if filled.get() && gets.turn(rounds) && settled.get() {
                        stop.store(true, std::sync::atomic::Ordering::Release);
                    }
                },
                |owner, now| {
                    tick_fills(storage, now);
                    let exit = duties.turn(owner, now);
                    let open = duties.open() == Open::Opened && published(&duties) > 0;
                    if open && at < keys.len() {
                        let n = keys[at];
                        match fill(owner, storage, &mut filling, (n, &content(n, n))) {
                            None => unbegun += u32::from(filling.is_none()),
                            Some(Ok(())) => at += 1,
                            Some(Err(refusal)) => {
                                let fault = format!("object {n}: the FILL refused {refusal:?}");
                                return exit.or(Some(Exit::Fault(fault)));
                            }
                        }
                    }
                    if at == keys.len() && !filled.get() {
                        filled.set(true);
                        let slot = |&n: &u8| {
                            let mut budget = WorkBudget::new(1 << 16);
                            let found = reader.lookup(&object_key(n), 4, &mut budget);
                            found.ok().map(|lease| lease.id().slot_index())
                        };
                        slots = keys.iter().map(slot).collect();
                    }
                    let end = settled_end(storage);
                    let record = record_of(&store);
                    let own = (record.ancestry.as_slice().iter())
                        .find(|suffix| suffix.session == session);
                    settled.set(own.zip(end).is_some_and(|(own, end)| own.certified == end));
                    exit
                },
            );
            Placement {
                volume: (stage.store.clone(), stage.media.clone()),
                ran,
                record: record_of(&stage.store),
                exit: served.exit,
                returned: (served.teardown.as_ref().ok()).map(|shutdown| shutdown.proof),
                held,
                keys: keys.to_vec(),
                slots,
                unbegun,
                served: gets.done,
            }
        },
    )
}

#[derive(Debug)]
struct Next {
    live: (Readiness, MetadataOutcome),
    /// The entries its load installed and the residents its pool held, before any GET.
    installed: u64,
    residents: usize,
    /// The answers to one GET of each key the owner held, in key order, as far as the tenure got.
    served: Vec<Get>,
    /// How the tenure ended behind its GETs, and the proof of its shutdown; `None` where the teardown kept the owner.
    ended: (Exit, Option<Quiesced>),
}

thread_local! {
    static ASKED_ON: Cell<Option<ShardRecord>> = const { Cell::new(None) };
}

fn noted_request(record: &ShardRecord) -> Vec<u8> {
    ASKED_ON.set(Some(*record));
    transfer_request(record)
}

fn requested_toward(
    volume: Volume,
    (make, wanted): (Make, Limits),
    deliver: super::Deliver,
    held: &Held,
) -> (Requested, ShardRecord, ShardRecord) {
    let before = record_of(&volume.0);
    let limits: StatedLimits = stated(&make());
    let counts = (limits.slots.get(), limits.payload_units.get());
    assert_eq!(
        (counts, limits.reserve_units.get(), limits.admitted),
        (
            (wanted.slots as u64, wanted.payload_units),
            wanted.reserve_units,
            true
        ),
        "premise: the limits the target's pair states"
    );
    requested_stating(volume, Some(limits), deliver, (before, held))
}

/// Has the pair of `host` in the volume record of `store` state `limits`.
fn state(store: &Shared, host: HostId, limits: Option<StatedLimits>) {
    rewrite_volume(store, |record| {
        let pair = (record.pairs.iter_mut()).find(|pair| pair.host == host);
        pair.expect("premise: an enrolled host").limits = limits;
    });
}

fn requested_stating(
    volume: Volume,
    limits: Option<StatedLimits>,
    deliver: super::Deliver,
    (before, held): (ShardRecord, &Held),
) -> (Requested, ShardRecord, ShardRecord) {
    state(&volume.0, c_host(), limits);
    ASKED_ON.set(None);
    super::GETS_ON.with(|keys| *keys.borrow_mut() = held.keys().copied().collect());
    let ran = Cell::new(None);
    let deadline = super::super::roll_tests::deadline();
    let left = requested(
        (volume, noted_request, deliver),
        Answer::Commit,
        deadline,
        |duties| ran.set(Some(self::limits(duties.lane.storage()))),
    );
    super::GETS_ON.with(|keys| keys.borrow_mut().clear());
    let ran = ran.get();
    assert_eq!(ran, Some(OWNER), "premise: the requested tenure's storage");
    let asked_on = ASKED_ON
        .take()
        .expect("premise: the tenure received the request");
    (left, before, asked_on)
}

/// The volume and the reservation table a requested tenure left.
fn world(left: &Requested) -> (Volume, Control) {
    (left.volume.clone(), left.registry.clone())
}

fn restarted(
    identity: Identity,
    world: (Volume, Control),
    (make, wanted): (Make, Limits),
    held: &Held,
) -> Next {
    let asked: Vec<u8> = held.keys().copied().collect();
    staged_restart_as_on(identity, world, make, |mut stage| {
        let built = limits(stage.storage);
        assert_eq!(built, wanted, "premise: the restart's storage");
        let owner = stage.owner.as_ref().expect("a live owner");
        let live = (owner.readiness(), owner.volume_metadata_outcome());
        let installed = owner.recovery_report().warm.installed;
        let residents = residents(stage.storage);
        let mut gets = GetRun::new(&asked);
        let served = stage.serve(
            |rounds, _, stop| {
                if gets.turn(rounds) {
                    stop.store(true, std::sync::atomic::Ordering::Release);
                }
            },
            |_, _| {},
        );
        let returned = (served.teardown.as_ref().ok()).map(|shutdown| shutdown.proof);
        Next {
            live,
            installed,
            residents,
            served: gets.done,
            ended: (served.exit, returned),
        }
    })
}

/// Whether `next` served to its stop over an empty cache: no object of `held` is installed, and each of their keys
/// misses.
fn cold(next: &Next, held: &Held) -> bool {
    next.live == (Readiness::Live, MetadataOutcome::Open)
        && (next.installed, next.residents) == (0, 0)
        && answers(&next.served, held.keys().copied(), &Held::new())
        && next.ended == (Exit::Stopped, Some(Quiesced::AllReturned))
}

fn holds(next: &Next, held: &Held) -> bool {
    let count = held.len() as u64;
    next.live == (Readiness::Live, MetadataOutcome::Open)
        && (next.installed, next.residents as u64) == (count, count)
        && answers(&next.served, held.keys().copied(), held)
        && next.ended == (Exit::Stopped, Some(Quiesced::AllReturned))
}

fn resumed(left: &Requested, asked_on: &ShardRecord) -> Result<(), &'static str> {
    let target = Resume::Target;
    let started = left.started == Some(ExitKind::Transfer { target: c_host() });
    let reads = left.status == Some(ExitStatus::Resumed(target));
    if !started || left.resumed != Some(target) || !reads {
        return Err(UNRESUMED);
    }
    if left.drained || !left.admission_open || left.commands_after.is_some() {
        return Err("the owner stopped fills or withdrew");
    }
    let kept = ShardRecord {
        ancestry: asked_on.ancestry,
        ..left.record
    };
    if left.resumed_on != Some(*asked_on) || kept != *asked_on {
        return Err("the store holds another record than the request was sealed for");
    }
    if (&left.exit, left.returned) != (&Exit::Stopped, Some(Quiesced::AllReturned)) {
        return Err("the tenure did not serve to its stop");
    }
    Ok(())
}

/// Whether the owner's requested tenure passed the cut rule and transferred: its exit is stopped, it started a
/// transfer to the named standby and resumed nothing, the record names the standby owner with no standby two
/// attempts above `attempts`, the record's count before the tenure, and the tracked exit reads exited.
fn transferred(left: &Requested, attempts: u32) -> bool {
    let c = crate::failover::takeover::tests::c_host();
    let record = &left.record;
    left.exit == Exit::Stopped
        && left.started == Some(ExitKind::Transfer { target: c })
        && left.resumed.is_none()
        && (record.owner, record.standby, record.attempts) == (c, None, attempts + 2)
        && left.status == Some(ExitStatus::Exited)
}

/// A row of a checkpoint: its slot, its key and the payload units its extent names.
type Row = (usize, [u8; 32], u64);

/// The rows of the checkpoint the record names behind the owner's requested tenure, read from the media under the
/// owner's geometry, ascending by slot. A checkpoint holds one row for each extent of an entry; every entry of these
/// histories holds one extent, which is asserted, so each decoded entry is one row.
fn rows(left: &Requested) -> Vec<Row> {
    let named = (left.record.checkpoint).expect("premise: the record names a checkpoint");
    let entries = checkpoint_entries(&storage(1), &left.volume.1, (shard(), named));
    let row = |entry: &CaptureEntry| {
        assert_eq!(entry.extents.len(), 1, "premise: one extent an entry");
        let units = u64::from(ExtentLocator::from_bits(entry.extents[0]).len_units());
        (entry.slot(), entry.key, units)
    };
    let mut rows: Vec<Row> = entries.iter().map(row).collect();
    rows.sort_unstable();
    rows
}

/// The rows of the checkpoint the record names behind the owner's requested tenure, with the premise asserted that
/// every case which runs a handoff's target over the shared media rests on, the four landed histories through
/// `assert_landed` and the one that calls this itself: the tenure shut down with every accepted command
/// returned, the record names a checkpoint other than `before`, the one it named ahead of the tenure, and that
/// checkpoint holds one row for each object of `held` and no other. The comparison with `before` shows that the
/// record's checkpoint changed across the tenure, and not that the tenure's drain published it.
fn drained(left: &Requested, before: Option<NamedCheckpoint>, held: &Held) -> Vec<Row> {
    let shut = Some(Quiesced::AllReturned);
    assert_eq!(
        left.returned, shut,
        "premise: the requested tenure shut down"
    );
    assert_ne!(
        left.record.checkpoint, before,
        "premise: the record's checkpoint changed across the requested tenure"
    );
    let rows = rows(left);
    let mut keys: Vec<[u8; 32]> = rows.iter().map(|(_, key, _)| *key).collect();
    keys.sort_unstable();
    let mut wanted: Vec<[u8; 32]> = held.keys().map(|&n| object_key(n)).collect();
    wanted.sort_unstable();
    assert_eq!(
        keys, wanted,
        "premise: the keys of the checkpoint the record names"
    );
    rows
}

/// Asserts that the target's first restart, whose reservation commands the table logged from the command `from` on,
/// took its reservation by one preempt: the lineage preempt of the owner's key. A self preempt names the target's own
/// key and does not pass, alone or behind the lineage preempt.
fn assert_lineage(left: &Requested, from: usize) {
    let table = left.registry.borrow();
    let preempts = (table.log[from..].iter()).filter_map(|command| match command {
        ReservationCommand::PreemptLineage(preempt) => Some(("lineage", preempt.preempted())),
        ReservationCommand::PreemptAndAbort(alone) => Some(("self", alone.pair().key)),
        ReservationCommand::PreemptEnded(ended) => Some(("ended", ended.ended())),
        _ => None,
    });
    assert_eq!(
        preempts.collect::<Vec<_>>(),
        [("lineage", own().key)],
        "premise: the preempts of the target's first restart, each with the key it names"
    );
}

/// Asserts the placement tenure's part of the fewer-slots premise, for a fill order that puts the last placed key in
/// slot `last`: the tenure ran on a storage of the limits [`OWNER`], the storage refused no fill's begin, reservation
/// or publish, the tenure stopped and shut down with every accepted command returned, a lookup found the placed keys
/// in the slots from the last window's first up to `last`, in fill order, and the GET of each held key completed
/// with its exact bytes.
fn assert_placed(placement: &Placement, last: usize) {
    assert_eq!(
        placement.ran, OWNER,
        "premise: the placement tenure's storage"
    );
    assert_eq!(
        placement.unbegun, 0,
        "premise: no fill's begin or reservation was refused"
    );
    let ended = (&placement.exit, placement.returned);
    let stopped = (&Exit::Stopped, Some(Quiesced::AllReturned));
    assert_eq!(ended, stopped, "premise: the placement tenure's end");
    let wanted: Vec<Option<usize>> = (FIRST_SLOT..=last).map(Some).collect();
    assert_eq!(
        placement.slots, wanted,
        "premise: the slots of the placed keys"
    );
    let held = &placement.held;
    assert!(
        answers(&placement.served, held.keys().copied(), held),
        "premise: the placement tenure served {:?}",
        placement.served
    );
}
/// The payload units of the fixture's storage, and the units the rows of the warm volume's checkpoint name: four
/// objects of one unit each.
const PAYLOAD_UNITS: u64 = 65;
const UNITS_NAMED: u64 = 4;

/// The owner's storage with `reserve` units held back from loaded extents in place of the owner's one, so a load
/// admits rows that name at most [`PAYLOAD_UNITS`] less `reserve` units. Slot count, volume, prefix and payload
/// length are the owner's.
fn reserving(reserve: u64) -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.reserve_units = reserve)
}

const UNRESUMED: &str = "the owner's exit did not resume for the target's limits";

/// The resumed tenure answers a GET of every object in `held` with its exact bytes before it stops. The owner
/// restarted over what that tenure left answers the same.
fn assert_resumed(left: &Requested, asked_on: &ShardRecord, held: &Held) {
    let stored = (left.resumed_on, left.record);
    assert_eq!(resumed(left, asked_on), Ok(()), "{stored:?}");
    assert!(
        answers(&left.served_on, held.keys().copied(), held),
        "the resumed tenure served {:?}",
        left.served_on
    );
    let owner = restarted(Identity::owner(), world(left), (|| storage(1), OWNER), held);
    assert!(holds(&owner, held), "{owner:?}");
}

/// After the transfer lands, the restarted standby serves the exact bytes of every object in `held`, behind a
/// restart that preempted the owner's registration.
fn assert_landed(left: &Requested, before: &ShardRecord, held: &Held) {
    assert!(transferred(left, before.attempts), "{:?}", left.record);
    drained(left, before.checkpoint, held);
    let from = commands(&left.registry).len();
    let target = restarted(
        Identity::standby(),
        world(left),
        (|| storage(1), OWNER),
        held,
    );
    assert_lineage(left, from);
    assert!(holds(&target, held), "{target:?}");
}

#[test]
fn a_handoff_to_a_target_of_one_pool_slot_fewer_resumes_ahead_of_the_withdrawal() {
    let narrow = Limits {
        slots: TARGET_SLOTS,
        ..OWNER
    };
    let make: Make = || storage_of(TARGET_SLOTS, [61, 61]);
    inline(|| {
        let keys = last_window_keys(LAST_SLOT + 1 - FIRST_SLOT);
        let placement = placement_tenure((warm(), warm_objects()), &keys);
        assert_placed(&placement, LAST_SLOT);
        let held = &placement.held;
        let (left, _, asked_on) =
            requested_toward(placement.volume.clone(), (make, narrow), at_open, held);
        assert_resumed(&left, &asked_on, &placement.held);
        let placement = placement_tenure((warm(), warm_objects()), &keys);
        assert_placed(&placement, LAST_SLOT);
        let (volume, held) = (placement.volume.clone(), &placement.held);
        let (left, before, asked_on) =
            requested_toward(volume, (|| storage(1), OWNER), at_open, held);
        assert_eq!(
            resumed(&left, &asked_on),
            Err("the owner's exit did not resume for the target's limits")
        );
        assert_landed(&left, &before, &placement.held);
    });
}

#[test]
fn a_handoff_to_a_target_of_equal_slots_and_a_larger_reserve_resumes_ahead_of_the_withdrawal() {
    let raised = Limits {
        reserve_units: PAYLOAD_UNITS - UNITS_NAMED + 1,
        ..OWNER
    };
    let make: Make = || reserving(PAYLOAD_UNITS - UNITS_NAMED + 1);
    let held = warm_objects();
    inline(|| {
        let (left, _, asked_on) = requested_toward(warm(), (make, raised), at_open, &held);
        assert_resumed(&left, &asked_on, &held);
        let (left, before, asked_on) =
            requested_toward(warm(), (|| storage(1), OWNER), at_open, &held);
        assert_eq!(
            resumed(&left, &asked_on),
            Err("the owner's exit did not resume for the target's limits")
        );
        assert_landed(&left, &before, &held);
    });
}

const SERVING_CAPS: Option<(usize, usize)> = Some((16, 3 * crate::storage::IO_UNIT));
const LOWERED_CAPS: Option<(usize, usize)> = Some((16, 200));
const LARGE_BODY: usize = 5000;

fn lowered() -> Storage<TestPlatform> {
    let outer = CAPS.replace(LOWERED_CAPS);
    let storage = storage(1);
    CAPS.set(outer);
    storage
}

fn opened(duties: &super::TestDuties<'_>) -> bool {
    duties.open() == Open::Opened
}

fn large_filled(_: bool) -> bool {
    super::LARGE_FILLED.get() == Some(true)
}

#[test]
fn a_handoff_to_a_target_of_the_owner_s_other_limits_and_a_smaller_largest_object_resumes_ahead_of_the_withdrawal()
 {
    let mut held = warm_objects();
    let key = object_key(super::LARGE);
    held.insert(
        super::LARGE,
        [&key[..4], &vec![0x5a; LARGE_BODY][..]].concat(),
    );
    let fill = Some((opened as super::Due, LARGE_BODY));
    let histories = || {
        let largest = |storage: Storage<TestPlatform>| stated(&storage).largest_units.get();
        assert_eq!(
            (largest(storage(1)), largest(lowered())),
            (4, 1),
            "premise: the largest record of the owner's storage and of the target's, in units"
        );
        let (left, _, asked_on) = requested_toward(warm(), (lowered, OWNER), large_filled, &held);
        assert_eq!(
            super::LARGE_FILLED.get(),
            Some(true),
            "premise: the large object published"
        );
        assert_resumed(&left, &asked_on, &held);
        let (left, before, asked_on) =
            requested_toward(warm(), (|| storage(1), OWNER), large_filled, &held);
        assert_eq!(
            resumed(&left, &asked_on),
            Err("the owner's exit did not resume for the target's limits")
        );
        assert_landed(&left, &before, &held);
    };
    inline(|| {
        super::with_cell(&CAPS, SERVING_CAPS, || {
            super::with_cell(&super::LARGE_FILL, fill, histories)
        })
    });
}

#[test]
fn a_handoff_to_a_target_whose_pair_states_no_limits_hands_the_shard_over() {
    let held = warm_objects();
    inline(|| {
        let volume = warm();
        let before = record_of(&volume.0);
        let (left, before, asked_on) = requested_stating(volume, None, at_open, (before, &held));
        let enrolled = crate::failover::takeover::tests::volume_now(&left.volume.0);
        let unstated =
            (enrolled.pairs.iter()).any(|pair| pair.host == c_host() && pair.limits.is_none());
        assert!(unstated, "premise: the standby's pair states no limits");
        assert_eq!(
            resumed(&left, &asked_on),
            Err("the owner's exit did not resume for the target's limits")
        );
        assert_landed(&left, &before, &held);
    });
}

/// A start's refused load: its outcome, its cause and whether the fallback dropped the checkpoint.
type Refused = (MetadataOutcome, Option<LoadCause>, bool);

/// The target's first restart over the storage of `target`, behind a landed transfer: the outcome and the cause of
/// its refused load, and whether the fallback dropped the checkpoint. The restart preempted the owner's registration.
fn refused_at_the_target(left: &Requested, target: (Make, Limits)) -> Refused {
    let from = commands(&left.registry).len();
    let refused = first_start(&world(left), target)
        .expect_err("premise: the target's load refuses the owner's checkpoint");
    assert_lineage(left, from);
    refused
}

/// The standby's first start over the storage `make` builds: the count of the objects it installed where it came up,
/// or its refused load, with the fallback behind it.
fn first_start(
    ((store, media), registry): &(Volume, Control),
    (make, wanted): (Make, Limits),
) -> Result<u64, Refused> {
    let first = make();
    assert_eq!(limits(&first), wanted, "premise: the target's storage");
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let host = Host::over((store, registry, media), &first).restarting_as(Identity::standby());
    host.run(|brought, _, _, given| {
        let unbrought = match brought {
            Ok(owner) => return Ok(owner.recovery_report().warm.installed),
            Err(unbrought) => unbrought,
        };
        let refused = {
            let owner = owner(unbrought);
            let cause = owner.recovery_report().warm.cause;
            (owner.volume_metadata_outcome(), cause)
        };
        let gate = HostGate::qualified();
        let returned = fall_back(&gate, unbrought, &mut client(store), given, &mut status);
        Err((
            refused.0,
            refused.1,
            matches!(returned, Fallback::Dropped(_)),
        ))
    })
}

#[test]
fn a_handoff_to_a_target_whose_pair_states_no_limits_and_whose_reserve_is_larger_lands_and_starts_the_target_cold()
 {
    let raised = Limits {
        reserve_units: PAYLOAD_UNITS - UNITS_NAMED + 1,
        ..OWNER
    };
    let make: Make = || reserving(PAYLOAD_UNITS - UNITS_NAMED + 1);
    let held = warm_objects();
    inline(|| {
        let volume = warm();
        let before = record_of(&volume.0);
        let (left, before, asked_on) = requested_stating(volume, None, at_open, (before, &held));
        let enrolled = crate::failover::takeover::tests::volume_now(&left.volume.0);
        let unstated =
            (enrolled.pairs.iter()).any(|pair| pair.host == c_host() && pair.limits.is_none());
        assert!(unstated, "premise: the standby's pair states no limits");
        assert_eq!(resumed(&left, &asked_on), Err(UNRESUMED));
        assert!(transferred(&left, before.attempts), "{:?}", left.record);
        drained(&left, before.checkpoint, &held);
        let refused = MetadataOutcome::Unloadable(LoadRefusal::Units);
        assert_eq!(
            refused_at_the_target(&left, (make, raised)),
            (refused, Some(LoadCause::Limit), true),
            "the target's first start and its fallback"
        );
        let record = record_of(&left.volume.0);
        assert_eq!(
            (record.checkpoint, record.cut, record.ancestry),
            (None, 0, Ancestry::default()),
            "the shard record behind the fallback"
        );
        let target = restarted(Identity::standby(), world(&left), (make, raised), &held);
        assert!(cold(&target, &held), "{target:?}");
    });
}

/// What the owner's views read from one point of its tenure on.
#[derive(Clone, Copy)]
enum Reads {
    /// The pair of this host states these limits.
    States(HostId, Option<StatedLimits>),
    /// The shard record names this standby.
    Standby(Option<HostId>),
    /// The volume record is unread, so the view is incomplete.
    Unread,
    /// The shard record names C as the owner of the next attempt, and B as its standby.
    Succeeded,
    /// The volume record is stamped for another shard, and C's pair in it states these limits.
    Foreign(StatedLimits),
}

/// How the tenure of [`said`] runs.
#[derive(Clone, Copy, PartialEq)]
enum Runs {
    /// `serve` steps it to a stop behind two views of the last change, under duties that take requests. A last change
    /// to [`Reads::Succeeded`] or [`Reads::Foreign`] ends it in the turn that adopts the first view.
    Served,
    /// As `Served`, under duties with neither of the options `roll` and `requests`, which hold no roll.
    Rollless,
    /// As `Served`, with a caller that steps each turn.
    Stepped,
    /// As `Served`, to a stop that reads set in the turn that adopts the first view of the last change.
    Stopped,
    /// As `Served`, to an exit that the duties return in that turn.
    Ended,
    /// As `Served`, to a withdrawal of the owner's authority in that turn, whose duties return no exit.
    Withdrawn,
}

/// The lines the owner's record holds behind a tenure of the warm volume in which no handoff is asked, and for each
/// of `reads` the tick of the turn that adopted the first view of it. Each of `reads` stands through two views ahead
/// of the next one. C is the named standby, B is enrolled beside it, and both pairs state the owner's own limits
/// where the tenure starts. The record is read ahead of each turn: a line on the standby that was not there by the end
/// of the turn whose tick it names comes back with the tick of the turn behind which it stood.
fn said(runs: Runs, reads: &[Reads]) -> (Vec<String>, Vec<u64>) {
    let volume = warm();
    attach_b(&volume.0);
    rewrite_volume(&volume.0, |record| {
        (record.pairs.iter_mut()).for_each(|pair| pair.limits = Some(stated(&storage(1))));
    });
    staged_over_on(
        volume,
        own_alone(),
        || storage(1),
        |mut stage| {
            let store = stage.store.clone();
            let answering = super::Answering {
                inner: store.clone(),
                answer: std::rc::Rc::default(),
            };
            let mut duties = step_duties_on(&stage, answering, None, STEP_US);
            if runs != Runs::Rollless {
                duties = duties.requesting(super::key(), super::super::roll_tests::deadline());
            }
            assert_eq!(duties.rolling.is_none(), runs == Runs::Rollless, "premise");
            let (submitted, adopted, until) = (Cell::new(0), Cell::new(0), Cell::new(0));
            let (ticks, last) = (RefCell::new(Vec::new()), Cell::new(0));
            let lines = RefCell::new(Vec::new());
            let take = |record: Vec<String>| {
                let (mut lines, at) = (lines.borrow_mut(), last.get());
                for mut line in record.into_iter().skip(lines.len()) {
                    if line.starts_with("standby") && !line.ends_with(&format!(" at {at}")) {
                        line += &format!(", behind the turn at {at}");
                    }
                    lines.push(line);
                }
            };
            let target = Target::of(&record_of(&store));
            let mut left = reads.iter();
            let script = |rounds: &Rounds<'_>, _: u64, stop: &AtomicBool| {
                take(rounds.lines());
                // The turn ahead adopts the view in flight, the first one of the last change.
                let lands = left.len() == 0 && submitted.get() + 1 == until.get();
                if runs == Runs::Stopped && lands {
                    stop.store(true, Ordering::Release);
                }
                if adopted.get() < until.get() {
                    return;
                }
                super::VOLUME_DOWN.set(false);
                match left.next() {
                    Some(Reads::States(host, limits)) => state(&store, *host, *limits),
                    Some(Reads::Standby(standby)) => designate(&store, *standby),
                    Some(Reads::Unread) => super::VOLUME_DOWN.set(true),
                    Some(Reads::Succeeded) => rewrite(&store, |record| ShardRecord {
                        owner: c_host(),
                        attempts: record.attempts + 1,
                        standby: Some(b_host()),
                        ..record
                    }),
                    Some(Reads::Foreign(limits)) => rewrite_volume(&store, |record| {
                        record.shard = Shard::new(shard().get() + 1);
                        let mut pairs = record.pairs.iter_mut();
                        let pair = pairs.find(|pair| pair.host == c_host());
                        pair.expect("premise: an enrolled host").limits = Some(*limits);
                    }),
                    None => stop.store(true, Ordering::Release),
                }
                until.set(submitted.get() + 2);
            };
            let turn = |owner: &mut TestOwner<'_>, now: u64| {
                let exit = duties.turn(owner, now);
                let viewed = duties.views - u64::from(duties.viewing.is_some());
                submitted.set(duties.views);
                last.set(now);
                if adopted.replace(viewed) < viewed && viewed + 1 == until.get() {
                    ticks.borrow_mut().push(now);
                }
                let lands = ticks.borrow().len() == reads.len();
                if runs == Runs::Withdrawn && lands {
                    assert_eq!(exit, None, "premise: duties that return no exit");
                    owner.authority_event(Event::Withdraw(Cause::Planned), now);
                }
                exit.or((runs == Runs::Ended && lands).then_some(Exit::Stopped))
            };
            let (served, record) = match runs {
                Runs::Stepped => stage.step_until(script, turn),
                _ => stage.serve_until(script, turn),
            };
            let end = match (runs, reads.last()) {
                (Runs::Withdrawn, _) => Exit::Rerun(Rerun::Planned),
                (_, Some(Reads::Succeeded)) => Exit::Deposed,
                (_, Some(Reads::Foreign(_))) => Exit::Retire(target),
                _ => Exit::Stopped,
            };
            assert_eq!(served.exit, end, "premise: the end");
            take(record.lines().map(str::to_owned).collect());
            let ticks = ticks.into_inner();
            assert_eq!(ticks.len(), reads.len(), "premise: a view of each change");
            assert_eq!(
                ticks.last() == Some(&last.get()),
                matches!(runs, Runs::Stopped | Runs::Ended) || end != Exit::Stopped,
                "premise: whether the tenure ends in the turn of its last change's first view"
            );
            (lines.into_inner(), ticks)
        },
    )
}

/// The payload units that a smaller standby states: fewer than the owner's [`PAYLOAD_UNITS`].
const FEWER_UNITS: u64 = 40;

/// The owner's limits with `units` payload units in place of its own.
fn of_units(units: u64) -> StatedLimits {
    StatedLimits {
        payload_units: units.try_into().expect("a count of units"),
        ..stated(&storage(1))
    }
}

/// The owner compares its enrolled standby's stated limits with its own in each complete view and writes one line in
/// the view in which the answer changes. Each row reads the whole of what the record says of a standby, and wants each
/// line with the tick of the turn that adopted the first view of the change it names.
#[test]
fn an_owner_whose_enrolled_standby_cannot_hold_its_set_says_so_while_both_live() {
    let (b, c) = (b_host(), c_host());
    let equal = of_units(PAYLOAD_UNITS);
    let fewer_slots = StatedLimits {
        slots: 63.try_into().expect("a count of slots"),
        ..of_units(FEWER_UNITS)
    };
    let states = |host, limits| Reads::States(host, Some(limits));
    let fewer = states(c, of_units(FEWER_UNITS));
    let lacks = |host: HostId, limit: &str| {
        let host = host.get();
        format!("standby-lacks g 3 a 10 host {host} limit {limit}")
    };
    let units = |host| lacks(host, "payload_units states 40 wants 65");
    let holds = |host: HostId| format!("standby-holds g 3 a 10 host {}", host.get());
    type Row<'r> = (&'r str, Runs, &'r [Reads], Vec<(usize, String)>);
    let rows: [Row<'_>; 21] = [
        (
            "fewer payload units, in two views",
            Runs::Served,
            &[fewer],
            vec![(0, units(c))],
        ),
        (
            "the owner's limits",
            Runs::Served,
            &[states(c, equal)],
            vec![],
        ),
        (
            "more payload units",
            Runs::Served,
            &[states(c, of_units(70))],
            vec![],
        ),
        (
            "no stated limits",
            Runs::Served,
            &[Reads::States(c, None)],
            vec![],
        ),
        (
            "no standby beside a pair of fewer units",
            Runs::Served,
            &[Reads::Standby(None), fewer],
            vec![],
        ),
        (
            "an incomplete view behind the line",
            Runs::Served,
            &[fewer, Reads::Unread, fewer],
            vec![(0, units(c))],
        ),
        (
            "a pair that states none behind the line",
            Runs::Served,
            &[fewer, Reads::States(c, None), fewer],
            vec![(0, units(c))],
        ),
        (
            "enough units behind the line, and fewer again",
            Runs::Served,
            &[fewer, states(c, equal), fewer],
            vec![(0, units(c)), (1, holds(c)), (2, units(c))],
        ),
        (
            "another limit ahead of the one that failed",
            Runs::Served,
            &[fewer, states(c, fewer_slots)],
            vec![(0, units(c)), (1, lacks(c, "slots states 63 wants 64"))],
        ),
        (
            "another count of fewer units",
            Runs::Served,
            &[fewer, states(c, of_units(41))],
            vec![
                (0, units(c)),
                (1, lacks(c, "payload_units states 41 wants 65")),
            ],
        ),
        (
            "another standby of fewer units in its place",
            Runs::Served,
            &[
                fewer,
                states(b, of_units(FEWER_UNITS)),
                Reads::Standby(Some(b)),
            ],
            vec![(0, units(c)), (2, units(b))],
        ),
        (
            "a standby of enough units in its place, and the first again",
            Runs::Served,
            &[fewer, Reads::Standby(Some(b)), Reads::Standby(Some(c))],
            vec![(0, units(c)), (2, units(c))],
        ),
        (
            "a standby of enough units in its place, and the first again with enough",
            Runs::Served,
            &[
                fewer,
                Reads::Standby(Some(b)),
                states(c, equal),
                Reads::Standby(Some(c)),
            ],
            vec![(0, units(c)), (3, holds(c))],
        ),
        (
            "fewer units beside an owner whose own pair states none",
            Runs::Served,
            &[Reads::States(owner_host(), None), fewer],
            vec![(1, units(c))],
        ),
        (
            "a successor's record that names a standby of fewer units",
            Runs::Served,
            &[states(b, of_units(FEWER_UNITS)), Reads::Succeeded],
            vec![],
        ),
        (
            "fewer units in a volume record stamped for another shard",
            Runs::Served,
            &[Reads::Foreign(of_units(FEWER_UNITS))],
            vec![],
        ),
        (
            "fewer units under duties that hold no roll",
            Runs::Rollless,
            &[fewer],
            vec![(0, units(c))],
        ),
        (
            "fewer units and enough again, to a caller that steps the turns",
            Runs::Stepped,
            &[fewer, states(c, equal)],
            vec![(0, units(c)), (1, holds(c))],
        ),
        (
            "fewer units in the turn that reads a stop",
            Runs::Stopped,
            &[fewer],
            vec![(0, units(c))],
        ),
        (
            "fewer units in the turn whose duties return an exit",
            Runs::Ended,
            &[fewer],
            vec![(0, units(c))],
        ),
        (
            "fewer units in the turn in which the owner's authority withdraws",
            Runs::Withdrawn,
            &[fewer],
            vec![(0, units(c))],
        ),
    ];
    let failed = inline(|| {
        let judged = rows.iter().filter_map(|(row, runs, reads, wanted)| {
            let (lines, ticks) = said(*runs, reads);
            let told: Vec<&String> = (lines.iter())
                .filter(|line| line.starts_with("standby"))
                .collect();
            let wanted: Vec<String> = (wanted.iter())
                .map(|(read, line)| format!("{line} at {}", ticks[*read]))
                .collect();
            (told != wanted.iter().collect::<Vec<_>>())
                .then(|| format!("{row}: wants {wanted:?}, the record holds {lines:?}"))
        });
        judged.collect::<Vec<_>>()
    });
    assert!(failed.is_empty(), "{failed:#?}");
}

/// One past the last payload unit that the checkpoint of `record` names.
fn reach(volume: &Volume, record: &ShardRecord) -> u64 {
    let named = (record.checkpoint).expect("premise: the record names a checkpoint");
    let entries = checkpoint_entries(&storage(1), &volume.1, (shard(), named));
    let ends = entries.iter().flat_map(|entry| {
        (entry.extents.iter()).map(|&extent| {
            let extent = ExtentLocator::from_bits(extent);
            extent.start_unit() + u64::from(extent.len_units())
        })
    });
    ends.max()
        .expect("premise: a checkpoint of one extent or more")
}

fn smaller() -> Storage<TestPlatform> {
    storage_sized(FEWER_UNITS as usize, |_| {})
}

/// The owner of `volume`, which holds `held`, serves it, publishes a checkpoint and ends with no handoff. C, whose pair
/// then states the limits of the storage of `target`, takes the shard over and starts over that storage. Returns where
/// the owner's checkpoint ends, what C's first start came to, and the tenure that C serves from the start behind it.
fn taken_over(
    (volume, held): (Volume, &Held),
    target: (Make, Limits),
) -> (u64, Result<u64, Refused>, Next) {
    let placement = placement_tenure((volume, held.clone()), &[]);
    assert_eq!(
        (&placement.exit, placement.ran),
        (&Exit::Stopped, OWNER),
        "premise: the owner's tenure"
    );
    let reach = reach(&placement.volume, &placement.record);
    let registry = crate::host::recover_tests::own_holds();
    let (store, media) = &placement.volume;
    state(store, c_host(), Some(stated(&(target.0)())));
    take_over(&registry, media, store);
    let world = (placement.volume, registry);
    let first = first_start(&world, target);
    (
        reach,
        first,
        restarted(Identity::standby(), world, target, held),
    )
}

/// A takeover compares no limits, so a standby of fewer payload units than the owner takes the shard. Where the
/// owner's checkpoint names a unit past the end of its storage, its load is refused, the fallback drops the checkpoint
/// and it serves an empty cache. Where the checkpoint ends below, its first start installs every object and the start
/// behind it serves them, as those of a standby of the owner's units do over the fuller volume.
#[test]
fn a_takeover_by_a_standby_of_fewer_payload_units_starts_cold_where_the_checkpoint_passes_its_end()
{
    let fewer = Limits {
        payload_units: FEWER_UNITS,
        ..OWNER
    };
    let past: Held = (1..=48).map(|n| (n, replaced(n))).collect();
    let below = warm_objects();
    let dropped = (
        MetadataOutcome::Unloadable(LoadRefusal::Bounds),
        Some(LoadCause::Limit),
        true,
    );
    type Arm<'h> = (
        &'h str,
        (fn() -> Volume, &'h Held),
        (Make, Limits),
        (u64, Result<u64, Refused>),
    );
    let arms: [Arm<'_>; 3] = [
        (
            "filled past unit 40, a standby of 40 units",
            (warm_volume_wide, &past),
            (smaller, fewer),
            (49, Err(dropped)),
        ),
        (
            "filled past unit 40, a standby of 65 units",
            (warm_volume_wide, &past),
            (|| storage(1), OWNER),
            (49, Ok(48)),
        ),
        (
            "filled below unit 40, a standby of 40 units",
            (warm, &below),
            (smaller, fewer),
            (4, Ok(4)),
        ),
    ];
    inline(|| {
        for (arm, (volume, held), target, wanted) in arms {
            let (reach, first, next) = taken_over((volume(), held), target);
            let served = match first {
                Err(_) => cold(&next, held),
                Ok(_) => holds(&next, held),
            };
            println!(
                "{arm}: the checkpoint ends at unit {reach}, the first start gives {first:?}, and C serves {} of {} \
                 objects",
                next.installed,
                held.len()
            );
            assert_eq!((reach, first), wanted, "{arm}");
            assert!(served, "{arm}: {next:?}");
        }
    });
}
