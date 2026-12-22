//! How a planned handoff ends at a target whose limits differ from the owner's, over the host pair of the planned
//! transfer's driver tests: the owner's tenure of the warm volume on the 64-slot storage receives a sealed transfer
//! request and transfers the shard, and the named standby then restarts over a storage of its own limits.
//!
//! Each case pins one end; neither shows that a successor of equal limits recovers the membership. In the first the
//! target's pool has one slot fewer than the owner's and the owner holds a member in its last slot, so the pair
//! breaks ONE-SLOT-COUNT of `storage::recovery::suffix`, an obligation of the deployment that no code enforces. In
//! the second both pools hold 64 slots, within the entry cap of 82 that the fixture's layout gives the volume, so
//! ONE-SLOT-COUNT holds for the pair, and the target's reserve leaves fewer payload units than the rows of the
//! owner's checkpoint name: a target of equal payload area and reserve is a second assumption of the handoff, which
//! no row of `docs/storage-assumptions.md` states and to which no code holds the transfer. Each case's control is an
//! arm of its test with the refusing condition taken back and the target still unequal to the owner: the target of
//! 63 slots behind three placed keys, so the owner's last slot stays free, and a target whose reserve of 61 units
//! admits the four units the rows name. The case's judge fails its control by a constant text.
//!
//! One thread drives the tenures of a history in order, with the store lane and the recovery helpers inline; a warm
//! load joins the scoped workers of its shares that hold work before it goes on. The tenures run over the simulated
//! device, the store double and a scripted reservation table that the owner's pair holds alone. Each owner tenure
//! starts on a table built anew, and the standby's two restarts read the table the requested tenure left.

use std::cell::Cell;

use super::super::Open;
use super::super::capture_tests::{GetRun, policy_every, published};
use super::super::step_tests::{
    Held, STEP_US, fill, judged, settled_end, step_duties_on, tick_fills, warm_objects,
};
use super::super::tests::Filling;
use super::{
    Answer, Requested, Volume, at_open, own_alone, record_of, requested, transfer_request, warm,
};
use crate::failover::planned::ExitKind;
use crate::failover::records::{Ancestry, NamedCheckpoint, ShardRecord};
use crate::failover::report::{ExitStatus, FellBack, RecoveryStatus};
use crate::failover::retire::Target;
use crate::host::fallback::reach_tests::Host;
use crate::host::fallback::tests::{commits, owner};
use crate::host::fallback::{Fallback, Verdict, fall_back};
use crate::host::recover_tests::Identity;
use crate::host::serve::loop_tests::{staged_over_on, staged_restart_as_on};
use crate::host::serve::tests::{content, inline};
use crate::host::{Exit, HostGate};
use crate::net::Outcome as Fetched;
use crate::storage::owner_fixture::residents;
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{
    checkpoint_entries, object_key, placed, storage, storage_changed, storage_of,
};
use crate::storage::{
    CaptureEntry, ExtentLocator, LoadCause, LoadRefusal, MetadataOutcome, Quiesced, Readiness,
    Storage, WorkBudget,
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

#[unit_fixture]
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

#[unit_fixture]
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
    /// The turns on which the storage refused a fill's begin or its reservation, each of which the tenure tried
    /// again on its next turn.
    unbegun: u32,
    /// The answers to one GET of each held key, in key order, sent once the last fill published.
    served: Vec<Get>,
}

#[unit_fixture]
/// The placement tenure: the owner's tenure of the warm volume on the 64-slot storage, whose duties publish on their
/// own. Behind its first Publish it fills `keys` in order, each once the fill before it published, and reads the
/// slot of each by a lookup. It then answers one GET of each object it holds and stops once the record certifies its
/// suffix to the log's durable end with the log idle, so the next tenure's load restores every placed key.
///
/// A FILL whose publish the storage refuses ends the tenure on that turn. The tenure's exit is then a fault that
/// names the object and the refusal, unless an exit of the same turn takes precedence: the exit `serve` reads from
/// the owner's own state, and behind it the exit the duties returned. A fill whose begin or reservation the storage
/// refuses is tried again on the next turn and counted. A tenure that neither settles nor is refused runs into the
/// stage's round bound, whose panic `serve` contains: the tenure ends with a rerun for a turn that unwound, the
/// function returns its readings, and the case fails at a premise of [`assert_placed`], which holds the tenure's
/// end to a stop.
fn placement_tenure(keys: &[u8]) -> Placement {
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

impl Load {
    /// The load of a bring-up that refused the owner's checkpoint `refusal` with the cause `Limit`, printed that
    /// refusal and cause as its open reason, ended held and stored a verdict of drop.
    fn refused_on(refusal: LoadRefusal) -> Self {
        Self::Refused {
            outcome: MetadataOutcome::Unloadable(refusal),
            cause: Some(LoadCause::Limit),
            reason: format!("LoadRefusal::{refusal:?} cause=Limit"),
            ended_held: true,
            verdict: Some(Verdict::Drop),
        }
    }
}

/// What the cold fallback did over a refused bring-up.
#[derive(Debug)]
struct Fallen {
    returned: Fallback,
    /// The commits the shard key gained across the call.
    commits: usize,
    /// The refusal and the cause the recovery status holds behind the call.
    status: Option<FellBack>,
    /// What [`RecoveryStatus::fallen_back_behind`] returns for the tenure of the restart's read, at which a held
    /// bring-up holds, and for the tenure of the target's next incarnation; `None` where no next incarnation ran.
    behind: Option<(Option<FellBack>, Option<FellBack>)>,
}

/// What the target's next incarnation read and served.
#[derive(Debug)]
struct Next {
    /// The tenure its restart activated.
    tenure: Target,
    live: (Readiness, MetadataOutcome),
    /// The entries its load installed and the residents its pool held, before any GET.
    installed: u64,
    residents: usize,
    /// The answers to one GET of each key the owner held, in key order, as far as the tenure got.
    served: Vec<Get>,
    /// How the tenure ended behind its GETs, and the proof of its shutdown; `None` where the teardown kept the owner.
    ended: (Exit, Option<Quiesced>),
}

/// What the target of a planned handoff did, with its readings as plain values.
#[derive(Debug)]
struct AtTarget {
    /// The checkpoint the transfer left in the record, which the target's restart read.
    named: NamedCheckpoint,
    load: Load,
    /// `None` for a load that installed, which leaves the fallback nothing to act on.
    fallen: Option<Fallen>,
    /// The record the store holds behind the first bring-up and its fallback.
    record: ShardRecord,
    /// `None` behind a refused load whose record still names a checkpoint, a cut or a suffix: the judge's clear
    /// does not hold there, and a restart over a record that names a checkpoint would meet the same refusal.
    next: Option<Next>,
}

/// Whether `record` names no checkpoint, cut 0 and an empty ancestry, as a clear leaves it.
fn unnamed(record: &ShardRecord) -> bool {
    (record.checkpoint, record.cut, record.ancestry) == (None, 0, Ancestry::default())
}

#[unit_fixture]
/// The target's half of a handoff: the named standby's restart over the volume and the reservation table `left`
/// holds, on the storage `make` builds. Its first bring-up runs through the restart fixture of the fallback's reach
/// tests, which returns the bring-up's own result: a load that installed is read, and a bring-up that ended short
/// of `Live` is read and handed to [`fall_back`] once, with a recovery status that held no attempt. The target's next
/// incarnation runs behind a load that installed or a record a clear left [`unnamed`], on a storage `make` builds
/// again, as a restarted process holds nothing of the one before it, and is sent one GET of each key of `held`; how
/// it ended behind the GETs is read with the proof of its shutdown. A next incarnation that ends short of `Live`
/// fails the case by the stage's own panic, ahead of any judge.
///
/// Three premises are asserted on the way: the storage of the first bring-up has the limits `wanted`, read from its
/// live pool before the restart runs over it; the record the transfer left names a checkpoint, and the restart's own
/// read holds that checkpoint with the cut and the ancestry of that record; and the storage built again has the
/// limits of the first.
fn at_target(left: &Requested, (make, wanted): (Make, Limits), held: &Held) -> AtTarget {
    let identity = Identity::standby();
    let (store, media) = &left.volume;
    let first = make();
    assert_eq!(limits(&first), wanted, "premise: the target's limits");
    let named = (left.record.checkpoint).expect("premise: the record names a checkpoint");
    let mut status = RecoveryStatus::NO_ATTEMPT;
    let host = Host::over((store, &left.registry, media), &first).restarting_as(identity);
    let (load, fallen, read_at) = host.run(|brought, read, _, given| {
        let restart = read.value();
        assert_eq!(
            (restart.checkpoint, restart.cut, restart.ancestry),
            (Some(named), left.record.cut, left.record.ancestry),
            "premise: the restart read the checkpoint, the cut and the ancestry the transfer left"
        );
        let read_at = Target::of(restart);
        let unbrought = match brought {
            Ok(owner) => {
                let installed = owner.recovery_report().warm.installed;
                return (Load::Installed(installed), None, read_at);
            }
            Err(unbrought) => unbrought,
        };
        let hold = Exit::Held { recovery: read_at };
        let (ended_held, verdict) = (unbrought.exit == hold, unbrought.verdict());
        let owner = owner(unbrought);
        let load = Load::Refused {
            outcome: owner.volume_metadata_outcome(),
            cause: owner.recovery_report().warm.cause,
            reason: owner.open_reason().to_string(),
            ended_held,
            verdict,
        };
        let before = commits(store);
        let gate = HostGate::qualified();
        let returned = fall_back(&gate, unbrought, &mut client(store), given, &mut status);
        (load, Some((returned, commits(store) - before)), read_at)
    });
    let record = record_of(store);
    let restarts = matches!(load, Load::Installed(_)) || unnamed(&record);
    let asked: Vec<u8> = held.keys().copied().collect();
    let next = restarts.then(|| {
        let volume = (left.volume.clone(), left.registry.clone());
        staged_restart_as_on(identity, volume, make, |mut stage| {
            let built = limits(stage.storage);
            assert_eq!(
                built, wanted,
                "premise: the next incarnation's storage has the first's limits"
            );
            let owner = stage.owner.as_ref().expect("a live owner");
            let tenure = owner.tenure().target();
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
                tenure,
                live,
                installed,
                residents,
                served: gets.done,
                ended: (served.exit, returned),
            }
        })
    });
    let fallen = fallen.map(|(returned, commits)| {
        let of = |tenure| status.fallen_back_behind(tenure);
        Fallen {
            returned,
            commits,
            status: status.fallen_back(),
            behind: (next.as_ref()).map(|next| (of(read_at), of(next.tenure))),
        }
    });
    AtTarget {
        named,
        load,
        fallen,
        record,
        next,
    }
}

/// The refusal on which the fallback cleared the shard record over the target's refused load: `Some` where
/// `fall_back` returned a drop, the shard key gained one commit, the record is [`unnamed`], and the recovery status
/// reports the load's own refusal with the cause `Limit` as what it fell back on. Behind that clear,
/// [`RecoveryStatus::fallen_back_behind`] must return the same refusal and cause for the tenure of the target's next
/// incarnation and nothing for the tenure of the restart's read, which the refused bring-up held at.
fn cleared(target: &AtTarget) -> Option<LoadRefusal> {
    let Load::Refused {
        outcome: MetadataOutcome::Unloadable(refusal),
        ..
    } = &target.load
    else {
        return None;
    };
    let (refusal, cause) = (*refusal, LoadCause::Limit);
    let fell = target.fallen.as_ref()?;
    let reported = Some(FellBack { refusal, cause });
    let dropped = matches!(fell.returned, Fallback::Dropped(_))
        && fell.commits == 1
        && fell.status == reported
        && fell.behind == Some((None, reported));
    (dropped && unnamed(&target.record)).then_some(refusal)
}

/// Whether the target's next incarnation holds exactly `holds` of the objects `asked`: it is live and open, its load
/// installed and its pool held one entry for each object of `holds`, the GET of each key of `asked` answered as a
/// tenure that holds exactly `holds` answers it, and the tenure stopped behind the GETs and shut down with every
/// accepted command returned.
fn next_holds(target: &AtTarget, asked: &Held, holds: &Held) -> bool {
    let count = holds.len() as u64;
    (target.next.as_ref()).is_some_and(|next| {
        next.live == (Readiness::Live, MetadataOutcome::Open)
            && (next.installed, next.residents as u64) == (count, count)
            && answers(&next.served, asked.keys().copied(), holds)
            && next.ended == (Exit::Stopped, Some(Quiesced::AllReturned))
    })
}

/// Whether the target's next incarnation opened cold and served nothing of `held`, the owner's set, as [`next_holds`]
/// reads a tenure that holds no object: it is live and open, nothing installed, no resident, the GET of each key of
/// `held` answered missing with no byte, and the tenure stopped behind the GETs and shut down with every accepted
/// command returned.
fn cold(target: &AtTarget, held: &Held) -> bool {
    next_holds(target, held, &Held::new())
}

/// Whether the target loaded and served exactly `held`: its load installed one entry for each object, the stored
/// record still names the checkpoint the transfer left, and its next incarnation holds exactly `held` as
/// [`next_holds`] reads it: it is live and open, installed as many, held as many residents, answered the GET of each
/// with the object's exact bytes, stopped behind the GETs and shut down with every accepted command returned.
fn loaded(target: &AtTarget, held: &Held) -> bool {
    target.load == Load::Installed(held.len() as u64)
        && target.record.checkpoint == Some(target.named)
        && next_holds(target, held, held)
}

#[unit_fixture]
/// The owner's requested tenure over `volume`: the driver harness's tenure of the warm volume on the 64-slot
/// storage, which receives one sealed transfer request once its duties are open. The limits of the storage the
/// tenure ran on, read from the live pool its duties' lane holds, are asserted to be [`OWNER`].
fn requested_transfer(volume: Volume) -> Requested {
    let ran = Cell::new(None);
    let deadline = super::super::roll_tests::deadline();
    let left = requested(
        (volume, transfer_request, at_open),
        Answer::Commit,
        deadline,
        |duties| ran.set(Some(limits(duties.lane.storage()))),
    );
    let ran = ran.get();
    assert_eq!(ran, Some(OWNER), "premise: the requested tenure's storage");
    left
}

#[unit_fixture]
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

/// The rows of the checkpoint the record names behind the owner's requested tenure, with the premise both cases
/// rest on asserted before any target runs over the shared media: the tenure shut down with every accepted command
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
        "premise: the requested tenure's drain published a checkpoint"
    );
    let rows = rows(left);
    let mut keys: Vec<[u8; 32]> = rows.iter().map(|(_, key, _)| *key).collect();
    keys.sort_unstable();
    let mut wanted: Vec<[u8; 32]> = held.keys().map(|&n| object_key(n)).collect();
    wanted.sort_unstable();
    assert_eq!(keys, wanted, "premise: the keys of the drain's checkpoint");
    rows
}

/// One history of the fewer-slots case, whose premise held.
struct Handed {
    placement: Placement,
    /// `None` where the owner's requested tenure did not transfer, which leaves the standby no record to restart
    /// over as its owner.
    target: Option<AtTarget>,
}

#[unit_fixture]
/// One history of the fewer-slots case, with its premise asserted on the way: the placement tenure fills the last
/// window from its first slot up to slot `last`, the owner's next tenure receives the transfer request, and where it
/// transfers the standby restarts over a pool of 63 slots and index shards of 32 and 31 keys, since 64 visible keys
/// over 63 slots fail the geometry's validation.
///
/// The premise: the placement tenure ran on a storage of the limits [`OWNER`], and placed and served as
/// [`assert_placed`] reads it; the requested tenure ran on a storage of the same limits; and, behind a transfer, the
/// drain's checkpoint holds one row for each held key, its row of the highest slot being the last placed key's in
/// slot `last`, and the storage the target's first bring-up runs over holds 63 slots with the owner's payload units
/// and reserve.
fn handed_to_fewer_slots(last: usize) -> Handed {
    let make: Make = || storage_of(TARGET_SLOTS, [32, 31]);
    let narrow = Limits {
        slots: TARGET_SLOTS,
        ..OWNER
    };
    inline(|| {
        let placement = placement_tenure(&last_window_keys(last + 1 - FIRST_SLOT));
        assert_placed(&placement, last);
        let left = requested_transfer(placement.volume.clone());
        let target = transferred(&left, placement.record.attempts).then(|| {
            let rows = drained(&left, placement.record.checkpoint, &placement.held);
            let n = *placement.keys.last().expect("a placed key");
            let top = rows.last().map(|(slot, key, _)| (*slot, *key));
            let wanted = Some((last, object_key(n)));
            assert_eq!(top, wanted, "premise: the highest slot of {rows:?}");
            at_target(&left, (make, narrow), &placement.held)
        });
        Handed { placement, target }
    })
}

#[unit_fixture]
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

#[unit_fixture]
/// The four readings of the fewer-slots case over one history, in order: the cut rule passed and the transfer
/// landed; the target's load was refused `Slot` with the cause `Limit`, its bring-up ended held and stored a verdict
/// of drop; the fallback cleared the shard record and the status reports what it fell back on, for the tenure of the
/// target's next incarnation and not for the refused bring-up's own, as [`cleared`] reads it; the target's next
/// incarnation opened cold, answered missing for every key the owner held, stopped behind its GETs and shut down
/// with every accepted command returned, as [`cold`] reads it. `Err` holds the first that fails; a history whose
/// requested tenure did not transfer ran no target and fails the first.
fn readings(handed: &Handed) -> Result<(), &'static str> {
    let Some(target) = &handed.target else {
        return Err("the owner's exit did not pass the cut rule and transfer the shard");
    };
    if target.load != Load::refused_on(LoadRefusal::Slot) {
        return Err("the target's load was not refused Slot with the cause Limit");
    }
    if cleared(target).is_none() {
        return Err("the fallback did not clear the shard record's checkpoint");
    }
    if !cold(target, &handed.placement.held) {
        return Err("the target's next incarnation did not open cold with every key missing");
    }
    Ok(())
}

/// A planned handoff from an owner of 64 pool slots with a member in its last slot to a standby of 63 slots, a pair
/// outside ONE-SLOT-COUNT, ends with the shard record cleared and the target cold. The owner's placement tenure
/// fills four keys of the last window, so the fourth takes slot 63, and its next tenure accepts the transfer
/// request: the cut rule reads no limit of the target, so its six conditions pass and the transfer lands. The
/// target's warm load refuses the checkpoint row of slot 63 with the cause `Limit`, the cold fallback drops on that
/// cause and clears the shard record's checkpoint, and the target's next incarnation opens cold: every object the
/// owner held at the withdrawal answers missing, dropped with the recorded cause `Limit`.
///
/// The control arm runs the same history with three placed keys, so slot 63 stays free: the same target loads the
/// seven objects, its next incarnation serves each with its exact bytes, and the judge fails by its second reading.
/// Each arm's premise is asserted on the way, in [`handed_to_fewer_slots`].
#[test]
fn a_handoff_to_a_target_of_one_pool_slot_fewer_clears_the_record_and_leaves_the_target_cold() {
    let handed = handed_to_fewer_slots(LAST_SLOT);
    assert_eq!(readings(&handed), Ok(()), "{:?}", handed.target);
    let control = handed_to_fewer_slots(LAST_SLOT - 1);
    assert_eq!(
        readings(&control),
        Err("the target's load was not refused Slot with the cause Limit"),
        "{:?}",
        control.target
    );
    assert!(
        (control.target.as_ref()).is_some_and(|target| loaded(target, &control.placement.held)),
        "{:?}",
        control.target
    );
}

/// The payload units of the fixture's storage, and the units the rows of the warm volume's checkpoint name: four
/// objects of one unit each.
const PAYLOAD_UNITS: u64 = 65;
const UNITS_NAMED: u64 = 4;

#[unit_fixture]
/// The owner's storage with `reserve` units held back from loaded extents in place of the owner's one, so a load
/// admits rows that name at most [`PAYLOAD_UNITS`] less `reserve` units. Slot count, volume, prefix and payload
/// length are the owner's.
fn reserving(reserve: u64) -> Storage<TestPlatform> {
    storage_changed(|config| config.volume.reserve_units = reserve)
}

/// How the bring-up of the larger-reserve case's target ended.
enum End {
    /// The load installed every object the owner held, the record still names the checkpoint the transfer left, and
    /// the target's next incarnation served each object with its exact bytes.
    Loaded,
    /// The load was refused under this refusal with the cause `Limit`, as [`Load::refused_on`] reads it, the
    /// fallback cleared the shard record, and the target's next incarnation opened cold with every key missing.
    Cleared(LoadRefusal),
    /// The load was refused, the bring-up stored no drop on the cause `Limit`, and the record keeps the checkpoint
    /// the transfer left.
    Held,
}

/// The end of `target`'s bring-up over the objects `held` that the owner held. A bring-up that [`at_target`] read
/// whole and that fits none of the three ends panics here with its readings: a drop on the cause `Limit` that
/// cleared nothing, a bring-up that ended short of `Live` over a volume whose outcome is not unloadable, and a
/// record that names another checkpoint than the transfer left, behind a load that installed as behind one that
/// held, are among them. A first bring-up that ended short of `Live` with no owner in custody and a next incarnation
/// that ended short of `Live` never reach this judge: each fails the case by a fixture's panic inside [`at_target`].
fn end(target: &AtTarget, held: &Held) -> End {
    let drop_stored = matches!(
        target.load,
        Load::Refused {
            cause: Some(LoadCause::Limit),
            verdict: Some(Verdict::Drop),
            ..
        }
    );
    let refused = matches!(
        target.load,
        Load::Refused {
            outcome: MetadataOutcome::Unloadable(_),
            ..
        }
    );
    let kept = target.record.checkpoint == Some(target.named);
    let on = cleared(target)
        .filter(|&refusal| target.load == Load::refused_on(refusal) && cold(target, held));
    if loaded(target, held) {
        End::Loaded
    } else if let Some(refusal) = on {
        End::Cleared(refusal)
    } else if refused && !drop_stored && kept {
        End::Held
    } else {
        panic!("the target's bring-up fits none of the three ends: {target:?}")
    }
}

#[unit_fixture]
/// One history of the larger-reserve case, as its end and the target's readings: the owner's tenure of the warm
/// volume receives the transfer request and transfers, and the standby restarts over the storage `make` builds, the
/// owner's but for its reserve. The history's premise is asserted on the way: the owner's tenure ran on a storage of
/// the limits [`OWNER`]; the transfer landed; the drain's checkpoint holds one row of one payload unit for each of
/// the owner's objects, [`UNITS_NAMED`] units in all; and the storage the target's first bring-up runs over has the
/// owner's slots and payload units and the reserve that leaves a capacity `short` units below the units those rows
/// name.
fn handed_to_a_reserve(make: Make, short: u64) -> (End, AtTarget) {
    inline(|| {
        let volume = warm();
        let before = record_of(&volume.0);
        let left = requested_transfer(volume);
        assert!(
            transferred(&left, before.attempts),
            "premise: the transfer landed"
        );
        let held = warm_objects();
        let rows = drained(&left, before.checkpoint, &held);
        let units: Vec<u64> = rows.iter().map(|(.., units)| *units).collect();
        let wanted = [1; UNITS_NAMED as usize];
        assert_eq!(units, wanted, "premise: the units each row names");
        let named: u64 = units.iter().sum();
        let raised = Limits {
            reserve_units: OWNER.payload_units - (named - short),
            ..OWNER
        };
        let target = at_target(&left, (make, raised), &held);
        (end(&target, &held), target)
    })
}

/// The judge of the larger-reserve case: the pinned end is cleared, on the refusal `Units`.
fn pinned(end: End) -> Result<(), &'static str> {
    match end {
        End::Cleared(LoadRefusal::Units) => Ok(()),
        End::Cleared(_) => Err("the target cleared the record on another refusal than Units"),
        End::Loaded => Err("the target loaded the owner's set where the pinned end is cleared"),
        End::Held => Err("the target held its refused load where the pinned end is cleared"),
    }
}

/// A planned handoff to a standby of the owner's slot count whose reserve leaves fewer payload units than the rows
/// of the owner's checkpoint name ends with the shard record cleared and the target cold. The owner's four objects
/// name four of the 65 payload units, which fit under the owner's reserve of one unit and not under the target's of
/// 62. The target's load is refused `Units` with the cause `Limit`, the cold fallback drops on that cause and clears
/// the shard record's checkpoint, and the target's next incarnation opens cold with every object the owner held
/// answering missing.
///
/// The control arm sets the target's reserve at the boundary, 61 units, where the capacity equals the units the
/// rows name: the target loads the four objects and serves each with its exact bytes, and the judge fails by the
/// text of the pinned end.
#[test]
fn a_handoff_to_a_target_of_equal_slots_and_a_larger_reserve_clears_the_record_and_leaves_the_target_cold()
 {
    let (past, target) = handed_to_a_reserve(|| reserving(PAYLOAD_UNITS - UNITS_NAMED + 1), 1);
    assert_eq!(pinned(past), Ok(()), "{target:?}");
    let (boundary, target) = handed_to_a_reserve(|| reserving(PAYLOAD_UNITS - UNITS_NAMED), 0);
    assert_eq!(
        pinned(boundary),
        Err("the target loaded the owner's set where the pinned end is cleared"),
        "{target:?}"
    );
}
