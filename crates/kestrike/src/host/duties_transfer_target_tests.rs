//! How a planned handoff ends at a target whose limits differ from the owner's, over the host pair of the planned
//! transfer's driver tests: the owner's tenure of the warm volume on the 64-slot storage receives a sealed transfer
//! request and transfers the shard, and the named standby then restarts over a storage of its own limits.
//!
//! Each case pins the end its run shows; neither shows that a successor of equal limits recovers the membership. In
//! the first the target's pool has one slot fewer than the owner's and the owner holds a member in its last slot, so
//! the pair breaks ONE-SLOT-COUNT of `storage::recovery::suffix`, the deployment's obligation that no code enforces.
//! In the second the slot counts are equal and the target's reserve leaves fewer payload units than the rows of the
//! owner's checkpoint name, a difference no stated obligation covers. Each case's control is an arm of its test: the
//! same history with the difference taken back, which the case's judge fails by a constant text.
//!
//! Every tenure runs on the calling thread with the recovery helpers inline, over the simulated device, the store
//! double and a scripted reservation table that the owner's pair holds alone.

use std::cell::{Cell, RefCell};

use super::super::Open;
use super::super::capture::nanos;
use super::super::capture_tests::{GetRun, policy_every, published};
use super::super::step_tests::{Held, STEP_US, fill, judged, step_duties_on, warm_objects};
use super::super::tests::Filling;
use super::{
    Answer, Deliver, Request, Requested, Volume, at_open, own_alone, record_of, requested,
    transfer_request, warm,
};
use crate::failover::planned::ExitKind;
use crate::failover::records::{Ancestry, ShardRecord};
use crate::failover::report::{ExitStatus, FellBack, RecoveryStatus};
use crate::failover::retire::Target;
use crate::host::fallback::reach_tests::Host;
use crate::host::fallback::{Fallback, Verdict, fall_back};
use crate::host::recover_tests::{Identity, restarted_as, tenure};
use crate::host::serve::Custody;
use crate::host::serve::loop_tests::{staged_by, staged_over_on};
use crate::host::serve::tests::{content, inline};
use crate::host::{Exit, HostGate};
use crate::net::Outcome as Fetched;
use crate::storage::owner_fixture::{residents, set_clock};
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{
    checkpoint_entries, object_key, placed, storage, storage_changed, storage_of,
};
use crate::storage::{
    AllocationId, ExtentLocator, LoadCause, LoadRefusal, MetadataOutcome, Readiness, Storage,
    WorkBudget,
};

/// The storage a target restarts over.
type Make = fn() -> Storage<TestPlatform>;

/// The answer to one GET: the object's number, how the GET ended and the bytes it surfaced.
type Get = (u8, Fetched, Vec<u8>);

/// The last placement window of the owner's pool of 64 slots runs from this slot to [`LAST_SLOT`].
const FIRST_SLOT: usize = 60;

/// The last slot of the owner's pool of 64, which a pool of 63 slots does not hold.
const LAST_SLOT: usize = 63;

/// The commits the store holds for the test shard's record.
fn commits(store: &Shared) -> usize {
    store.0.borrow().commit_count(&Key::Shard(shard()))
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
    /// The record the store holds after the tenure.
    record: ShardRecord,
    exit: Exit,
    /// The first FILL whose publish the storage refused; `None` for a tenure that placed every key.
    refused: Option<String>,
    /// The objects the owner holds at the tenure's end: the warm volume's and the placed keys'.
    held: Held,
    /// The placed keys in fill order, and the slot a lookup found each in once the last fill published.
    keys: Vec<u8>,
    slots: Vec<Option<usize>>,
    /// The answers to one GET of each held key, in key order, sent once the last fill published.
    served: Vec<Get>,
}

/// The placement tenure: the owner's tenure of the warm volume on the 64-slot storage, whose duties publish on their
/// own. Behind its first Publish it fills `keys` in order, each once the fill before it published, and reads the
/// slot of each by a lookup. It then answers one GET of each object it holds and stops once the record certifies its
/// suffix to the log's durable end with the log idle, so the next tenure's load restores every placed key. A tenure
/// that never gets there ends by the stage's round bound.
fn placement(keys: &[u8]) -> Placement {
    let mut held = warm_objects();
    held.extend(keys.iter().map(|&n| (n, content(n, n))));
    let asked: Vec<u8> = held.keys().copied().collect();
    staged_over_on(
        warm(),
        own_alone(),
        || storage(1),
        |mut stage| {
            let policy = Some(policy_every(1_000_000));
            let mut duties = step_duties_on(&stage, stage.store.clone(), policy, STEP_US);
            let (storage, store) = (stage.storage, stage.store.clone());
            let session = (stage.owner.as_ref().expect("a live owner")).tenure().get();
            let mut reader = storage.register().expect("a registration");
            let mut filling: Filling<'_> = None;
            let (mut placed, mut slots) = (0, Vec::new());
            let refused = RefCell::new(None::<String>);
            let (filled, settled) = (Cell::new(false), Cell::new(false));
            let mut gets = GetRun::new(&asked);
            let (served, _) = stage.serve_until(
                |rounds, _, stop| {
                    let answered = filled.get() && gets.turn(rounds);
                    if (answered && settled.get()) || refused.borrow().is_some() {
                        stop.store(true, std::sync::atomic::Ordering::Release);
                    }
                },
                |owner, now| {
                    set_clock(storage, &[Some(nanos(now))]);
                    // The fixture's owner runs no fill service, so the tenure returns departed fill records itself.
                    for shard in 0..2 {
                        let mut budget = WorkBudget::new(1 << 12);
                        let _ =
                            storage.service_fills(crate::index::ShardIndex(shard), 2, &mut budget);
                    }
                    let exit = duties.turn(owner, now);
                    let open = duties.open() == Open::Opened && published(&duties) > 0;
                    if open && placed < keys.len() {
                        let n = keys[placed];
                        match fill(owner, storage, &mut filling, (n, &content(n, n))) {
                            None => {}
                            Some(Ok(())) => placed += 1,
                            Some(Err(refusal)) => {
                                let refusal = format!("object {n}: the FILL refused {refusal:?}");
                                refused.borrow_mut().get_or_insert(refusal);
                            }
                        }
                    }
                    if placed == keys.len() && !filled.get() {
                        filled.set(true);
                        let slot = |&n: &u8| {
                            let mut budget = WorkBudget::new(1 << 16);
                            let found = reader.lookup(&object_key(n), 4, &mut budget);
                            found.ok().map(|lease| lease.id().slot_index())
                        };
                        slots = keys.iter().map(slot).collect();
                    }
                    let position =
                        storage.with_suffix(|log| (log.idle(), log.head(), log.durable()));
                    let record = record_of(&store);
                    let own = (record.ancestry.as_slice().iter())
                        .find(|suffix| suffix.session == session);
                    settled.set(match (position, own) {
                        (Ok((true, head, durable)), Some(own)) => {
                            head == durable && own.certified == durable
                        }
                        _ => false,
                    });
                    exit
                },
            );
            Placement {
                volume: (stage.store.clone(), stage.media.clone()),
                record: record_of(&stage.store),
                exit: served.exit,
                refused: refused.into_inner(),
                held,
                keys: keys.to_vec(),
                slots,
                served: gets.done,
            }
        },
    )
}

/// What the target's first bring-up over the record the transfer left did with the owner's set.
#[derive(Debug, PartialEq, Eq)]
enum Load {
    /// The warm load installed this many entries and the bring-up reached `Live`.
    Installed(u64),
    /// The bring-up ended short of `Live` with its owner in custody.
    Refused {
        outcome: MetadataOutcome,
        /// The cause the recovery report records for the refusal.
        cause: Option<LoadCause>,
        /// The owner's open reason as it prints.
        reason: String,
        /// Whether the bring-up ended held at the tenure of the restart's read.
        ended_held: bool,
        /// The verdict the bring-up stored for the fallback.
        verdict: Option<Verdict>,
    },
}

/// What the cold fallback did over a refused bring-up.
#[derive(Debug)]
struct Fallen {
    fallen: Fallback,
    /// The commits the shard key gained across the call.
    commits: usize,
    /// The refusal and the cause the recovery status holds behind the call.
    status: Option<FellBack>,
}

/// What the target's next incarnation read and served.
#[derive(Debug)]
struct Next {
    live: (Readiness, MetadataOutcome),
    /// The entries its load installed and the residents its pool held, before any GET.
    installed: u64,
    residents: usize,
    /// The answers to one GET of each key the owner held, in key order, as far as the tenure got.
    served: Vec<Get>,
}

/// What the target of a planned handoff did, with its readings as plain values.
#[derive(Debug)]
struct AtTarget {
    load: Load,
    /// `None` for a load that installed, which leaves the fallback nothing to act on.
    fallen: Option<Fallen>,
    /// The record the store holds behind the first bring-up and its fallback.
    record: ShardRecord,
    /// `None` behind a refused load whose record keeps its checkpoint: the next incarnation would meet the same
    /// refusal.
    next: Option<Next>,
}

/// The target's half of a handoff: the named standby's restart over the volume and the reservation table `left`
/// holds, on the storage `make` builds. Its first bring-up runs through the restart fixture of the fallback's reach
/// tests, which returns the bring-up's own result: a load that installed is read, and a bring-up that ended short
/// of `Live` is read and handed to [`fall_back`] once, with a recovery status that held no attempt. The target's next
/// incarnation runs behind a load that installed or a record that names no checkpoint, on a storage `make` builds
/// again, as a restarted process holds nothing of the one before it, and is sent one GET of each of `keys`.
fn at_target(left: &Requested, make: Make, keys: &[u8]) -> AtTarget {
    let identity = Identity::standby();
    let (store, media) = &left.volume;
    let first = make();
    let host = Host::over((store, &left.registry, media), &first).restarting_as(identity);
    let (load, fallen) = host.run(|brought, read, _| {
        let unbrought = match brought {
            Ok(owner) => {
                let installed = owner.recovery_report().warm.installed;
                return (Load::Installed(installed), None);
            }
            Err(unbrought) => unbrought,
        };
        let hold = Exit::Held {
            recovery: Target::of(read.value()),
        };
        let (ended_held, verdict) = (unbrought.exit == hold, unbrought.verdict());
        let Custody::Owner(owner) = &unbrought.custody else {
            panic!("the bring-up returns its owner");
        };
        let load = Load::Refused {
            outcome: owner.volume_metadata_outcome(),
            cause: owner.recovery_report().warm.cause,
            reason: owner.open_reason().to_string(),
            ended_held,
            verdict,
        };
        let at = commits(store);
        let mut status = RecoveryStatus::NO_ATTEMPT;
        let gate = HostGate::qualified();
        let fallen = fall_back(&gate, unbrought, &mut client(store), &mut status);
        let fallen = Fallen {
            fallen,
            commits: commits(store) - at,
            status: status.fallen_back(),
        };
        (load, Some(fallen))
    });
    let record = record_of(store);
    let restarts = matches!(load, Load::Installed(_)) || record.checkpoint.is_none();
    let next = restarts.then(|| {
        let recovered = store.clone();
        staged_by(
            (left.registry.clone(), identity.pair, false),
            left.volume.clone(),
            (make, 0),
            move |disk, arena, fencing_clock, serving| {
                let device = (disk, arena, fencing_clock);
                tenure(restarted_as(identity, &recovered, device, serving))
            },
            |mut stage| {
                let owner = stage.owner.as_ref().expect("a live owner");
                let live = (owner.readiness(), owner.volume_metadata_outcome());
                let installed = owner.recovery_report().warm.installed;
                let residents = residents(stage.storage);
                let mut gets = GetRun::new(keys);
                stage.serve(
                    |rounds, _, stop| {
                        if gets.turn(rounds) {
                            stop.store(true, std::sync::atomic::Ordering::Release);
                        }
                    },
                    |_, _| {},
                );
                Next {
                    live,
                    installed,
                    residents,
                    served: gets.done,
                }
            },
        )
    });
    AtTarget {
        load,
        fallen,
        record,
        next,
    }
}

/// Whether the fallback cleared the shard record over the target's refused load: it returned a drop, the shard key
/// gained one commit, the record holds no checkpoint, cut 0 and an empty ancestry, and the recovery status reports
/// the load's own refusal with the cause `Limit` as what it fell back on.
fn cleared(target: &AtTarget) -> bool {
    let Load::Refused {
        outcome: MetadataOutcome::Unloadable(refusal),
        ..
    } = &target.load
    else {
        return false;
    };
    let (refusal, cause) = (*refusal, LoadCause::Limit);
    let record = &target.record;
    let unnamed =
        (record.checkpoint, record.cut, record.ancestry) == (None, 0, Ancestry::default());
    (target.fallen.as_ref()).is_some_and(|fell| {
        matches!(fell.fallen, Fallback::Dropped(_))
            && fell.commits == 1
            && fell.status == Some(FellBack { refusal, cause })
    }) && unnamed
}

/// Whether the target's next incarnation opened cold and served nothing of the owner's set: it is live and open with
/// nothing installed and no resident, and the GET of each of `keys` answered missing with no byte.
fn cold(target: &AtTarget, keys: &[u8]) -> bool {
    (target.next.as_ref()).is_some_and(|next| {
        next.live == (Readiness::Live, MetadataOutcome::Open)
            && (next.installed, next.residents) == (0, 0)
            && answers(&next.served, keys.iter().copied(), &Held::new())
    })
}

/// Whether the target loaded and served exactly `held`: its load installed one entry for each object, and its next
/// incarnation answered the GET of each with the object's exact bytes.
fn loaded(target: &AtTarget, held: &Held) -> bool {
    target.load == Load::Installed(held.len() as u64)
        && (target.next.as_ref())
            .is_some_and(|next| answers(&next.served, held.keys().copied(), held))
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

/// The slot, the key and the units of each row of the checkpoint the record names behind the owner's requested
/// tenure, read from the media under the owner's geometry, ascending by slot.
fn rows(left: &Requested) -> Vec<(usize, [u8; 32], u64)> {
    let named = (left.record.checkpoint).expect("the record names a checkpoint");
    let entries = checkpoint_entries(&storage(1), &left.volume.1, (shard(), named));
    let row = |entry: &crate::storage::CaptureEntry| {
        let slot = AllocationId::of_record_tag(entry.allocation).slot_index();
        let units = |bits: &u64| u64::from(ExtentLocator::from_bits(*bits).len_units());
        (slot, entry.key, entry.extents.iter().map(units).sum())
    };
    let mut rows: Vec<_> = entries.iter().map(row).collect();
    rows.sort_unstable();
    rows
}

/// One history of the fewer-slots case.
struct Handed {
    placed: Placement,
    left: Requested,
    target: AtTarget,
}

/// One history of the fewer-slots case: the placement tenure fills `count` keys of the last window, the owner's next
/// tenure receives the transfer request and transfers, and the standby restarts over a pool of 63 slots and index
/// shards of 32 and 31 keys, since 64 visible keys over 63 slots fail the geometry's validation.
fn handed_to_fewer_slots(count: usize) -> Handed {
    inline(|| {
        let placed = placement(&last_window_keys(count));
        let deadline = super::super::roll_tests::deadline();
        let volume = placed.volume.clone();
        let request: (Volume, Request, Deliver) = (volume, transfer_request, at_open);
        let left = requested(request, Answer::Commit, deadline, |_| {});
        let asked: Vec<u8> = placed.held.keys().copied().collect();
        let target = at_target(&left, || storage_of(LAST_SLOT, [32, 31]), &asked);
        Handed {
            placed,
            left,
            target,
        }
    })
}

/// Asserts the premise of one history of the fewer-slots case, whose fill order puts the last placed key in slot
/// `last`: the placement tenure stopped with no fill refused, a lookup found the placed keys in the slots from the
/// last window's first up to `last`, in fill order, and the GET of each held key completed with its exact bytes
/// before the request; the requested tenure's drain published a checkpoint that holds one row for each held key,
/// and its row of the highest slot is the last placed key's in slot `last`.
fn assert_premise(handed: &Handed, last: usize) {
    let Handed { placed, left, .. } = handed;
    let ended = (&placed.exit, &placed.refused);
    assert_eq!(ended, (&Exit::Stopped, &None), "the placement tenure");
    let wanted: Vec<Option<usize>> = (FIRST_SLOT..=last).map(Some).collect();
    assert_eq!(placed.slots, wanted, "the slots of the placed keys");
    assert!(
        answers(&placed.served, placed.held.keys().copied(), &placed.held),
        "the placement tenure served {:?}",
        placed.served
    );
    assert_ne!(
        left.record.checkpoint, placed.record.checkpoint,
        "the requested tenure's drain published a checkpoint"
    );
    let rows = rows(left);
    let mut keys: Vec<[u8; 32]> = rows.iter().map(|(_, key, _)| *key).collect();
    keys.sort_unstable();
    let mut held: Vec<[u8; 32]> = placed.held.keys().map(|&n| object_key(n)).collect();
    held.sort_unstable();
    assert_eq!(keys, held, "the keys of the drain's checkpoint");
    let placed_last = *placed.keys.last().expect("a placed key");
    let top = rows.last().map(|(slot, key, _)| (*slot, *key));
    assert_eq!(top, Some((last, object_key(placed_last))), "{rows:?}");
}

/// The four readings of the fewer-slots case over one history, in order: the cut rule passed and the transfer
/// landed; the target's load was refused `Slot` with the cause `Limit`, its bring-up ended held and stored a verdict
/// of drop; the fallback cleared the shard record and the status reports what it fell back on; the target's next
/// incarnation opened cold and answered missing for every key the owner held. `Err` holds the first that fails.
fn readings(handed: &Handed) -> Result<(), &'static str> {
    let Handed {
        placed,
        left,
        target,
    } = handed;
    if !transferred(left, placed.record.attempts) {
        return Err("the owner's exit did not pass the cut rule and transfer the shard");
    }
    let refused = Load::Refused {
        outcome: MetadataOutcome::Unloadable(LoadRefusal::Slot),
        cause: Some(LoadCause::Limit),
        reason: "LoadRefusal::Slot cause=Limit".to_owned(),
        ended_held: true,
        verdict: Some(Verdict::Drop),
    };
    if target.load != refused {
        return Err("the target's load was not refused Slot with the cause Limit");
    }
    if !cleared(target) {
        return Err("the fallback did not clear the shard record's checkpoint");
    }
    let asked: Vec<u8> = placed.held.keys().copied().collect();
    if !cold(target, &asked) {
        return Err("the target's next incarnation did not open cold with every key missing");
    }
    Ok(())
}

/// A planned handoff from an owner of 64 pool slots with a member in its last slot to a standby of 63 slots, a pair
/// outside ONE-SLOT-COUNT, as it ends today. The owner's placement tenure fills four keys of the last window, so the
/// fourth takes slot 63, and its next tenure accepts the transfer request: the cut rule reads no limit of the
/// target, so its six conditions pass and the transfer lands. The target's warm load refuses the checkpoint row of
/// slot 63 with the cause `Limit`, the cold fallback drops on that cause and clears the shard record's checkpoint,
/// and the target's next incarnation opens cold: every object the owner held at the withdrawal answers missing,
/// dropped with the recorded cause `Limit`.
///
/// The control arm runs the same history with three placed keys, so slot 63 stays free: the same target loads the
/// seven objects and serves each with its exact bytes, and the judge fails by its second reading.
#[test]
fn a_handoff_to_a_target_of_one_pool_slot_fewer_clears_the_record_and_leaves_the_target_cold() {
    let handed = handed_to_fewer_slots(4);
    assert_premise(&handed, LAST_SLOT);
    assert_eq!(readings(&handed), Ok(()), "{:?}", handed.target);
    let control = handed_to_fewer_slots(3);
    assert_premise(&control, LAST_SLOT - 1);
    assert_eq!(
        readings(&control),
        Err("the target's load was not refused Slot with the cause Limit"),
        "{:?}",
        control.target
    );
    assert!(
        loaded(&control.target, &control.placed.held),
        "{:?}",
        control.target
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

/// How the bring-up of a handoff's target ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// The load installed every object the owner held and the target's next incarnation served each with its exact
    /// bytes.
    Loaded,
    /// The load was refused with the cause `Limit`, the bring-up stored a verdict of drop, the fallback cleared the
    /// shard record, and the target's next incarnation opened cold with every key missing.
    Cleared,
    /// The load was refused otherwise and the record keeps its checkpoint.
    Held,
}

/// The end of `target`'s bring-up over the objects `held` that the owner held. A bring-up that fits none of the
/// three ends panics with its readings.
fn end(target: &AtTarget, held: &Held) -> End {
    let asked: Vec<u8> = held.keys().copied().collect();
    let dropped = matches!(
        target.load,
        Load::Refused {
            cause: Some(LoadCause::Limit),
            verdict: Some(Verdict::Drop),
            ..
        }
    );
    let refused = matches!(target.load, Load::Refused { .. });
    if loaded(target, held) {
        End::Loaded
    } else if dropped && cleared(target) && cold(target, &asked) {
        End::Cleared
    } else if refused && target.record.checkpoint.is_some() {
        End::Held
    } else {
        panic!("the target's bring-up fits none of the three ends: {target:?}")
    }
}

/// The end of one history of the larger-reserve case: the owner's tenure of the warm volume receives the transfer
/// request and transfers, and the standby restarts over the storage `make` builds, the owner's but for its reserve.
/// The history's premise is asserted on the way: the transfer landed, and the rows of the checkpoint its drain
/// published name [`UNITS_NAMED`] units.
fn handed_to_a_reserve(make: Make) -> End {
    inline(|| {
        let attempts = record_of(&warm().0).attempts;
        let deadline = super::super::roll_tests::deadline();
        let request: (Volume, Request, Deliver) = (warm(), transfer_request, at_open);
        let left = requested(request, Answer::Commit, deadline, |_| {});
        assert!(transferred(&left, attempts), "premise: the transfer landed");
        let units: u64 = rows(&left).iter().map(|(.., units)| units).sum();
        assert_eq!(units, UNITS_NAMED, "premise: the units the rows name");
        let held = warm_objects();
        let asked: Vec<u8> = held.keys().copied().collect();
        end(&at_target(&left, make, &asked), &held)
    })
}

/// The larger-reserve case's judge of an end against the end its run pinned, cleared.
fn pinned(end: End) -> Result<(), &'static str> {
    match end {
        End::Cleared => Ok(()),
        End::Loaded => Err("the target loaded the owner's set where the pinned end is cleared"),
        End::Held => Err("the target held its refused load where the pinned end is cleared"),
    }
}

/// A planned handoff to a standby of the owner's slot count whose reserve leaves fewer payload units than the rows
/// of the owner's checkpoint name, a difference of limits that no stated obligation covers, as it ends today:
/// cleared. The owner's four objects name four of the 65 payload units, which fit under the owner's reserve of one
/// unit and not under the target's of 62. The target's load is refused with the cause `Limit`, the cold fallback
/// drops on that cause and clears the shard record's checkpoint, and the target's next incarnation opens cold with
/// every object the owner held answering missing.
///
/// The control arm sets the target's reserve at the boundary, 61 units, where the capacity equals the units the
/// rows name: the target loads the four objects and serves each with its exact bytes, and the judge fails by the
/// text of the pinned end.
#[test]
fn a_handoff_to_a_target_of_equal_slots_and_a_larger_reserve_clears_the_record_and_leaves_the_target_cold()
 {
    let past = handed_to_a_reserve(|| reserving(PAYLOAD_UNITS - UNITS_NAMED + 1));
    assert_eq!(pinned(past), Ok(()));
    let boundary = handed_to_a_reserve(|| reserving(PAYLOAD_UNITS - UNITS_NAMED));
    assert_eq!(
        pinned(boundary),
        Err("the target loaded the owner's set where the pinned end is cleared")
    );
}
