//! Replays the preservation model's committed traces against the takeover histories' world.
//!
//! Each trace under `preserve_replay_fixtures` is one run of the preservation family, its recipe as the unchanged
//! `quint/preserve.qnt` takes it: nine traces of 89 steps. The replay drives each trace to its last state and compares
//! the code with the trace's state at the initial state and after each step: a first tenure, its loss, each successor's
//! takeover and fence over the store and the media the tenure left, and the last successor's recovery. `slotsExhausted`
//! alone takes no loss.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `fill(k)` | a reservation for the key's object, its record streamed through the volume, and its publication |
//! | `capture` | the pass's start and walk, the stage, each unit's write and read-back, and `checkpoint::publish`, whose store request the store double parks with an unknown reply; the last of `slotsExhausted` ends at its refused start |
//! | `applyId(p)` | the store double's release of its one parked write, which must be that Publish |
//! | `ackId(p)` | a read of the shard record and the retry of that Publish, whose acknowledged write settles the set |
//! | `drop(k, "evict")` | `Storage::evict_step`, which must take the key's entry, then slot service |
//! | `tombDone(t)` | volume ticks until the log's durable prefix passes the removal record's block, then slot service, under which the slot waits on |
//! | `corrupt(u)` | the world's flip of every byte of the device unit that the last fill of payload unit `u` took |
//! | `landId(w)` | of a fill, the world's repeated landing of the tenure's own write of that unit; of a removal record, the device's execution of the block's waiting write, whose completion is never posted |
//! | `lose` | the first tenure dropped with its volume and its device, or the session of a successor that attached no volume |
//! | `takeover` | the fence of the lost owner's attach, and `Takeover::run` over the store double up to its preempt |
//! | `fence` | the rest of that call: the preempt, which ends the holder's registration alone, the second Report and the fence of the coverage pages |
//! | `recover` | the successor's warm attach, its bootstrap and activation, and a client's GET of each key |
//!
//! The first tenure attaches cold over fresh media and publishes through a store double whose shard record names it
//! owner and names no checkpoint, the model's start. A minted publication proof makes the tenure's suffix required, so
//! behind the acknowledged Publish the driver opens the log through `checkpoint::open_suffix`, one store write with no
//! model step, and the retry that acknowledges a Publish is a second one. The attach's session names another volume
//! than that record, so the driver makes the cold attach's proof that the opening takes. The fixture's clock repeats
//! one sample, so the log opens with a flush interval of 0, and a removal record's block is due at once.
//!
//! From the run's first damage, repeated landing or loss on, that store and those media stand in a `World` of the
//! takeover histories. Building it adds what the first tenure never made: its fence on coverage page 0, and a
//! reservation table that the record's owner holds and its standby is registered in. The record's standby takes the
//! first takeover of a run, and the reconciler's steps designate a
//! fresh host ahead of the second. A `takeover` with no `fence` behind it is a successor lost ahead of its preempt. The
//! owner's fence and the designation write the shard record inside the `takeover` step, so its version rises there by
//! more than the model's one.
//!
//! # What is compared
//!
//! While a tenure serves, which is up to the first loss and behind the `recover`:
//!
//! - The resident slots, each by its index and the slot facts read behind its fill.
//! - The possible slots, and the Publishes the set holds pending, by their count, also between the retry and the log's
//!   opening. Behind a `recover` the driver builds the set, and takes the version below, from the record the takeover
//!   returned.
//! - The free and the quarantined row slots with the lowest free one, and the free and the quarantined payload units,
//!   by the units their fills took. A payload unit that no slot holds is free. One is quarantined while a retired slot
//!   holds it whose removal record's block is durable and not below the volume's certain end: the slot waits for the
//!   certain end to pass that block, and no driven step raises that end. Behind a `recover` no slot waits. The volume's
//!   units
//!   that no slot holds are the allocator's free set.
//! - The version of the record the tenure holds as its read, which stands to the stored one as the model's known version
//!   does.
//! - In the first tenure, each removal record as durable or pending, by its block's LSN against the log's durable prefix
//!   and by the count of queued blocks, with the entry the eviction returned. The journal's next position is the log's
//!   head, plus one while its open block holds a record. The removal's slot waits under slot service behind `drop` and
//!   behind `tombDone`. Behind a `recover`, the durable removal records are those whose block the media
//!   hold, which reads nothing of the load.
//! - A refused capture, by the start's refusal for want of a free slot.
//!
//! At each state:
//!
//! - The stored record: the slot it names, its tenure under an offset of three attempts, its cut, and its version as an
//!   order: it rises at a step where the model's rises or where the driver makes the first tenure's two writes above, and
//!   at no other. An `ackId` retry stores and returns the successor of the version it read, and the log's opening and
//!   the fence of a lost owner each raise the version by themselves.
//! - The parked writes, each by the capture whose Publish it is, its slot and its expected version against the stored
//!   one, and the captures the store's versions name, which are the committed Publishes.
//! - Bytes. A payload unit reads as its fill's record, or as no record of it while the model holds the unit damaged, and
//!   each payload unit of the volume that no fill took holds the zero bytes of fresh media. The units a capture staged
//!   hold their staged bytes, which decode to one entry for each of the model's two rows that names a payload. Each of
//!   the region's first two blocks holds zero bytes until the model writes it and reads as the removal of its entry from
//!   then on. A slot the model never wrote holds zero bytes in its three units. The region's other blocks and the third
//!   unit of a written slot are not compared.
//! - The model's record of each payload, row and tombstone write that a unit holds or a removal names, and the cut of
//!   each written slot, by the LSN its pass sealed and its two row writes.
//! - The coverage pages, which are empty and unsaturated: no step commits or acknowledges an invalidation.
//! - The phase, by who stands and, once a `World` stands, by whether the record's owner holds the shared reservation.
//! - The damaged units, by the `World`'s damage rows with no repair behind them. Ahead of a `World` there is none.
//!
//! A takeover that stops ahead of its preempt leaves the holder and each registration. A completed one ends the
//! holder's registration alone and leaves each coverage page at the fence of its session.
//!
//! At a `recover` as well: the keys a client reads whole are those of the model's `recovered` entries, the keys whose
//! read ends with the owner's integrity failure and no byte are those of its `lost` ones, and the load's report counts
//! both as installed and no failed unit. The storage and that report are read ahead of the client's first GET. The
//! model's `recover` reads each payload unit where the warm load reads none, which the replay does not observe, so
//! the load installs the entry of a damaged unit, whose slot and unit the comparisons above add to the model's.
//!
//! A model payload unit stands for the extent its fill took, and a model row unit for the row its key has in the slot's
//! one data unit: the code packs the rows of a cut, where the model gives each a unit of its own. The model's `srv`,
//! `att`, `own`, its ghosts but the two above, the store's restoration, the LSN of a payload's write and the journal
//! blocks' place among the free and the quarantined units are compared nowhere, `ev` is read at a `capture` alone,
//! which it names as taken or refused, and `nextW` names the write a step issues. No step refuses a fill or an
//! eviction, removes an entry by an invalidation or an expiry, or drops a slot from the possible set.
//!
//! # In a joint trace
//!
//! [`Joined`] gives the driver and its scene to the replay of a join with the coverage model, whose driver fences,
//! writes and compares the coverage pages. That model's INVALIDATE removes an entry here through `Storage::invalidate`,
//! and its fenced pages leave an entry out of the load.

// These tests build in the library's target, where the Quint lane runs the generated replay by name.
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::cell::Ref;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{BODY, METADATA, Serving, World, content, first, suffix_bounds};
use crate::failover::records::{FIRST_SLOT_UNIT, Record, ShardRecord};
use crate::failover::retire::Target;
use crate::index::ShardIndex;
use crate::replay_trace::{self, Trace};
use crate::storage::checkpoint::tests::open_loaded;
use crate::storage::checkpoint::{
    Checkpoint, CutIntact, PLANT, Plant, PossiblyNamed, StagedCheckpoint, SuffixBounds,
    SuffixLimits, WriteRefused, publish,
};
use crate::storage::device::BufferArena;
use crate::storage::device::sim::Media;
use crate::storage::lenses::{HeldExtent, SlotFact};
use crate::storage::owner_fixture::{Commit, TestPlatform, reserve_at, units_free};
use crate::storage::page_coverage::Fencing;
use crate::storage::record::Crc32c;
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store::{Key, Outcome, Store, StoreError, Version, Write};
use crate::storage::store_tests::{page, shard, stored};
use crate::storage::volume_fixture::arena_with;
use crate::storage::warm_sim::{
    HOLD_SKIPS_RESTORE, block_unit, checkpoint_entries, invalidation_of, layout, object_key,
    payload_unit, prefix, removal_of, storage as tenure_storage, whole_block_records,
};
use crate::storage::{
    AllocationId, CacheVersion, CaptureEntry, CaptureError, DELTA_REPLAY_PLANT, DeltaReplayPlant,
    EngineBudget, IO_UNIT, LoadedEnds, SlotIndex, SlotState, Storage, UnitDone,
    finish_test_capture,
};

use succession_tests::Scene;
use tenure_tests::{Tenure, budget};

mod succession_tests;
mod tenure_tests;

/// One run of the model and its committed trace.
struct Run {
    name: &'static str,
    json: &'static str,
    /// The steps the trace records.
    steps: usize,
}

macro_rules! runs {
    ($($name:literal: $steps:literal;)*) => {
        [$(Run {
            name: $name,
            json: include_str!(concat!("preserve_replay_fixtures/", $name, ".itf.json")),
            steps: $steps,
        }),*]
    };
}

static RUNS: [Run; 9] = runs![
    "slotsExhausted": 5;
    "warmTakeover": 9;
    "chainABC": 10;
    "fencedCrash": 12;
    "tombCompleted": 11;
    "tombLanded": 11;
    "tombLost": 10;
    "faultLocal": 10;
    "faultRepaired": 11;
];
/// The steps of the committed traces that take each action.
const TAKEN: [(&str, usize); 12] = [
    ("ackId", 8),
    ("applyId", 8),
    ("capture", 12),
    ("corrupt", 2),
    ("drop", 3),
    ("fence", 9),
    ("fill", 17),
    ("landId", 2),
    ("lose", 9),
    ("recover", 8),
    ("takeover", 10),
    ("tombDone", 1),
];
const MODEL: &[u8] = include_bytes!("../../../../../quint/preserve.qnt");
/// The variables a trace records the model's `st` and `ev` under.
const ST: &str = "preserveCase::preserve::st";
const EV: &str = "preserveCase::preserve::ev";
/// What stands for the model's variables and keys in the traces of this replay. The eviction hand takes key 0's object
/// ahead of key 1's.
const NAMES: Names = Names {
    st: ST,
    ev: EV,
    object: |k| k as u8 + 1,
    version: CacheVersion(0),
    paged: false,
};
/// The model's `KEYS`, `PU`, `SLOTS` and `J`.
const KEYS: std::ops::Range<i64> = 0..2;
const PAYLOADS: i64 = 3;
const SLOTS: u32 = 3;
const BLOCKS: u64 = 2;
/// The attempts of the store's record at the model's tenure 0.
const ATTEMPTS: i64 = 3;

/// `Faithful` drives each step as the module doc's table states. Each other variant changes one step, for a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Driver {
    Faithful,
    /// An `ackId` step does not retry its Publish.
    AckDropped,
    /// The store acknowledges the retry of an `ackId` step while keeping its stored record and version.
    RetryUnapplied,
    /// The store does the same of the write that opens the suffix log behind that retry.
    OpeningUnapplied,
    /// The registration of a successor that was stopped ahead of its preempt ends by no step: ahead of the next
    /// `takeover`, or `inside` it, behind the comparison of its state.
    StoppedEnded {
        inside: bool,
    },
    /// A `capture` step does not read this written unit back.
    ReadBackDropped(u32),
    /// A `tombDone` step raises the volume's certain end to the durable prefix, with no write of the store.
    DurableCertified,
    /// The unit of an acknowledged INVALIDATE comes back at once: its REMOVE's block is durable and below the volume's
    /// certain end.
    InvalidatedReturned,
    /// `Owner::replaced` runs ahead of the comparison of a load's holds, or never.
    ReplacedEarly,
    ReplacedDropped,
    /// The storage's part of each step of this action does not run: the ticks of a `tombDone`, the flip of a `corrupt`
    /// or the preempt of a `fence`. An `unseen` drop compares no state from its step up to the `recover`, and of a
    /// `fence` from the `takeover` ahead of it, whose call would issue the preempt.
    Dropped {
        action: &'static str,
        unseen: bool,
    },
}

/// The model's `M`: a write of a payload, a row or a tombstone.
#[derive(Debug, Clone, serde::Deserialize)]
struct Meta {
    kind: String,
    key: i64,
    unit: i64,
    #[serde(rename = "ref")]
    of: i64,
    lsn: i64,
}

/// The model's `Cut`: its LSN and the two row writes it names.
#[derive(Debug, Clone, serde::Deserialize)]
struct Cut {
    lsn: i64,
    ws: BTreeSet<i64>,
}

/// The model's `Pub`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
struct Pub {
    id: i64,
    slot: i64,
    at: i64,
}

/// The members of the model's `st` that the replay reads.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct State {
    img: BTreeMap<i64, i64>,
    free: BTreeSet<i64>,
    quar: BTreeSet<i64>,
    meta: BTreeMap<i64, Meta>,
    next_w: i64,
    live: BTreeMap<i64, i64>,
    cuts: BTreeMap<i64, Cut>,
    poss: BTreeSet<i64>,
    pend: BTreeSet<Pub>,
    inflight: BTreeSet<Pub>,
    committed: BTreeSet<i64>,
    named: i64,
    ver: i64,
    known: i64,
    pub(super) ten: i64,
    lsn: i64,
    tombs: BTreeSet<i64>,
    pend_tomb: BTreeSet<i64>,
    pub(super) acked: BTreeSet<i64>,
    covered: BTreeSet<i64>,
    pub(super) phase: String,
    pub(super) recovered: BTreeSet<i64>,
    lost: BTreeSet<i64>,
    corrupted: BTreeSet<i64>,
    /// The model's `ev`, which says of a capture whether the model took or refused it.
    #[serde(skip)]
    event: String,
}

impl State {
    /// State `state` of a trace, or the member that is missing or outside its type or is a map that holds a key twice.
    /// It refuses a state whose `live` or `img` leaves out a key or unit of the model or names another, or whose free or
    /// quarantined units do.
    pub(super) fn read(state: &Value, names: &Names) -> Result<Self, String> {
        let st = itf::from_value(state[names.st].clone());
        let st: Self = st.map_err(|error| format!("model state: {error}"))?;
        for (map, keys) in [
            ("img", st.img.len()),
            ("meta", st.meta.len()),
            ("live", st.live.len()),
            ("cuts", st.cuts.len()),
        ] {
            if state[names.st][map]["#map"].as_array().map(Vec::len) != Some(keys) {
                return Err(format!("model state: {map} holds a key twice"));
            }
        }
        let units = 0..rows(SLOTS)[0] + BLOCKS as i64;
        let total = st.live.keys().copied().eq(KEYS) && st.img.keys().copied().eq(units.clone());
        let named = st.free.union(&st.quar).all(|unit| units.contains(unit));
        holds("keys and units of the model", total && named)?;
        let event = state[names.ev].as_str().unwrap_or_default().into();
        Ok(Self { event, ..st })
    }

    /// The model's key of the entry that write `w` made.
    pub(super) fn key(&self, w: i64) -> i64 {
        self.meta[&w].key
    }

    /// The entries that the named checkpoint's rows hold.
    pub(super) fn entries(&self) -> BTreeSet<i64> {
        let rows = self.cuts[&self.named].ws.iter();
        rows.map(|row| self.meta[row].of).collect()
    }

    /// The record of write `w`, where the model made it as a write of `kind` to `unit`.
    fn write(&self, w: i64, (kind, unit): (&str, i64)) -> Option<&Meta> {
        let meta = self.meta.get(&w);
        meta.filter(|meta| meta.kind == kind && meta.unit == unit)
    }
}

/// What stands for the model's variables and keys in the traces and the world of a replay.
#[derive(Clone, Copy)]
pub(super) struct Names {
    /// The variables a trace records the model's `st` and `ev` under.
    pub(super) st: &'static str,
    pub(super) ev: &'static str,
    /// The object of each of the model's keys, and the cache version of its fill.
    pub(super) object: fn(i64) -> u8,
    pub(super) version: CacheVersion,
    /// Another driver fences the coverage pages, writes them and compares them with its own model. At each `recover` this
    /// replay then also reads the holds of the load, calls `Owner::replaced` and compares once more behind it.
    pub(super) paged: bool,
}

/// One step of a trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    /// A step of a joint trace that this model does not take.
    Keep,
    /// The store committed the coverage write of this key's live entry.
    Cover(i64),
    /// The storage invalidates the object of this key, whose INVALIDATE the tenure then acknowledges.
    Invalidate(i64),
    Fill(i64),
    Capture,
    Apply(i64),
    Ack(i64),
    Evict(i64),
    TombDone(i64),
    Corrupt(i64),
    Land(i64),
    Lose,
    Takeover,
    Fence,
    Recover,
}

impl Step {
    /// The step of recipe entry `entry`; `None` for an action no trace takes, for arguments that do not read and for a
    /// key the model lacks.
    fn parse(entry: &str) -> Option<Self> {
        let (action, rest) = entry.split_once('(').unwrap_or((entry, ")"));
        let arguments = rest.strip_suffix(')')?;
        let number = || arguments.parse().ok();
        let key = |key: &str| key.parse().ok().filter(|key| KEYS.contains(key));
        Some(match action {
            "fill" => Self::Fill(key(arguments)?),
            "applyId" => Self::Apply(number()?),
            "ackId" => Self::Ack(number()?),
            "drop" => Self::Evict(key(arguments.strip_suffix(", \"evict\"")?)?),
            "tombDone" => Self::TombDone(number()?),
            "corrupt" => Self::Corrupt(number()?),
            "landId" => Self::Land(number()?),
            _ if !arguments.is_empty() => return None,
            "capture" => Self::Capture,
            "lose" => Self::Lose,
            "takeover" => Self::Takeover,
            "fence" => Self::Fence,
            "recover" => Self::Recover,
            _ => return None,
        })
    }
}

/// The model's two row units of slot `slot`.
fn rows(slot: u32) -> [i64; 2] {
    let first = PAYLOADS + 2 * i64::from(slot);
    [first, first + 1]
}

/// Each slot's facts, in slot order.
fn facts(storage: &Storage<TestPlatform>) -> Vec<SlotFact> {
    let mut facts = Vec::new();
    storage.slot_facts_into(&mut facts).expect("a live pool");
    facts
}

/// `component`, which differs unless `agrees`.
fn holds(component: &str, agrees: bool) -> Result<(), String> {
    agrees.then_some(()).ok_or_else(|| component.into())
}

/// A fill of the model: its key, the payload unit the model gave it, and the slot that holds its object.
struct Filled {
    key: i64,
    unit: i64,
    id: AllocationId,
    fact: SlotFact,
}

/// A capture of the model: its stage, the bytes of the stage's units and the proof its Publish carries.
struct Captured {
    stage: StagedCheckpoint,
    units: Vec<Box<[u8; IO_UNIT]>>,
    proof: CutIntact,
}

/// What the driver holds of a run, by the write ids the model gave: what the first tenure wrote, and the store and the
/// media, which outlive every tenure.
struct Replay<'s> {
    driver: Driver,
    /// The first tenure's storage, which decodes that tenure's bytes also behind its loss.
    storage: &'s Storage<TestPlatform>,
    /// The first tenure's session, under which each compared byte was written.
    session: u64,
    records: Shared,
    media: Media,
    /// The device units of the volume's payload region.
    payload: std::ops::Range<u64>,
    fills: BTreeMap<i64, Filled>,
    /// Each capture under its Publish's id. Its two rows hold the two ids below.
    captures: BTreeMap<i64, Captured>,
    /// The entry each removal took and the LSN of its record's block.
    removals: BTreeMap<i64, (AllocationId, u64)>,
    /// The entry that an acknowledged INVALIDATE removed ahead of the tenure's loss, with its model unit: the log holds
    /// its REMOVE, where the model writes no tombstone and quarantines the unit at once.
    invalidated: Option<(AllocationId, i64)>,
    /// The step reached is one at which `invalidated` stands. At every other one it must not.
    ruled: bool,
    /// The fills whose INVALIDATE the driver acknowledged, and those whose coverage write it saw committed.
    acked: BTreeSet<i64>,
    covered: BTreeSet<i64>,
    /// The device units of the entries that a recovery left out, which no slot holds and which the storage keeps from
    /// its free ones. The model frees them.
    left: BTreeSet<u64>,
    names: Names,
    /// The model's and the stored record's version at the last compared state.
    versions: (i64, u64),
    /// The step made an own write of the shard record that is no step of the model.
    wrote: bool,
    /// A dropped step left the states up to the next `recover` uncompared.
    unseen: bool,
    /// The states compared so far.
    compared: usize,
}

impl<'s> Replay<'s> {
    fn new(driver: Driver, names: Names, tenure: &Tenure<'s, '_>) -> Self {
        Self {
            driver,
            storage: tenure.storage,
            session: tenure.dev.pair().1,
            records: tenure.records.clone(),
            media: tenure.dev.control.shared_media(),
            payload: prefix()..prefix() + payload_units(tenure.storage)[0] as u64,
            fills: BTreeMap::new(),
            captures: BTreeMap::new(),
            removals: BTreeMap::new(),
            invalidated: None,
            ruled: false,
            acked: BTreeSet::new(),
            covered: BTreeSet::new(),
            left: BTreeSet::new(),
            names,
            versions: (0, stored(&tenure.records).0.get()),
            wrote: false,
            unseen: false,
            compared: 0,
        }
    }

    /// Whether the driver drops the storage's part of the steps of `action`. An unseen drop leaves the states from here
    /// on uncompared.
    fn drops(&mut self, action: &str) -> bool {
        match self.driver {
            Driver::Dropped { action: of, unseen } if of == action => {
                self.unseen |= unseen;
                true
            }
            _ => false,
        }
    }

    /// Runs `step`, which takes `scene` from the model state `before` to `after`. `fenced` says that the trace's next
    /// step is the `fence` of this step's `takeover`.
    fn act(
        &mut self,
        scene: &mut Scene<'s, '_>,
        step: Step,
        (before, after, fenced): (&State, &State, bool),
    ) -> Result<(), String> {
        let id = before.next_w;
        match step {
            // The comparison behind the step holds that nothing else moved.
            Step::Keep => Ok(()),
            Step::Cover(k) => {
                let live = before.live.get(&k).filter(|w| self.fills.contains_key(w));
                self.covered.insert(*live.ok_or("cover of no live entry")?);
                Ok(())
            }
            Step::Invalidate(k) => self.invalidate(scene.first()?, (k, before.lsn)),
            Step::Fill(k) => {
                let write = after.meta.get(&id);
                let write = write.filter(|write| (0..PAYLOADS).contains(&write.unit));
                let unit = write.ok_or("fill of no payload unit")?.unit;
                self.fill(scene.first()?, k, (id, unit))
            }
            Step::Capture => self.capture(scene.first()?, id, &after.event),
            Step::Apply(p) => {
                if !self.parked()?.iter().map(|parked| parked.0).eq([p]) {
                    return Err("apply of a Publish that is not the one parked write".into());
                }
                match self.records.release()[..] {
                    [Outcome::Committed(_)] => Ok(()),
                    ref released => Err(format!("apply {released:?}")),
                }
            }
            Step::Ack(p) => self.acknowledge(scene.first()?, p, after),
            Step::Evict(k) => {
                let live = before.live.get(&k).and_then(|w| self.fills.get(w));
                let live = live.ok_or("eviction of no live entry")?.id;
                self.evict(scene.first()?, live, id)
            }
            Step::TombDone(t) => {
                let (_, lsn) = *self.removals.get(&t).ok_or("no removal is recorded")?;
                if self.drops("tombDone") {
                    return Ok(());
                }
                let tenure = scene.first()?;
                let storage = tenure.storage;
                let durable = |_: &mut _| {
                    let durable = storage.with_suffix(|log| log.durable()).ok()?;
                    (durable > lsn).then_some(())
                };
                (tenure.dev.ticked(durable)).ok_or("the removal record's block stays pending")?;
                if self.driver == Driver::DurableCertified {
                    tenure.dev.volume.certify_to(lsn + 1);
                }
                let waits = tenure.serve() == 1;
                holds(
                    "tombDone: the retired slot does not wait for a certified end",
                    waits,
                )
            }
            Step::Corrupt(unit) => self.corrupt(scene, unit),
            Step::Land(w) => self.land(scene, w),
            Step::Lose => {
                self.invalidated = None;
                scene.lose()
            }
            Step::Takeover => self.take_over(scene, after, fenced, |world| world.records.clone()),
            // The takeover's call issued its preempt once the state ahead of it was compared.
            Step::Fence => Ok(()),
            Step::Recover => self.recover(scene, after, |_| ()),
        }
    }

    /// Fills the object of model key `k` under the tenure and binds model write `id` on payload unit `unit` to its slot.
    fn fill(
        &mut self,
        tenure: &mut Tenure<'_, '_>,
        k: i64,
        (id, unit): (i64, i64),
    ) -> Result<(), String> {
        let (storage, n) = (tenure.storage, (self.names.object)(k));
        let (key, version) = (object_key(n), self.names.version);
        let reserved = reserve_at(storage, &key, version, METADATA as usize, BODY as usize);
        let mut fill = reserved.map_err(|error| format!("fill {error:?}"))?;
        tenure.dev.fill(&mut fill, &content(n, first(n)));
        let published = fill.publish(&mut tenure.dev.volume, u64::MAX, 2, &mut budget());
        let slot = published.map_err(|error| format!("fill {error:?}"))?.id();
        for shard in 0..2 {
            let serviced = storage.service_fills(ShardIndex(shard), 8, &mut budget());
            serviced.map_err(|error| format!("fill service {error:?}"))?;
        }
        let fact = facts(storage)[slot.slot_index()];
        holds("the fill's cache version", fact.version == version.0)?;
        let filled = Filled {
            key: k,
            unit,
            id: slot,
            fact,
        };
        self.fills.insert(id, filled);
        Ok(())
    }

    /// A capture pass, its stage and its Publish, which the store parks. `id` is the capture's first row. `event` is the
    /// model's: it takes the capture, or refuses it, which is a start that finds no free slot.
    fn capture(&mut self, tenure: &mut Tenure<'_, '_>, id: i64, event: &str) -> Result<(), String> {
        let refused = event == "refusedSlot";
        holds("capture event", refused || event == "capture")?;
        let storage = tenure.storage;
        let free = tenure.possible.free_slot().is_some();
        let counter = match storage.start_capture(1024, free, 1024) {
            Err(CaptureError::NoFreeCheckpointSlot) if refused => return Ok(()),
            Ok(counter) if !refused => counter,
            started => return Err(format!("capture {started:?}")),
        };
        let failed = |error: CaptureError| format!("capture {error:?}");
        let mut entries = Vec::new();
        let mut walk = |entry: &CaptureEntry| entries.push(entry.clone());
        while (storage.capture_visit(counter, 64, &mut walk)).map_err(failed)? > 0 {}
        entries.extend(storage.capture_saved(counter).map_err(failed)?);
        let (shard, session) = tenure.dev.pair();
        let proof = (storage.cut_intact((shard, session), counter)).map_err(failed)?;
        let checkpoint = Checkpoint {
            shard,
            session,
            capture: counter,
        };
        let seal = (Crc32c::detect(), storage.block_write().ok_or("no verdict")?);
        let cut = (checkpoint, &entries[..]);
        let memory = EngineBudget::unlimited();
        let staged = StagedCheckpoint::new(seal, &mut tenure.possible, cut, &memory);
        let mut stage = staged.map_err(|error| format!("stage {error:?}"))?;
        for unit in 0..stage.units().len() as u32 {
            self.stage_unit(tenure, &mut stage, unit)?;
        }
        let units = stage.take_units();
        let record = tenure.read.value();
        let known = (Target::of(record), record.checkpoint);
        tenure.records.schedule(Arm::Hold);
        let published = publish(
            &mut tenure.host,
            &mut tenure.possible,
            &tenure.read,
            known,
            (&proof, storage.capture_epoch()),
            &mut stage,
        );
        if published != Err(WriteRefused::Store(StoreError::Unknown)) {
            return Err(format!("publish {published:?}"));
        }
        finish_test_capture(storage, counter).map_err(failed)?;
        let captured = Captured {
            stage,
            units,
            proof,
        };
        let id = id.checked_add(2).ok_or("capture row")?;
        self.captures.insert(id, captured);
        Ok(())
    }

    /// Writes unit `unit` of `stage` and reads it back.
    fn stage_unit(
        &self,
        tenure: &mut Tenure<'_, '_>,
        stage: &mut StagedCheckpoint,
        unit: u32,
    ) -> Result<(), String> {
        let slot = stage.slot();
        let staged = (tenure.dev.volume).stage_unit_write(&tenure.possible, stage, unit);
        staged.map_err(|error| format!("unit write {error:?}"))?;
        let done = tenure.dev.ticked(|dev| dev.volume.take_unit());
        let count = 1;
        if done != Some(UnitDone::Written { slot, unit, count }) {
            return Err(format!("unit write {done:?}"));
        }
        if self.driver == Driver::ReadBackDropped(unit) {
            return Ok(());
        }
        let staged = (tenure.dev.volume).stage_unit_read(&tenure.possible, (slot, unit));
        staged.map_err(|error| format!("unit read {error:?}"))?;
        let done = tenure.dev.ticked(|dev| dev.volume.take_unit_for(stage));
        if done != Some(UnitDone::Read { slot, unit, count }) {
            return Err(format!("unit read {done:?}"));
        }
        Ok(())
    }

    /// Reads the record that names the capture of Publish `p` and retries that Publish over it, which must settle the
    /// set as the model state `after` holds it. Then opens the tenure's suffix log over the settled record.
    ///
    /// The retry must store and return the successor of the version read from that record, and the opening a later one.
    fn acknowledge(
        &mut self,
        tenure: &mut Tenure<'_, '_>,
        p: i64,
        after: &State,
    ) -> Result<(), String> {
        let captured = self.captures.get_mut(&p).ok_or("ack of no capture")?;
        let read = tenure.host.read::<ShardRecord>(Key::Shard(shard()));
        let mut read = read.map_err(|error| format!("ack {error:?}"))?;
        let known = (Target::of(read.value()), tenure.read.value().checkpoint);
        if self.driver != Driver::AckDropped {
            if self.driver == Driver::RetryUnapplied {
                tenure.records.schedule(Arm::LostWrite);
            }
            let retried = publish(
                &mut tenure.host,
                &mut tenure.possible,
                &read,
                known,
                (&captured.proof, tenure.storage.capture_epoch()),
                &mut captured.stage,
            );
            let retried = retried.map_err(|error| format!("ack {error:?}"))?;
            let written = stored(&tenure.records).0;
            let wrote = Some(written) == read.version().next() && retried.version() == written;
            holds("ack: the retry writes no record", wrote)?;
            read = retried;
        }
        self.set_agrees(&tenure.possible, after)?;
        self.writes_agree(after)?;
        // The clock repeats one sample, so a block under an interval above 0 would never fall due.
        let bounds = SuffixBounds {
            limits: SuffixLimits {
                flush_ns: 0,
                ..suffix_bounds().limits
            },
            ..suffix_bounds()
        };
        let ahead = stored(&tenure.records).0;
        if self.driver == Driver::OpeningUnapplied {
            tenure.records.schedule(Arm::LostWrite);
        }
        let ends = LoadedEnds::cold(tenure.dev.pair(), read.value().active);
        let opened = open_loaded(
            &mut tenure.host,
            &mut tenure.possible,
            (read, known.0),
            (tenure.storage, &ends),
            bounds,
        );
        let (read, opened) = opened.0.map_err(|error| format!("suffix {error:?}"))?;
        if !opened {
            return Err("the suffix log stays closed".into());
        }
        let wrote = stored(&tenure.records).0 > ahead;
        holds("ack: the opening writes no record", wrote)?;
        tenure.read = read;
        self.wrote = true;
        Ok(())
    }

    /// Invalidates the object of model key `k`, which must remove its live entry and record a REMOVE of it in a block of
    /// its own, at the model's next position `at`. Slot service then runs, and the slot waits for that block. The block is
    /// sealed for the read of its record, which moves no compared value.
    fn invalidate(
        &mut self,
        tenure: &mut Tenure<'_, '_>,
        (k, at): (i64, i64),
    ) -> Result<(), String> {
        let key = object_key((self.names.object)(k));
        let ended = tenure.storage.invalidate(&key, 2, &mut budget());
        let ended = ended.map_err(|error| format!("invalidate {error:?}"))?;
        let mut fills = self.fills.iter().rev();
        let (&w, filled) = (fills.find(|(_, filled)| filled.key == k)).ok_or("no fill")?;
        let removed = ended.removed.map(|(removed, _)| removed);
        holds("invalidate: the removed entry", removed == Some(filled.id))?;
        let waits = tenure.serve() == 1;
        holds("invalidate: the slot does not wait for its block", waits)?;
        let mut unit = [0; IO_UNIT];
        let read = tenure.storage.with_suffix(|log| {
            log.seal();
            let lsn = log.take(&mut unit)?;
            log.failed(lsn);
            Some((lsn, log.durable()))
        });
        let read = read.map_err(|error| format!("suffix {error:?}"))?;
        let (lsn, durable) = read.ok_or("invalidate: no block waits")?;
        holds("invalidate: REMOVE already durable", durable <= lsn)?;
        let labelled = i64::try_from(lsn) == Ok(at);
        holds("invalidate: the REMOVE's position", labelled)?;
        let records = whole_block_records(&unit, self.session, lsn);
        let removal = invalidation_of(&self.named(filled));
        holds("invalidate: the REMOVE", records == Some(vec![removal]))?;
        self.invalidated = Some((filled.id, filled.unit));
        self.acked.insert(w);
        self.covered.insert(w);
        if self.driver == Driver::InvalidatedReturned {
            tenure.dev.persist_journal();
            tenure.dev.volume.certify_to(lsn + 1);
            tenure.serve();
        }
        Ok(())
    }

    /// Evicts one entry, which must be `live`, and binds model tombstone `id` to its removal record's block. Slot
    /// service then runs, and the slot waits for that block.
    fn evict(
        &mut self,
        tenure: &Tenure<'_, '_>,
        live: AllocationId,
        id: i64,
    ) -> Result<(), String> {
        let lsn = tenure.storage.with_suffix(|log| log.head());
        let lsn = lsn.map_err(|error| format!("evict {error:?}"))?;
        match tenure.evict()? {
            Some(Commit::Evicted { victim, .. }) if victim == live => {
                self.removals.insert(id, (victim, lsn));
                let waits = tenure.serve() == 1;
                holds("evict: the retired slot does not wait for its block", waits)
            }
            commit => Err(format!("evict {commit:?}")),
        }
    }

    /// The writes the store holds parked, in id order: each a Publish of a capture to this shard's record, under the
    /// capture's id, with the slot it names and its expected version against the stored one.
    fn parked(&self) -> Result<Vec<(i64, i64, Ordering)>, String> {
        let version = stored(&self.records).0;
        let store = self.records.0.borrow();
        let publish = |(key, write): &(Key, Write)| match write {
            Write::Exact { expect, value } if *key == Key::Shard(shard()) => {
                let record = ShardRecord::decode(value).ok()?;
                let slot = i64::from(record.checkpoint?.slot);
                Some((self.capture_of(&record)?, slot, expect.cmp(&version)))
            }
            _ => None,
        };
        let parked: Option<Vec<_>> = store.parked().iter().map(publish).collect();
        let mut parked = parked.ok_or("a parked write is no capture's Publish")?;
        parked.sort();
        Ok(parked)
    }

    /// The Publish id of the capture whose checkpoint and cut `record` names.
    fn capture_of(&self, record: &ShardRecord) -> Option<i64> {
        let mut captures = self.captures.iter();
        let names = |captured: &Captured| {
            let named = record.checkpoint == Some(captured.stage.named());
            named && record.cut == captured.proof.cut()
        };
        captures.find_map(|(id, captured)| names(captured).then_some(*id))
    }

    /// Compares what stands behind a step with the model state `st` and names the first component that differs.
    fn agree(&mut self, scene: &Scene<'_, '_>, st: &State) -> Result<(), String> {
        if self.unseen {
            return Ok(());
        }
        // The model counts an entry lost at a `recover` alone, whose state this function does not compare.
        holds("lost entries", st.lost.is_empty())?;
        self.compared += 1;
        let tenure = scene.tenure.as_ref();
        if let Some(tenure) = tenure {
            let certified = tenure.dev.volume.certified_to();
            self.tenure_agrees((tenure.storage, certified), &tenure.possible, st)?;
        }
        self.kept_agrees(tenure.map(|tenure| tenure.read.version()), st)?;
        if let Some(tenure) = tenure {
            self.removals_agree(tenure, st)?;
        }
        self.world_agrees(scene.world.as_ref(), scene.stands(), st)?;
        // Behind the others, so that a storage which differs is named by what differs in it.
        let ruled = self.invalidated.is_some() == self.ruled;
        holds("the REMOVE of an acknowledged INVALIDATE", ruled)
    }

    /// A serving tenure's `storage`, whose volume's certain end is `certified`, and the possibly named set of its
    /// Publishes against the model's. The storage holds
    /// the model's live entries, and the entries whose damaged payload unit a load does not read, which the model counts
    /// lost at its `recover`.
    fn tenure_agrees(
        &self,
        (storage, certified): (&Storage<TestPlatform>, u64),
        possible: &PossiblyNamed,
        st: &State,
    ) -> Result<(), String> {
        let resident = facts(storage).into_iter().enumerate();
        let resident: Vec<_> = resident.filter(|(_, fact)| fact.resident).collect();
        let live = st.live.iter().filter(|(_, w)| **w != 0);
        let live = live.map(|(k, w)| self.fills.get(w).filter(|filled| filled.key == *k));
        let lost = st.lost.iter().map(|w| self.fills.get(w));
        let live = live.chain(lost);
        let live = live.map(|filled| filled.map(|filled| (filled.id.slot_index(), filled.fact)));
        let mut live: Vec<_> = live.collect::<Option<_>>().ok_or("resident slots")?;
        live.sort_by_key(|(slot, _)| *slot);
        holds("resident slots", live == resident)?;
        self.set_agrees(possible, st)?;
        row_slots_agree(possible, st)?;
        self.extents_agree((storage, certified), st)
    }

    /// The store's records and the media's bytes against the model's. `known` is the version of the record that a
    /// serving tenure holds as its read.
    fn kept_agrees(&mut self, known: Option<Version>, st: &State) -> Result<(), String> {
        self.writes_agree(st)?;
        self.record_agrees(known, st)?;
        self.bytes_agree(st)?;
        let empty = |at: u16| {
            let page = page(&self.records, at);
            !page.saturated && page.entries.is_empty()
        };
        let mut pages = 0..stored(&self.records).1.pages.get();
        holds("coverage pages", self.names.paged || pages.all(empty))?;
        holds(
            "acknowledged and covered entries",
            st.acked == self.acked && st.covered == self.covered,
        )?;
        self.tombs_agree(st)
    }

    /// The stored shard record against the model's.
    fn record_agrees(&mut self, known: Option<Version>, st: &State) -> Result<(), String> {
        let (now, record) = stored(&self.records);
        let version = now.get();
        let slot = record.checkpoint.map_or(-1, |named| i64::from(named.slot));
        let cut = st.cuts.get(&st.named).map(|cut| cut.lsn);
        let (ver, before) = self.versions;
        let wrote = std::mem::take(&mut self.wrote);
        let rises = st.ver > ver || wrote;
        self.versions = (st.ver, version);
        holds("named slot", slot == st.named)?;
        holds("tenure", i64::from(record.attempts) - ATTEMPTS == st.ten)?;
        holds("cut", cut == i64::try_from(record.cut).ok())?;
        let moved = version.cmp(&before) == rises.cmp(&false);
        holds("record version", st.ver >= ver && moved)?;
        let known = known.is_none_or(|known| known.cmp(&now) == st.known.cmp(&st.ver));
        holds("known version", known)
    }

    /// The possibly named set against the model's.
    fn set_agrees(&self, possible: &PossiblyNamed, st: &State) -> Result<(), String> {
        let slots: BTreeSet<i64> = possible.slots().into_iter().map(i64::from).collect();
        holds("possible slots", slots == st.poss)?;
        holds(
            "pending Publishes",
            possible.pending_count() == st.pend.len(),
        )
    }

    /// The store's parked and committed Publishes against the model's.
    fn writes_agree(&self, st: &State) -> Result<(), String> {
        let inflight = st.inflight.iter();
        let inflight = inflight.map(|p| (p.id, p.slot, p.at.cmp(&st.ver)));
        let parked = self.parked()? == inflight.collect::<Vec<_>>();
        holds("parked Publishes", parked)?;
        let store = self.records.0.borrow();
        let committed = store.versions(&Key::Shard(shard())).iter();
        let committed = committed.filter_map(|item| {
            let record = ShardRecord::decode(&item.value).expect("a shard record");
            record.checkpoint.map(|_| self.capture_of(&record))
        });
        let committed: Option<BTreeSet<i64>> = committed.collect();
        holds(
            "committed Publishes",
            committed.as_ref() == Some(&st.committed),
        )
    }

    /// The payload units that no slot of `storage` holds against the model's free ones, less the unit of each entry the
    /// model counts lost: the model frees that unit, and a slot of the load holds it. Those a retired slot holds behind
    /// its durable removal record, whose block is not below the volume's certain end `certified`, against the model's
    /// quarantined ones.
    fn extents_agree(
        &self,
        (storage, certified): (&Storage<TestPlatform>, u64),
        st: &State,
    ) -> Result<(), String> {
        let mut extents = Vec::new();
        let unlisted = storage.held_extents_into(&mut extents);
        let held = extents.iter().map(|held| held.bytes.start / IO_UNIT as u64);
        let held: BTreeSet<u64> = held.collect();
        let owned = (self.fills.values()).filter(|filled| held.contains(&filled.fact.device_unit));
        let owned: BTreeSet<i64> = owned.map(|filled| filled.unit).collect();
        let lost = st.lost.iter().filter_map(|w| self.fills.get(w));
        let lost: BTreeSet<i64> = lost.map(|filled| filled.unit).collect();
        let unowned = (0..PAYLOADS).filter(|unit| !owned.contains(unit));
        let unowned: BTreeSet<i64> = unowned.collect();
        let durable = storage.with_suffix(|log| log.durable());
        let durable = durable.map_err(|error| format!("suffix {error:?}"))?;
        let waiting = self.removals.values().filter(|(victim, lsn)| {
            let state = storage.slot_state(SlotIndex(victim.slot_index()));
            let retired = state.is_some_and(|(state, _)| state == SlotState::Retired);
            retired && (certified..durable).contains(lsn)
        });
        let waiting: BTreeSet<i64> = (waiting)
            .filter_map(|(victim, _)| self.fills.values().find(|filled| filled.id == *victim))
            .map(|filled| filled.unit)
            .collect();
        let payloads =
            |units: &BTreeSet<i64>| -> BTreeSet<i64> { units.range(..PAYLOADS).copied().collect() };
        let [units, free] = payload_units(storage);
        let mut payload = prefix()..prefix() + units as u64;
        let fills = |held: &HeldExtent| {
            let mut fills = self.fills.values().filter(|f| f.id == held.holder);
            let at = fills.next().map(|f| f.fact.device_unit * IO_UNIT as u64);
            at.is_some_and(|at| held.bytes == (at..at + IO_UNIT as u64))
        };
        let listed = unlisted == Ok(0) && extents.len() == owned.len();
        holds("held extents", listed && extents.iter().all(fills))?;
        let left = &self.left;
        holds(
            "free bytes",
            free == (units - held.len() - left.len()) * IO_UNIT,
        )?;
        let freed = |unit: u64| units_free(storage, (unit - prefix(), 1));
        let apart =
            payload.all(|unit| freed(unit) != (held.contains(&unit) || left.contains(&unit)));
        holds("allocator's free units", apart && held.is_disjoint(left))?;
        let apart = st.free.is_disjoint(&st.quar);
        holds(
            "free payload units",
            apart && payloads(&st.free) == &unowned | &lost,
        )?;
        // The model quarantines the unit of an acknowledged INVALIDATE, whose slot here waits for its REMOVE's block.
        let mut quarantined = waiting.clone();
        if let Some((removed, unit)) = self.invalidated {
            let state = storage.slot_state(SlotIndex(removed.slot_index()));
            let retired = state.is_some_and(|(state, _)| state == SlotState::Retired);
            holds("quarantined payload units", retired)?;
            quarantined.insert(unit);
        }
        holds(
            "quarantined payload units",
            waiting.is_subset(&owned) && payloads(&st.quar) == quarantined,
        )
    }

    /// Each unit's bytes against the write the model says it holds.
    fn bytes_agree(&self, st: &State) -> Result<(), String> {
        let took = |unit: u64| self.fills.values().any(|f| f.fact.device_unit == unit);
        let mut payload = self.payload.clone();
        let blank = payload.all(|unit| took(unit) || self.blank(unit as u32));
        holds("unwritten payload units", blank)?;
        let write = |unit: i64| st.img[&unit];
        let journal = rows(SLOTS)[0];
        let payloads =
            (0..PAYLOADS).map(|unit| (unit, self.payload_reads(st, (unit, write(unit)))));
        let slots = (0..SLOTS).map(|slot| {
            let units = rows(slot);
            (units[0], self.rows_read(st, (slot, units.map(write))))
        });
        let blocks = (0..BLOCKS).map(|block| {
            let unit = journal + block as i64;
            (unit, self.block_reads(st, (block, write(unit))))
        });
        let differs = payloads
            .chain(slots)
            .chain(blocks)
            .find(|(_, reads)| !reads);
        differs.map_or(Ok(()), |(unit, _)| Err(format!("unit {unit}")))
    }

    /// The media bytes of device unit `unit`.
    fn unit(&self, unit: u32) -> Ref<'_, [u8]> {
        let at = unit as usize * IO_UNIT;
        Ref::map(self.media.borrow(), |media| &media[at..at + IO_UNIT])
    }

    /// Whether device unit `unit` holds the zero bytes of fresh media.
    fn blank(&self, unit: u32) -> bool {
        self.unit(unit).iter().all(|&byte| byte == 0)
    }

    /// Whether payload unit `unit` reads as the record of the model's write `w`, or no fill took it where `w` is 0, or
    /// it holds no record of its last fill where the model holds the unit damaged, a `w` of -1.
    fn payload_reads(&self, st: &State, (unit, w): (i64, i64)) -> bool {
        let whole = |filled: &Filled| {
            let (n, tag) = ((self.names.object)(filled.key), filled.id.record_tag());
            let bytes = self.unit(filled.fact.device_unit as u32);
            let record = (self.storage).record_payload(&bytes, tag, &filled.fact, self.session)?;
            Some(record == (object_key(n), METADATA, &content(n, first(n))[..]))
        };
        let Some(filled) = self.fills.get(&w) else {
            let mut fills = self.fills.values().rev();
            let last = fills.find(|filled| filled.unit == unit);
            return last.map_or(w == 0, |last| w == -1 && whole(last).is_none());
        };
        let write = st.write(w, ("payload", unit));
        let named = write.is_some_and(|write| write.key == filled.key && write.of == w);
        named && filled.unit == unit && whole(filled) == Some(true)
    }

    /// Whether slot `slot` holds the units of the capture that wrote the model's rows `ids`, with one entry for each row
    /// that names a payload, or reads as fresh media where both are 0.
    fn rows_read(&self, st: &State, (slot, ids): (u32, [i64; 2])) -> bool {
        let width = layout().slot_units;
        let first = FIRST_SLOT_UNIT as u32 + slot * width;
        if ids == [0, 0] {
            return (first..first + width).all(|unit| self.blank(unit));
        }
        let captured = ids[0].checked_add(2).and_then(|id| self.captures.get(&id));
        let captured = captured.filter(|captured| captured.stage.slot() == slot);
        let Some(captured) = captured.filter(|_| ids[1] == ids[0] + 1) else {
            return false;
        };
        let cut = st.cuts.get(&i64::from(slot));
        let sealed = |cut: &&Cut| u64::try_from(cut.lsn) == Ok(captured.proof.cut());
        let Some(cut) = cut.filter(sealed).filter(|cut| cut.ws == ids.into()) else {
            return false;
        };
        let mut staged = (first..).zip(&captured.units);
        if !staged.all(|(unit, bytes)| self.unit(unit)[..] == bytes[..]) {
            return false;
        }
        let checkpoint = (shard(), captured.stage.named());
        let entries = checkpoint_entries(self.storage, &self.media, checkpoint);
        let entry = |entry: &CaptureEntry| {
            let unit = u64::from(payload_unit(entry));
            let stamp = (entry.session, entry.version);
            (entry.key, unit, entry.allocation, stamp)
        };
        let mut named = BTreeSet::new();
        for ((k, id), unit) in KEYS.zip(ids).zip(rows(slot)) {
            let row = st.write(id, ("row", unit));
            let Some(row) = row.filter(|row| (row.key, row.lsn) == (k, cut.lsn)) else {
                return false;
            };
            match self.fills.get(&row.of) {
                Some(filled) if filled.key == k => {
                    let (key, fact) = (object_key((self.names.object)(k)), &filled.fact);
                    let stamp = (fact.session, fact.version);
                    named.insert((key, fact.device_unit, filled.id.record_tag(), stamp));
                }
                None if row.of == 0 => {}
                _ => return false,
            }
        }
        entries.iter().map(entry).collect::<BTreeSet<_>>() == named
    }

    /// Whether journal block `block` reads as the removal record that the model's tombstone `w` stands for, or as fresh
    /// media where `w` is 0.
    fn block_reads(&self, st: &State, (block, w): (u64, i64)) -> bool {
        let Some(&(_, lsn)) = self.removals.get(&w) else {
            return w == 0 && self.blank(block_unit(block));
        };
        let filled = st.meta.get(&w).and_then(|tomb| self.fills.get(&tomb.of));
        filled.is_some_and(|filled| {
            let bytes = self.unit(block_unit(lsn));
            let records = whole_block_records(&bytes, self.session, lsn);
            let removal = removal_of(&self.named(filled));
            lsn % BLOCKS == block && records == Some(vec![removal])
        })
    }

    /// The entry of `filled` as a removal record names it.
    fn named(&self, filled: &Filled) -> CaptureEntry {
        CaptureEntry {
            key: object_key((self.names.object)(filled.key)),
            allocation: filled.id.record_tag(),
            session: filled.fact.session,
            version: filled.fact.version,
            ..CaptureEntry::default()
        }
    }

    /// The model's record of each removal: the tombstone of the entry its eviction took, at its block's LSN.
    fn tombs_agree(&self, st: &State) -> Result<(), String> {
        for (t, (victim, lsn)) in &self.removals {
            let block = rows(SLOTS)[0] + (*lsn % BLOCKS) as i64;
            let named = st.write(*t, ("tomb", block)).is_some_and(|tomb| {
                let filled = self.fills.get(&tomb.of);
                let took = filled.is_some_and(|f| f.id == *victim && f.key == tomb.key);
                took && u64::try_from(tomb.lsn) == Ok(*lsn)
            });
            holds(&format!("removal record {t}"), named)?;
        }
        Ok(())
    }

    /// The tenure's suffix log against the model's journal: the next LSN, which is the head's successor while the open
    /// block holds a record, and each removal record as durable or pending.
    fn removals_agree(&self, tenure: &Tenure<'_, '_>, st: &State) -> Result<(), String> {
        let read = tenure.storage.with_suffix(|log| {
            let queued = log.queued();
            (
                log.head() + u64::from(queued.1 > 0),
                log.durable(),
                queued.0,
            )
        });
        let (next, durable, queued) = read.map_err(|error| format!("suffix {error:?}"))?;
        // The REMOVE of an acknowledged INVALIDATE takes the position that the model leaves where it was.
        let beside = usize::from(self.invalidated.is_some());
        let position = i64::try_from(next).map(|next| next - beside as i64) == Ok(st.lsn);
        holds("journal position", position)?;
        let recorded = self.removals.keys().eq(st.tombs.union(&st.pend_tomb));
        holds("removal records", recorded)?;
        for (t, (_, lsn)) in &self.removals {
            let held = [st.tombs.contains(t), st.pend_tomb.contains(t)];
            let agrees = held == [*lsn < durable, *lsn >= durable];
            holds(&format!("removal record {t}"), agrees)?;
        }
        // Each driven block holds one removal record.
        holds("pending blocks", queued == st.pend_tomb.len() + beside)
    }
}

/// The payload units of the volume of `storage`, and the payload bytes the allocator's ledger counts free.
fn payload_units(storage: &Storage<TestPlatform>) -> [usize; 2] {
    let report = storage.pool_report().expect("a live pool");
    let free = report.ledger.expect("a readable ledger").raw.free;
    let units = report.descriptor.geometry.payload_units();
    [units as usize, free]
}

/// The row slots the possibly named set holds quarantined, and those it holds in no way with the one a capture takes
/// next, against the model's row units.
fn row_slots_agree(possible: &PossiblyNamed, st: &State) -> Result<(), String> {
    let of = |units: &BTreeSet<i64>| -> BTreeSet<i64> {
        let row = PAYLOADS..rows(SLOTS)[0];
        units.iter().copied().filter(|u| row.contains(u)).collect()
    };
    let quarantined = possible.quarantined();
    let quar: BTreeSet<i64> = quarantined.iter().flat_map(|slot| rows(*slot)).collect();
    let held = possible.slots();
    let unheld = (0..SLOTS).filter(|slot| !held.contains(slot) && !quarantined.contains(slot));
    let unheld: Vec<u32> = unheld.collect();
    let free: BTreeSet<i64> = unheld.iter().flat_map(|slot| rows(*slot)).collect();
    holds("quarantined row slots", quar == of(&st.quar))?;
    let next = possible.free_slot() == unheld.first().copied();
    holds("free row slots", next && free == of(&st.free))
}

/// This model's half of a joint trace: the driver with its scene, whose coverage pages another driver fences, writes
/// and compares.
pub(super) struct Joined<'s, 'a> {
    replay: Replay<'s>,
    scene: Scene<'s, 'a>,
}

impl<'s, 'a> Joined<'s, 'a> {
    /// The first tenure over `storage`, whose shard record stands in [`records`](Self::records) with no page fenced.
    pub(super) fn new(
        storage: &'s Storage<TestPlatform>,
        buffers: &'a BufferArena<TestPlatform>,
        (driver, names): (Driver, Names),
    ) -> Self {
        let tenure = Tenure::new(storage, buffers);
        let replay = Replay::new(driver, names, &tenure);
        let scene = Scene::new(tenure, names.paged);
        Self { replay, scene }
    }

    pub(super) fn records(&self) -> &Shared {
        &self.replay.records
    }

    /// The count of the states that this replay compared with the world.
    pub(super) fn compared(&self) -> usize {
        self.replay.compared
    }

    /// Compares the initial state, or a state that no step of this model reached.
    pub(super) fn agree(&mut self, st: &State) -> Result<(), String> {
        self.replay.agree(&self.scene, st)
    }

    /// Takes `step`, which is neither a takeover nor a recovery, and compares. `ruled` says whether the REMOVE of an
    /// acknowledged INVALIDATE stands beside the model at the state it leads to. An `applyId` and an `ackId` take the one
    /// Publish that waits for it, whatever id they name.
    pub(super) fn take(
        &mut self,
        step: Step,
        (before, after): (&State, &State),
        ruled: bool,
    ) -> Result<(), String> {
        let sole = |waiting: &BTreeSet<Pub>| waiting.first().map_or(0, |waits| waits.id);
        let step = match step {
            Step::Apply(_) => Step::Apply(sole(&before.inflight)),
            Step::Ack(_) => Step::Ack(sole(&before.pend)),
            step => step,
        };
        let states = (before, after, true);
        self.replay.act(&mut self.scene, step, states)?;
        self.replay.ruled = ruled;
        self.agree(after)
    }

    /// The takeover through its page fences, over the store that `open` gives. It compares `after`, the state that the
    /// `takeover` leads to, ahead of the preempt.
    pub(super) fn take_over<S: Store>(
        &mut self,
        after: &State,
        open: impl FnOnce(&World) -> S,
    ) -> Result<(), String> {
        self.replay.take_over(&mut self.scene, after, true, open)
    }

    /// The fencing that the takeover returned.
    pub(super) fn fencing(&self) -> Result<&Fencing, String> {
        self.scene
            .fencing()
            .ok_or_else(|| "no takeover stands".into())
    }

    /// The recovery, compared with `after`, and then what `behind` returns over the tenure as it serves.
    pub(super) fn recover<T>(
        &mut self,
        after: &State,
        behind: impl FnOnce(&mut Serving<'_>) -> T,
    ) -> Result<T, String> {
        self.replay.recover(&mut self.scene, after, behind)
    }
}

/// The action a recipe entry names.
fn action(entry: &str) -> &str {
    entry.split('(').next().unwrap_or(entry)
}

/// Replays `json`, the trace of `run` or an altered copy of it, under `driver`, and returns the actions its steps take,
/// or the first disagreement with the index of its state. A failure of a takeover's call behind its preempt carries the
/// index of the `takeover`. It first holds the recipe to the lengths of the trace and of
/// `run` and each entry's action to the one Quint recorded for its state, and at the end that each state was compared.
/// That a recipe is the one of the run's name is held by the tools crate's binding of the committed traces alone.
fn replay(run: &Run, json: &str, driver: Driver) -> Result<Vec<String>, String> {
    let Trace { states, meta } = replay_trace::opened::<i64>(json, MODEL, "preserve")?;
    let recipe = meta["recipe"].as_array().ok_or("fixture recipe")?;
    let recipe: Option<Vec<&str>> = recipe.iter().map(Value::as_str).collect();
    let recipe = recipe.ok_or("fixture recipe")?;
    holds("fixture recipe", states.len() == recipe.len() + 1)?;
    holds("fixture length", recipe.len() == run.steps)?;
    let at = |i: usize| move |error: String| format!("state {i}: {error}");
    for (i, entry) in (1..).zip(&recipe) {
        holds("recipe", states[i]["mbt::actionTaken"] == action(entry)).map_err(at(i))?;
    }
    let (storage, buffers) = (tenure_storage(1), arena_with(4, 9));
    let mut scene = Scene::new(Tenure::new(&storage, &buffers), NAMES.paged);
    let mut replay = Replay::new(driver, NAMES, scene.first()?);
    let mut before = State::read(&states[0], &NAMES).map_err(at(0))?;
    replay.agree(&scene, &before).map_err(at(0))?;
    for (i, entry) in (1..).zip(&recipe) {
        let step = Step::parse(entry).ok_or_else(|| at(i)("recipe".into()))?;
        let after = State::read(&states[i], &NAMES).map_err(at(i))?;
        let fenced = (recipe.get(i)).is_some_and(|next| action(next) == "fence");
        (replay.act(&mut scene, step, (&before, &after, fenced))).map_err(at(i))?;
        // A takeover compares its state ahead of its preempt, and a recovery while the successor serves.
        if !matches!(step, Step::Takeover | Step::Recover) {
            replay.agree(&scene, &after).map_err(at(i))?;
        }
        before = after;
    }
    holds("compared states", replay.compared == states.len())?;
    Ok(recipe.iter().map(|entry| action(entry).into()).collect())
}

/// Each committed trace, each of another run, agrees with the code at its initial state and after each of its steps,
/// which [`TAKEN`] counts by action: the first tenure to its loss, each successor's takeover and fence, and the last
/// successor's recovery. The last capture of `slotsExhausted`, the one run with no loss, is refused.
#[test]
fn committed_preserve_traces_replay() {
    let mut counts = BTreeMap::new();
    for run in &RUNS {
        let taken = replay(run, run.json, Driver::Faithful)
            .unwrap_or_else(|error| panic!("{}: {error}", run.name));
        for action in taken {
            *counts.entry(action).or_insert(0) += 1;
        }
    }
    let counts: Vec<(&str, usize)> = counts.iter().map(|(a, n)| (a.as_str(), *n)).collect();
    assert_eq!(counts, TAKEN);
    let names: BTreeSet<&str> = RUNS.iter().map(|run| run.name).collect();
    assert_eq!(names.len(), RUNS.len());
}

fn run(name: &str) -> &'static Run {
    RUNS.iter().find(|run| run.name == name).unwrap()
}

/// The disagreement of the trace of run `name` with `edit` applied to it.
fn failure(name: &str, edit: impl FnOnce(&mut Value)) -> String {
    let run = run(name);
    let json = replay_trace::edited(run.json, edit);
    replay(run, &json, Driver::Faithful).unwrap_err()
}

/// The member `name` of the model's `st` in state `i` of a trace as Quint wrote it.
fn st<'v>(trace: &'v mut Value, i: usize, name: &str) -> &'v mut Value {
    &mut trace["states"][i][ST][name]
}

/// The value the map `name` of state `i` holds under the number `key`.
fn at<'v>(trace: &'v mut Value, i: usize, (name, key): (&str, i64)) -> &'v mut Value {
    let rows = st(trace, i, name)["#map"].as_array_mut().unwrap();
    let row = rows.iter_mut().find(|row| row[0] == int(key)).unwrap();
    &mut row[1]
}

pub(super) fn int(value: i64) -> Value {
    serde_json::json!({ "#bigint": value.to_string() })
}

pub(super) fn set(members: &[i64]) -> Value {
    let members: Vec<Value> = members.iter().copied().map(int).collect();
    serde_json::json!({ "#set": members })
}

/// A slot that returned at its removal's durable block would leave no slot that waits, where the model holds the unit
/// in quarantine.
#[test]
fn a_driver_that_certifies_each_durable_block_fails_at_the_tombstone_s_completion() {
    let run = run("tombCompleted");
    assert_eq!(
        replay(run, run.json, Driver::DurableCertified).unwrap_err(),
        "state 7: tombDone: the retired slot does not wait for a certified end"
    );
}

/// A driver that never retries a Publish whose reply was lost leaves it pending behind the store's commit, and one that
/// leaves either of a stage's two units unread has its Publish refused.
#[test]
fn a_driver_that_drops_an_acknowledgment_or_a_read_back_fails_at_that_state() {
    let run = run("warmTakeover");
    for (driver, error) in [
        (Driver::AckDropped, "state 5: pending Publishes"),
        (
            Driver::ReadBackDropped(0),
            "state 3: publish Err(Unverified)",
        ),
        (
            Driver::ReadBackDropped(1),
            "state 3: publish Err(Unverified)",
        ),
    ] {
        assert_eq!(replay(run, run.json, driver).unwrap_err(), error);
    }
}

/// A driver that leaves out the storage's part of one step fails at that step's state. Where it compares no state from
/// there up to the `recover`, the recovery shows what is missing: a removal record that never landed gives its entry
/// back, a unit that was never damaged serves its entry, and a takeover that stopped ahead of its preempt gives no
/// session to attach under. A damage that its repair undoes leaves nothing to see there, so the states that nothing
/// compared fail the run.
#[test]
fn a_driver_that_drops_a_tomb_done_a_corrupt_or_a_preempt_fails_there_and_at_the_recover() {
    for (name, action, there, recover) in [
        (
            "tombCompleted",
            "tombDone",
            "state 7: quarantined payload units",
            "state 11: recovered entries, {0, 1} read",
        ),
        (
            "faultLocal",
            "corrupt",
            "state 6: unit 1",
            "state 10: recovered entries, {0, 1} read",
        ),
        (
            "faultRepaired",
            "corrupt",
            "state 6: unit 1",
            "compared states",
        ),
        (
            "warmTakeover",
            "fence",
            "state 8: phase",
            "state 9: recover: no session to attach under",
        ),
    ] {
        let run = run(name);
        for (unseen, error) in [(false, there), (true, recover)] {
            let driver = Driver::Dropped { action, unseen };
            assert_eq!(replay(run, run.json, driver).unwrap_err(), error);
        }
    }
}

/// The store double acknowledges the `ackId` retry, or the opening's write behind it, while retaining the prior record.
#[test]
fn a_retry_that_the_store_never_applies_fails_at_its_ack() {
    let run = run("warmTakeover");
    for (driver, error) in [
        (
            Driver::RetryUnapplied,
            "state 5: ack: the retry writes no record",
        ),
        (
            Driver::OpeningUnapplied,
            "state 5: ack: the opening writes no record",
        ),
    ] {
        assert_eq!(replay(run, run.json, driver).unwrap_err(), error);
    }
}

/// The registration of the successor that `chainABC` stops ahead of its preempt ends by no step of the model or the
/// code. The next completed takeover misses it, whether it ended ahead of that takeover's own reading or behind it.
#[test]
fn a_registration_that_ends_by_no_step_fails_at_the_next_takeover() {
    let run = run("chainABC");
    for inside in [false, true] {
        let replayed = replay(run, run.json, Driver::StoppedEnded { inside });
        assert_eq!(replayed.unwrap_err(), "state 8: registrants");
    }
}

/// Under the standing defect that takes a write of unknown outcome out of the possibly named set, the set lacks the slot
/// a parked Publish names.
#[test]
fn a_publish_that_abandons_its_unknown_write_fails_at_the_possible_slots() {
    let run = run("slotsExhausted");
    PLANT.set(Some(Plant::AbandonUnknown));
    let replayed = replay(run, run.json, Driver::Faithful);
    PLANT.set(None);
    assert_eq!(replayed.unwrap_err(), "state 2: possible slots");
}

/// Under the standing defect of the delta replay that applies no removal record, a load installs the entry whose record
/// landed, and under the one of the warm load that skips the hold of the restored extents, the allocator holds them
/// free.
#[test]
fn a_load_under_a_standing_defect_fails_at_the_recover() {
    DELTA_REPLAY_PLANT.set(Some(DeltaReplayPlant::NoExclusion));
    let run = run("tombLanded");
    let replayed = replay(run, run.json, Driver::Faithful);
    DELTA_REPLAY_PLANT.set(None);
    let error = "state 11: recovered entries, {0, 1} read";
    assert_eq!(replayed.unwrap_err(), error);
    HOLD_SKIPS_RESTORE.set(true);
    let replayed = replay(run, run.json, Driver::Faithful);
    HOLD_SKIPS_RESTORE.set(false);
    assert_eq!(replayed.unwrap_err(), "state 11: free bytes");
}

/// Each edit to a recorded state, made alone, fails its trace at that state on the component the row names.
#[test]
fn an_altered_preserve_trace_fails_at_the_state_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(&str, &str, Edit); 83] = [
        ("warmTakeover", "state 1: resident slots", |trace| {
            *at(trace, 1, ("live", 0)) = int(0);
        }),
        ("tombLost", "state 6: resident slots", |trace| {
            *at(trace, 6, ("live", 0)) = int(1);
        }),
        ("warmTakeover", "state 1: lost entries", |trace| {
            *at(trace, 1, ("live", 0)) = int(0);
            *st(trace, 1, "lost") = set(&[1]);
            *st(trace, 1, "free") = set(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
        }),
        ("warmTakeover", "state 3: possible slots", |trace| {
            *st(trace, 3, "poss") = set(&[]);
        }),
        ("warmTakeover", "state 4: pending Publishes", |trace| {
            *st(trace, 4, "pend") = set(&[]);
        }),
        ("warmTakeover", "state 3: parked Publishes", |trace| {
            *st(trace, 3, "inflight") = set(&[]);
        }),
        ("slotsExhausted", "state 2: parked Publishes", |trace| {
            st(trace, 2, "inflight")["#set"][0]["slot"] = int(1);
        }),
        ("slotsExhausted", "state 2: parked Publishes", |trace| {
            st(trace, 2, "inflight")["#set"][0]["at"] = int(-1);
        }),
        ("warmTakeover", "state 4: committed Publishes", |trace| {
            *st(trace, 4, "committed") = set(&[]);
        }),
        ("warmTakeover", "state 3: quarantined row slots", |trace| {
            *st(trace, 3, "quar") = set(&[5]);
        }),
        ("warmTakeover", "state 3: free row slots", |trace| {
            *st(trace, 3, "free") = set(&[2, 3, 5, 6, 7, 8, 9, 10]);
        }),
        ("warmTakeover", "state 1: free row slots", |trace| {
            *st(trace, 1, "free") = set(&[1, 2, 3, 4, 6, 7, 8, 9, 10]);
        }),
        ("warmTakeover", "state 4: named slot", |trace| {
            *st(trace, 4, "named") = int(-1);
        }),
        ("warmTakeover", "state 1: tenure", |trace| {
            *st(trace, 1, "ten") = int(2);
        }),
        ("warmTakeover", "state 4: cut", |trace| {
            at(trace, 4, ("cuts", 0))["lsn"] = int(1);
        }),
        ("warmTakeover", "state 5: record version", |trace| {
            *st(trace, 5, "ver") = int(0);
        }),
        ("warmTakeover", "state 1: record version", |trace| {
            *st(trace, 1, "ver") = int(1);
        }),
        ("warmTakeover", "state 5: known version", |trace| {
            *st(trace, 5, "known") = int(0);
        }),
        ("warmTakeover", "state 1: free payload units", |trace| {
            *st(trace, 1, "free") = set(&[1, 3, 4, 5, 6, 7, 8, 9, 10]);
        }),
        ("tombLost", "state 6: quarantined payload units", |trace| {
            *st(trace, 6, "quar") = set(&[0]);
        }),
        (
            "tombCompleted",
            "state 7: quarantined payload units",
            |trace| {
                *st(trace, 7, "quar") = set(&[]);
            },
        ),
        ("warmTakeover", "state 1: unit 0", |trace| {
            *at(trace, 1, ("img", 0)) = int(0);
        }),
        ("warmTakeover", "state 1: unit 0", |trace| {
            at(trace, 1, ("meta", 1))["key"] = int(1);
        }),
        ("warmTakeover", "state 5: unit 0", |trace| {
            at(trace, 5, ("meta", 1))["kind"] = "row".into();
        }),
        ("warmTakeover", "state 5: unit 0", |trace| {
            at(trace, 5, ("meta", 1))["unit"] = int(2);
        }),
        ("warmTakeover", "state 5: unit 0", |trace| {
            at(trace, 5, ("meta", 1))["ref"] = int(2);
        }),
        ("warmTakeover", "state 3: unit 3", |trace| {
            *at(trace, 3, ("img", 4)) = int(0);
        }),
        ("warmTakeover", "state 3: unit 3", |trace| {
            *at(trace, 3, ("img", 3)) = int(0);
            *at(trace, 3, ("img", 4)) = int(0);
        }),
        ("warmTakeover", "state 3: unit 3", |trace| {
            at(trace, 3, ("meta", 3))["key"] = int(1);
        }),
        ("warmTakeover", "state 3: unit 3", |trace| {
            at(trace, 3, ("meta", 3))["lsn"] = int(1);
        }),
        ("warmTakeover", "state 3: unit 3", |trace| {
            at(trace, 3, ("meta", 3))["kind"] = "payload".into();
        }),
        ("warmTakeover", "state 3: unit 3", |trace| {
            at(trace, 3, ("meta", 3))["unit"] = int(5);
        }),
        ("tombCompleted", "state 7: free payload units", |trace| {
            *st(trace, 7, "free") = set(&[0, 2, 5, 6, 7, 8, 10]);
        }),
        ("tombLost", "state 6: removal record 6", |trace| {
            *st(trace, 6, "tombs") = set(&[6]);
        }),
        ("warmTakeover", "state 3: unit 3", |trace| {
            at(trace, 3, ("cuts", 0))["lsn"] = int(1);
            at(trace, 3, ("meta", 3))["lsn"] = int(1);
            at(trace, 3, ("meta", 4))["lsn"] = int(1);
        }),
        ("warmTakeover", "state 3: unit 3", |trace| {
            at(trace, 3, ("cuts", 0))["lsn"] = int(1);
        }),
        ("warmTakeover", "state 3: unit 3", |trace| {
            at(trace, 3, ("cuts", 0))["ws"] = set(&[3]);
        }),
        ("warmTakeover", "state 3: unit 3", |trace| {
            at(trace, 3, ("meta", 4))["ref"] = int(0);
        }),
        ("tombCompleted", "state 7: unit 9", |trace| {
            *at(trace, 7, ("img", 9)) = int(0);
        }),
        ("tombCompleted", "state 7: unit 9", |trace| {
            at(trace, 7, ("meta", 6))["ref"] = int(2);
        }),
        ("tombLost", "state 6: removal record 6", |trace| {
            at(trace, 6, ("meta", 6))["lsn"] = int(1);
        }),
        ("tombLost", "state 6: removal record 6", |trace| {
            at(trace, 6, ("meta", 6))["ref"] = int(2);
        }),
        ("tombLost", "state 6: removal record 6", |trace| {
            at(trace, 6, ("meta", 6))["kind"] = "row".into();
        }),
        ("tombLost", "state 6: removal record 6", |trace| {
            at(trace, 6, ("meta", 6))["key"] = int(1);
        }),
        ("tombLost", "state 6: removal record 6", |trace| {
            at(trace, 6, ("meta", 6))["unit"] = int(10);
        }),
        ("tombLost", "state 6: journal position", |trace| {
            *st(trace, 6, "lsn") = int(0);
        }),
        ("tombLost", "state 6: removal records", |trace| {
            *st(trace, 6, "pendTomb") = set(&[]);
        }),
        ("tombCompleted", "state 7: removal record 6", |trace| {
            *st(trace, 7, "tombs") = set(&[]);
            *st(trace, 7, "pendTomb") = set(&[6]);
        }),
        ("tombCompleted", "state 7: removal record 6", |trace| {
            *st(trace, 7, "pendTomb") = set(&[6]);
        }),
        (
            "warmTakeover",
            "state 1: acknowledged and covered entries",
            |trace| {
                *st(trace, 1, "acked") = set(&[1]);
            },
        ),
        (
            "warmTakeover",
            "state 1: acknowledged and covered entries",
            |trace| {
                *st(trace, 1, "covered") = set(&[1]);
            },
        ),
        ("faultLocal", "state 6: unit 1", |trace| {
            *at(trace, 6, ("img", 1)) = int(2);
        }),
        ("faultLocal", "state 6: damage rows", |trace| {
            *st(trace, 6, "corrupted") = set(&[]);
        }),
        ("faultRepaired", "state 7: damage rows", |trace| {
            *st(trace, 7, "corrupted") = set(&[1]);
        }),
        ("tombLanded", "state 7: unit 9", |trace| {
            *at(trace, 7, ("img", 9)) = int(0);
        }),
        ("warmTakeover", "state 6: phase", |trace| {
            *st(trace, 6, "phase") = "serving".into();
        }),
        ("warmTakeover", "state 7: phase", |trace| {
            *st(trace, 7, "phase") = "fenced".into();
        }),
        ("warmTakeover", "state 8: phase", |trace| {
            *st(trace, 8, "phase") = "bumped".into();
        }),
        ("fencedCrash", "state 9: phase", |trace| {
            *st(trace, 9, "phase") = "fenced".into();
        }),
        ("warmTakeover", "state 7: record version", |trace| {
            *st(trace, 7, "ver") = int(1);
        }),
        ("chainABC", "state 8: tenure", |trace| {
            *st(trace, 8, "ten") = int(2);
        }),
        ("warmTakeover", "state 8: named slot", |trace| {
            *st(trace, 8, "named") = int(1);
        }),
        ("tombLost", "state 9: unit 9", |trace| {
            *at(trace, 9, ("img", 9)) = int(6);
        }),
        (
            "warmTakeover",
            "state 8: acknowledged and covered entries",
            |trace| {
                *st(trace, 8, "acked") = set(&[1]);
            },
        ),
        (
            "faultLocal",
            "state 10: recovered entries, {0} read",
            |trace| {
                *st(trace, 10, "recovered") = set(&[1, 2]);
            },
        ),
        ("faultLocal", "state 10: lost entries, {1} fail", |trace| {
            *st(trace, 10, "lost") = set(&[]);
        }),
        ("faultLocal", "state 10: lost entries, {1} fail", |trace| {
            at(trace, 10, ("meta", 2))["key"] = int(0);
        }),
        (
            "faultLocal",
            "state 10: keys and units of the model",
            |trace| {
                let live = st(trace, 10, "live")["#map"].as_array_mut().unwrap();
                live.retain(|row| row[0] != int(1));
            },
        ),
        (
            "warmTakeover",
            "state 9: keys and units of the model",
            |trace| {
                let free = st(trace, 9, "free")["#set"].as_array_mut().unwrap();
                free.push(int(11));
            },
        ),
        ("tombLost", "state 10: resident slots", |trace| {
            *at(trace, 10, ("live", 0)) = int(0);
        }),
        ("warmTakeover", "state 9: possible slots", |trace| {
            *st(trace, 9, "poss") = set(&[0, 1]);
        }),
        ("warmTakeover", "state 9: pending Publishes", |trace| {
            let publish = serde_json::json!({ "id": int(5), "slot": int(0), "at": int(0) });
            *st(trace, 9, "pend") = serde_json::json!({ "#set": [publish] });
        }),
        ("warmTakeover", "state 9: quarantined row slots", |trace| {
            *st(trace, 9, "quar") = set(&[5, 6]);
        }),
        ("warmTakeover", "state 9: free row slots", |trace| {
            *st(trace, 9, "free") = set(&[2, 5, 6, 9, 10]);
        }),
        ("faultLocal", "state 10: free payload units", |trace| {
            *st(trace, 10, "free") = set(&[2, 5, 6, 7, 8, 9, 10]);
        }),
        ("tombCompleted", "state 11: free payload units", |trace| {
            *st(trace, 11, "free") = set(&[2, 5, 6, 7, 8, 10]);
        }),
        ("warmTakeover", "state 9: damage rows", |trace| {
            *st(trace, 9, "corrupted") = set(&[3]);
        }),
        ("tombLost", "state 9: removal record 6", |trace| {
            at(trace, 9, ("meta", 6))["lsn"] = int(1);
        }),
        ("warmTakeover", "state 9: known version", |trace| {
            *st(trace, 9, "known") = int(1);
        }),
        ("tombLanded", "state 11: removal records", |trace| {
            *st(trace, 11, "tombs") = set(&[]);
        }),
        ("tombLost", "state 10: removal records", |trace| {
            *st(trace, 10, "pendTomb") = set(&[6]);
        }),
        (
            "slotsExhausted",
            "state 5: capture Err(NoFreeCheckpointSlot)",
            |trace| {
                trace["states"][5][EV] = "capture".into();
            },
        ),
        ("warmTakeover", "state 3: capture event", |trace| {
            trace["states"][3][EV] = Value::Null;
        }),
    ];
    for (name, error, edit) in rows {
        assert_eq!(failure(name, edit), error, "{name}");
    }
}

/// A trace of another model text, one whose states are not one more than its recorded steps or its recipe's entries, one
/// of another length than its run's, and one that records another action than its recipe's, also behind the loss, are
/// refused by name, as is an entry whose arguments do not read or name a key the model lacks and a state whose map
/// holds a key twice. A recipe entry that names its recorded action with another key, Publish, tombstone or unit of the
/// model reaches the driver and fails at that step.
#[test]
fn a_preserve_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    fn recipe(trace: &mut Value, at: usize) -> &mut Value {
        &mut trace["#meta"]["preserve"]["recipe"][at]
    }
    type Edit = fn(&mut Value);
    let rows: [(&str, Edit); 15] = [
        ("fixture model digest", |trace| {
            trace["#meta"]["preserve"]["model_sha256"] = "stale".into();
        }),
        ("fixture length", |trace| {
            trace["states"].as_array_mut().unwrap().pop();
        }),
        ("fixture length", |trace| {
            trace["#meta"]["preserve"]["steps"] = 10.into();
        }),
        ("fixture recipe", |trace| {
            let recipe = &mut trace["#meta"]["preserve"]["recipe"];
            recipe.as_array_mut().unwrap().pop();
        }),
        ("state 3: recipe", |trace| {
            *recipe(trace, 2) = "barrier".into();
        }),
        ("state 8: recipe", |trace| {
            trace["states"][8]["mbt::actionTaken"] = "takeover".into();
        }),
        ("state 6: recipe", |trace| {
            *recipe(trace, 5) = "drop(0, \"expire\")".into();
        }),
        ("state 1: resident slots", |trace| {
            *recipe(trace, 0) = "fill(1)".into();
        }),
        ("fixture length", |trace| {
            trace["states"].as_array_mut().unwrap().truncate(4);
            let record = &mut trace["#meta"]["preserve"];
            record["recipe"].as_array_mut().unwrap().truncate(3);
            record["steps"] = 3.into();
        }),
        ("fixture recipe", |trace| {
            *recipe(trace, 8) = Value::Null;
        }),
        ("state 1: recipe", |trace| {
            *recipe(trace, 0) = "fill(256)".into();
        }),
        ("state 1: model state: live holds a key twice", |trace| {
            let rows = st(trace, 1, "live")["#map"].as_array_mut().unwrap();
            rows.push(rows[0].clone());
        }),
        ("state 3: recipe", |trace| {
            *recipe(trace, 2) = "capture(0)".into();
        }),
        (
            "state 4: apply of a Publish that is not the one parked write",
            |trace| {
                *recipe(trace, 3) = "applyId(4)".into();
            },
        ),
        ("state 7: no removal is recorded", |trace| {
            *recipe(trace, 6) = "tombDone(5)".into();
        }),
    ];
    for (error, edit) in rows {
        assert_eq!(failure("tombCompleted", edit), error);
    }
    let unfilled = failure("faultLocal", |trace| {
        *recipe(trace, 5) = "corrupt(2)".into();
    });
    assert_eq!(unfilled, "state 6: damage of a unit that no fill took");
}

/// Quint makes each recipe's trace again; the committed fixture must equal it byte for byte, so the workspace replay of
/// the committed fixtures replays the model's traces. The run reports the steps the replay drives.
#[test]
#[ignore = "generated preserve traces; the quint lane runs it with Quint on PATH"]
fn generated_preserve_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    let traces = ReplayScratch::tool("preserve", "preserve_fixtures", &[]);
    let mut steps = 0;
    for run in &RUNS {
        let generated = traces.trace(run.name);
        assert!(
            generated == run.json,
            "{}: the committed trace differs from the model's",
            run.name
        );
        let taken = replay(run, &generated, Driver::Faithful);
        steps += taken
            .unwrap_or_else(|error| panic!("{}: {error}", run.name))
            .len();
    }
    println!(
        "core replay: traces={} actions={steps} agreement=all",
        RUNS.len()
    );
}
