//! Replays the preservation model's committed traces against the first tenure of a takeover history.
//!
//! Each trace under `preserve_replay_fixtures` is one run of the preservation family, its recipe as the unchanged
//! `quint/preserve.qnt` takes it: nine traces of 89 steps. The replay drives each trace from its initial state up to
//! its first step of a kind the table below leaves out, 49 steps together, and compares the tenure, its store and its
//! media with the trace's state at the initial state and after each of those steps. [`RUNS`] names, for each trace, the
//! steps driven and the action it stops at. `slotsExhausted` is driven to its last state.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `fill(k)` | a reservation for the key's object, its record streamed through the volume, and its publication |
//! | `capture` | the pass's start and walk, the stage, each unit's write and read-back, and `checkpoint::publish`, whose store request the store double parks with an unknown reply |
//! | `applyId(p)` | the store double's release of its one parked write, which must be that Publish |
//! | `ackId(p)` | a read of the shard record and the retry of that Publish, whose acknowledged write settles the set |
//! | `drop(k, "evict")` | `Storage::evict_step`, which must take the key's entry, then slot service |
//! | `tombDone(t)` | volume ticks until the log's durable prefix passes the removal record's block, then slot service, under which the slot waits on |
//!
//! The tenure attaches cold over fresh media and publishes through a store double whose shard record names it owner and
//! names no checkpoint, the model's start. A minted publication proof makes the tenure's suffix required, so behind the
//! acknowledged Publish the driver opens the log through `checkpoint::open_suffix`, one store write with no model step,
//! and the retry that acknowledges a Publish is a second one. The fixture's clock repeats one sample, so the log opens
//! with a flush interval of 0, and a removal record's block is due at once.
//!
//! # What is compared
//!
//! - The resident slots, each by its index and the slot facts read behind its fill.
//! - The stored record: the slot it names, its tenure under an offset of three attempts, its cut, and its version as an
//!   order: it rises at a step where the model's rises or where the driver makes the two writes above, and at no other.
//!   The read the tenure holds stands to that version as the model's known version does.
//!   An `ackId` retry stores and returns the successor of the version it read.
//! - The possible slots, and the Publishes the set holds pending, by their count, also between the retry and the log's
//!   opening.
//! - The parked writes, each by the capture whose Publish it is, its slot and its expected version against the stored
//!   one, and the captures the store's versions name, which are the committed Publishes.
//! - The free and the quarantined row slots with the lowest free one, and the free and the quarantined payload units,
//!   by the units their fills took. A payload unit that no slot holds is free. One is quarantined while a retired slot
//!   holds it whose removal record's block is durable and not below the volume's certified end: the slot waits for a
//!   certified end past that block, which no driven step writes. The volume's units that no slot holds are the
//!   allocator's free set.
//! - Bytes. A payload unit reads as its fill's record, and each payload unit of the volume that no fill took holds the
//!   zero bytes of fresh media. The units a capture staged hold their staged bytes, which decode to one entry for each
//!   of the model's two rows that names a payload. Each of the region's first two blocks holds zero bytes until the
//!   model writes it and reads as the removal of its entry from then on. A slot the model never wrote holds zero bytes
//!   in its three units. The region's other blocks and the third unit of a written slot are not read.
//! - The model's record of each payload, row and tombstone write that a unit holds or a removal names, and the cut of
//!   each written slot, by the LSN its pass sealed and its two row writes.
//! - Each removal record as durable or pending, by its block's LSN against the log's durable prefix and by the count of
//!   queued blocks, with the entry the eviction returned. The record itself is read once its block has landed. The
//!   journal's next position is the log's head, plus one while its open block holds a record. The removal's slot
//!   waits under slot service behind `drop` and behind `tombDone`.
//! - The coverage pages, which are empty and unsaturated: no driven step commits or acknowledges an invalidation.
//! - A refused capture, by the start's refusal for want of a free slot.
//!
//! A model payload unit stands for the extent its fill took, and a model row unit for the row its key has in the slot's
//! one data unit: the code packs the rows of a cut, where the model gives each a unit of its own. The model's
//! `phase`, `srv`, `att`, `own`, its ghosts, the store's restoration and the LSN of a payload's write are compared
//! nowhere, `ev` tells a refused capture alone, and `nextW` names the write a step issues. No driven step refuses a fill
//! or an eviction, removes an entry by an invalidation or an expiry, drops a slot from the possible set or moves the
//! tenure.

// These tests build in the library's target, where the Quint lane runs the generated replay by name.
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::{BODY, METADATA, content, first, suffix_bounds};
use crate::failover::records::{FIRST_SLOT_UNIT, Record, ShardRecord};
use crate::failover::retire::Target;
use crate::index::ShardIndex;
use crate::replay_trace::{self, Trace};
use crate::storage::checkpoint::tests::open_suffix;
use crate::storage::checkpoint::{
    Checkpoint, CutIntact, PLANT, Plant, StagedCheckpoint, SuffixBounds, SuffixLimits,
    WriteRefused, publish,
};
use crate::storage::lenses::{HeldExtent, SlotFact};
use crate::storage::owner_fixture::{Commit, TestPlatform, reserve_at, units_free};
use crate::storage::record::Crc32c;
use crate::storage::store::sim::Arm;
use crate::storage::store::{Key, Outcome, StoreError, Write};
use crate::storage::store_tests::{page, shard, stored};
use crate::storage::volume_fixture::arena_with;
use crate::storage::warm_sim::{
    block_unit, checkpoint_entries, layout, object_key, payload_unit, prefix, removal_of,
    storage as tenure_storage, whole_block_records,
};
use crate::storage::{
    AllocationId, CacheVersion, CaptureEntry, CaptureError, EngineBudget, IO_UNIT, SlotIndex,
    SlotState, Storage, UnitDone, finish_test_capture,
};

use tenure_tests::{Tenure, budget};

mod tenure_tests;

/// One run of the model, its committed trace and how far the replay drives it.
struct Run {
    name: &'static str,
    json: &'static str,
    /// The steps the trace records.
    steps: usize,
    /// The leading steps the replay drives.
    driven: usize,
    /// The action behind them, which the replay does not drive; `None` where the trace ends there.
    stop: Option<&'static str>,
}

macro_rules! runs {
    ($($name:literal: $driven:literal of $steps:literal, $stop:expr;)*) => {
        [$(Run {
            name: $name,
            json: include_str!(concat!("preserve_replay_fixtures/", $name, ".itf.json")),
            steps: $steps,
            driven: $driven,
            stop: $stop,
        }),*]
    };
}

static RUNS: [Run; 9] = runs![
    "slotsExhausted": 5 of 5, None;
    "warmTakeover": 5 of 9, Some("lose");
    "chainABC": 5 of 10, Some("lose");
    "fencedCrash": 5 of 12, Some("lose");
    "tombCompleted": 7 of 11, Some("lose");
    "tombLanded": 6 of 11, Some("landId");
    "tombLost": 6 of 10, Some("lose");
    "faultLocal": 5 of 10, Some("corrupt");
    "faultRepaired": 5 of 11, Some("corrupt");
];
/// The steps of the committed traces that take each action the replay drives.
const TAKEN: [(&str, usize); 6] = [
    ("ackId", 8),
    ("applyId", 8),
    ("capture", 12),
    ("drop", 3),
    ("fill", 17),
    ("tombDone", 1),
];
const MODEL: &[u8] = include_bytes!("../../../../../quint/preserve.qnt");
/// The variables a trace records the model's `st` and `ev` under.
const ST: &str = "preserveCase::preserve::st";
const EV: &str = "preserveCase::preserve::ev";
/// The model's `KEYS`, `PU`, `SLOTS` and `J`.
const KEYS: std::ops::Range<i64> = 0..2;
const PAYLOADS: i64 = 3;
const SLOTS: u32 = 3;
const BLOCKS: u64 = 2;
/// The attempts of the store's record at the model's tenure 0.
const ATTEMPTS: i64 = 3;

/// `Faithful` drives each step as the module doc's table states. Each other variant changes one step, for a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// An `ackId` step does not retry its Publish.
    AckDropped,
    /// The store acknowledges the retry of an `ackId` step while keeping its stored record and version.
    RetryUnapplied,
    /// A `capture` step does not read this written unit back.
    ReadBackDropped(u32),
    /// A `tombDone` step raises the volume's certified end to the durable prefix, with no write of the store.
    DurableCertified,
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
struct State {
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
    ten: i64,
    lsn: i64,
    tombs: BTreeSet<i64>,
    pend_tomb: BTreeSet<i64>,
    acked: BTreeSet<i64>,
    covered: BTreeSet<i64>,
    /// The step that made the state is a capture the model refuses.
    #[serde(skip)]
    refused: bool,
}

impl State {
    /// State `state` of a trace, or the member that is missing or outside its type or is a map that holds a key twice.
    fn read(state: &Value) -> Result<Self, String> {
        let st = itf::from_value(state[ST].clone());
        let st: Self = st.map_err(|error| format!("model state: {error}"))?;
        for (map, keys) in [
            ("img", st.img.len()),
            ("meta", st.meta.len()),
            ("live", st.live.len()),
            ("cuts", st.cuts.len()),
        ] {
            if state[ST][map]["#map"].as_array().map(Vec::len) != Some(keys) {
                return Err(format!("model state: {map} holds a key twice"));
            }
        }
        let refused = state[EV] == "refusedSlot";
        Ok(Self { refused, ..st })
    }

    /// The record of write `w`, where the model made it as a write of `kind` to `unit`.
    fn write(&self, w: i64, (kind, unit): (&str, i64)) -> Option<&Meta> {
        let meta = self.meta.get(&w);
        meta.filter(|meta| meta.kind == kind && meta.unit == unit)
    }
}

/// One step of a trace that the replay drives.
#[derive(Debug, Clone, Copy)]
enum Step {
    Fill(i64),
    Capture,
    Apply(i64),
    Ack(i64),
    Evict(i64),
    TombDone(i64),
}

impl Step {
    /// The step of recipe entry `entry`; `None` for an action the replay does not drive, for arguments that do not read
    /// and for a key the model lacks.
    fn parse(entry: &str) -> Option<Self> {
        let (action, rest) = entry.split_once('(').unwrap_or((entry, ")"));
        let arguments = rest.strip_suffix(')')?;
        let number = || arguments.parse().ok();
        let key = |key: &str| key.parse().ok().filter(|key| KEYS.contains(key));
        Some(match action {
            "fill" => Self::Fill(key(arguments)?),
            "capture" if arguments.is_empty() => Self::Capture,
            "applyId" => Self::Apply(number()?),
            "ackId" => Self::Ack(number()?),
            "drop" => Self::Evict(key(arguments.strip_suffix(", \"evict\"")?)?),
            "tombDone" => Self::TombDone(number()?),
            _ => return None,
        })
    }
}

/// The object that stands for model key `k`. The eviction hand takes key 0's object ahead of key 1's.
fn object(k: i64) -> u8 {
    k as u8 + 1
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

/// What the driver holds of the tenure it drives, by the write ids the model gave.
struct Replay {
    driver: Driver,
    fills: BTreeMap<i64, Filled>,
    /// Each capture under its Publish's id. Its two rows hold the two ids below.
    captures: BTreeMap<i64, Captured>,
    /// The entry each removal took and the LSN of its record's block.
    removals: BTreeMap<i64, (AllocationId, u64)>,
    /// The model's and the stored record's version at the last compared state.
    versions: (i64, u64),
    /// The step made an own write of the shard record that is no step of the model.
    wrote: bool,
}

impl Replay {
    fn new(driver: Driver, tenure: &Tenure<'_, '_>) -> Self {
        Self {
            driver,
            fills: BTreeMap::new(),
            captures: BTreeMap::new(),
            removals: BTreeMap::new(),
            versions: (0, stored(&tenure.records).0.get()),
            wrote: false,
        }
    }

    /// Runs `step`, which takes `tenure` from the model state `before` to `after`.
    fn act(
        &mut self,
        tenure: &mut Tenure<'_, '_>,
        step: Step,
        (before, after): (&State, &State),
    ) -> Result<(), String> {
        let id = before.next_w;
        match step {
            Step::Fill(k) => {
                let write = after.meta.get(&id);
                let write = write.filter(|write| (0..PAYLOADS).contains(&write.unit));
                let unit = write.ok_or("fill of no payload unit")?.unit;
                self.fill(tenure, k, (id, unit))
            }
            Step::Capture => self.capture(tenure, id, after.refused),
            Step::Apply(p) => {
                if !self.parked(tenure)?.iter().map(|parked| parked.0).eq([p]) {
                    return Err("apply of a Publish that is not the one parked write".into());
                }
                match tenure.records.release()[..] {
                    [Outcome::Committed(_)] => Ok(()),
                    ref released => Err(format!("apply {released:?}")),
                }
            }
            Step::Ack(p) => self.acknowledge(tenure, p, after),
            Step::Evict(k) => {
                let live = before.live.get(&k).and_then(|w| self.fills.get(w));
                let live = live.ok_or("eviction of no live entry")?.id;
                self.evict(tenure, live, id)
            }
            Step::TombDone(t) => {
                let (_, lsn) = *self.removals.get(&t).ok_or("no removal is recorded")?;
                let storage = tenure.storage;
                let durable = |_: &mut _| {
                    let durable = storage.with_suffix(|log| log.durable()).ok()?;
                    (durable > lsn).then_some(())
                };
                (tenure.ticked(durable)).ok_or("the removal record's block stays pending")?;
                if self.driver == Driver::DurableCertified {
                    tenure.dev.volume.certify_to(lsn + 1);
                }
                let waits = tenure.serve() == 1;
                holds(
                    "tombDone: the retired slot does not wait for a certified end",
                    waits,
                )
            }
        }
    }

    /// Fills the object of model key `k` under the tenure and binds model write `id` on payload unit `unit` to its slot.
    fn fill(
        &mut self,
        tenure: &mut Tenure<'_, '_>,
        k: i64,
        (id, unit): (i64, i64),
    ) -> Result<(), String> {
        let (storage, n) = (tenure.storage, object(k));
        let (key, version) = (object_key(n), CacheVersion(0));
        let reserved = reserve_at(storage, &key, version, METADATA as usize, BODY as usize);
        let mut fill = reserved.map_err(|error| format!("fill {error:?}"))?;
        tenure.dev.fill(&mut fill, &content(n, first(n)));
        let published = fill.publish(&mut tenure.dev.volume, u64::MAX, 2, &mut budget());
        let slot = published.map_err(|error| format!("fill {error:?}"))?.id();
        for shard in 0..2 {
            let serviced = storage.service_fills(ShardIndex(shard), 8, &mut budget());
            serviced.map_err(|error| format!("fill service {error:?}"))?;
        }
        let filled = Filled {
            key: k,
            unit,
            id: slot,
            fact: facts(storage)[slot.slot_index()],
        };
        self.fills.insert(id, filled);
        Ok(())
    }

    /// A capture pass, its stage and its Publish, which the store parks. `id` is the capture's first row. A start that
    /// finds no free slot is the model's refused capture.
    fn capture(
        &mut self,
        tenure: &mut Tenure<'_, '_>,
        id: i64,
        refused: bool,
    ) -> Result<(), String> {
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
        self.captures.insert(id + 2, captured);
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
        let done = tenure.ticked(|dev| dev.volume.take_unit());
        let count = 1;
        if done != Some(UnitDone::Written { slot, unit, count }) {
            return Err(format!("unit write {done:?}"));
        }
        if self.driver == Driver::ReadBackDropped(unit) {
            return Ok(());
        }
        let staged = (tenure.dev.volume).stage_unit_read(&tenure.possible, (slot, unit));
        staged.map_err(|error| format!("unit read {error:?}"))?;
        let done = tenure.ticked(|dev| dev.volume.take_unit_for(stage));
        if done != Some(UnitDone::Read { slot, unit, count }) {
            return Err(format!("unit read {done:?}"));
        }
        Ok(())
    }

    /// Reads the record that names the capture of Publish `p` and retries that Publish over it, which must settle the
    /// set as the model state `after` holds it. Then opens the tenure's suffix log over the settled record.
    ///
    /// The retry must store and return the successor of the version read from that record.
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
        self.publishes_agree(tenure, after)?;
        // The clock repeats one sample, so a block under an interval above 0 would never fall due.
        let bounds = SuffixBounds {
            limits: SuffixLimits {
                flush_ns: 0,
                ..suffix_bounds().limits
            },
            ..suffix_bounds()
        };
        let opened = open_suffix(
            &mut tenure.host,
            &mut tenure.possible,
            (read, known.0),
            (tenure.storage, &[]),
            bounds,
        );
        let (read, opened) = opened.0.map_err(|error| format!("suffix {error:?}"))?;
        if !opened {
            return Err("the suffix log stays closed".into());
        }
        tenure.read = read;
        self.wrote = true;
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
    fn parked(&self, tenure: &Tenure<'_, '_>) -> Result<Vec<(i64, i64, Ordering)>, String> {
        let version = stored(&tenure.records).0;
        let store = tenure.records.0.borrow();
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

    /// Compares `tenure` with the model state `st` and names the first component that differs.
    fn agree(&mut self, tenure: &Tenure<'_, '_>, st: &State) -> Result<(), String> {
        let resident = facts(tenure.storage).into_iter().enumerate();
        let resident: Vec<_> = resident.filter(|(_, fact)| fact.resident).collect();
        let live = st.live.iter().filter(|(_, w)| **w != 0);
        let live = live.map(|(k, w)| self.fills.get(w).filter(|filled| filled.key == *k));
        let live = live.map(|filled| filled.map(|filled| (filled.id.slot_index(), filled.fact)));
        let mut live: Vec<_> = live.collect::<Option<_>>().ok_or("resident slots")?;
        live.sort_by_key(|(slot, _)| *slot);
        holds("resident slots", live == resident)?;
        self.publishes_agree(tenure, st)?;
        row_slots_agree(tenure, st)?;
        self.record_agrees(tenure, st)?;
        self.units_agree(tenure, st)?;
        self.removals_agree(tenure, st)?;
        let empty = (0..stored(&tenure.records).1.pages.get()).all(|at| {
            let page = page(&tenure.records, at);
            !page.saturated && page.entries.is_empty()
        });
        holds(
            "coverage pages",
            empty && st.acked.is_empty() && st.covered.is_empty(),
        )
    }

    /// The stored shard record against the model's.
    fn record_agrees(&mut self, tenure: &Tenure<'_, '_>, st: &State) -> Result<(), String> {
        let (version, record) = stored(&tenure.records);
        let version = version.get();
        let slot = record.checkpoint.map_or(-1, |named| i64::from(named.slot));
        let cut = st.cuts.get(&st.named).map(|cut| cut.lsn);
        let held = tenure.read.version().get().cmp(&version);
        let (ver, before) = self.versions;
        let wrote = std::mem::take(&mut self.wrote);
        let rises = st.ver > ver || wrote;
        self.versions = (st.ver, version);
        holds("named slot", slot == st.named)?;
        holds("tenure", i64::from(record.attempts) == st.ten + ATTEMPTS)?;
        holds("cut", cut == i64::try_from(record.cut).ok())?;
        let moved = version.cmp(&before) == rises.cmp(&false);
        holds("record version", st.ver >= ver && moved)?;
        holds("known version", held == st.known.cmp(&st.ver))
    }

    /// The possibly named set and the store's parked and committed Publishes against the model's.
    fn publishes_agree(&self, tenure: &Tenure<'_, '_>, st: &State) -> Result<(), String> {
        let possible = tenure.possible.slots().into_iter().map(i64::from);
        let inflight = st.inflight.iter();
        let inflight = inflight.map(|p| (p.id, p.slot, p.at.cmp(&st.ver)));
        let store = tenure.records.0.borrow();
        let committed = store.versions(&Key::Shard(shard())).iter();
        let committed = committed.filter_map(|item| {
            let record = ShardRecord::decode(&item.value).expect("a shard record");
            record.checkpoint.map(|_| self.capture_of(&record))
        });
        let committed: Option<BTreeSet<i64>> = committed.collect();
        drop(store);
        holds(
            "possible slots",
            possible.collect::<BTreeSet<_>>() == st.poss,
        )?;
        let pending = tenure.possible.pending_count();
        holds("pending Publishes", pending == st.pend.len())?;
        holds(
            "parked Publishes",
            self.parked(tenure)? == inflight.collect::<Vec<_>>(),
        )?;
        holds(
            "committed Publishes",
            committed.as_ref() == Some(&st.committed),
        )
    }

    /// The payload units no slot holds against the model's free ones, those a retired slot holds behind its durable
    /// removal record against the model's quarantined ones, and each unit's bytes against the write the model says it
    /// holds.
    fn units_agree(&self, tenure: &Tenure<'_, '_>, st: &State) -> Result<(), String> {
        let mut extents = Vec::new();
        let unlisted = tenure.storage.held_extents_into(&mut extents);
        let held = extents.iter().map(|held| held.bytes.start / IO_UNIT as u64);
        let held: BTreeSet<u64> = held.collect();
        let owned = (self.fills.values()).filter(|filled| held.contains(&filled.fact.device_unit));
        let owned: BTreeSet<i64> = owned.map(|filled| filled.unit).collect();
        let unowned = (0..PAYLOADS).filter(|unit| !owned.contains(unit));
        let durable = tenure.storage.with_suffix(|log| log.durable());
        let durable = durable.map_err(|error| format!("suffix {error:?}"))?;
        let certified = tenure.dev.volume.certified_to();
        let waiting = self.removals.values().filter(|(victim, lsn)| {
            let state = tenure.storage.slot_state(SlotIndex(victim.slot_index()));
            let retired = state.is_some_and(|(state, _)| state == SlotState::Retired);
            retired && (certified..durable).contains(lsn)
        });
        let waiting: BTreeSet<i64> = (waiting)
            .filter_map(|(victim, _)| self.fills.values().find(|filled| filled.id == *victim))
            .map(|filled| filled.unit)
            .collect();
        let payloads =
            |units: &BTreeSet<i64>| -> BTreeSet<i64> { units.range(..PAYLOADS).copied().collect() };
        let [units, free] = tenure.payload_units();
        let payload = prefix()..prefix() + units as u64;
        let fills = |held: &HeldExtent| {
            let mut fills = self.fills.values().filter(|f| f.id == held.holder);
            let at = fills.next().map(|f| f.fact.device_unit * IO_UNIT as u64);
            at.is_some_and(|at| held.bytes == (at..at + IO_UNIT as u64))
        };
        let listed = unlisted == Ok(0) && extents.len() == owned.len();
        holds("held extents", listed && extents.iter().all(fills))?;
        holds("free bytes", free == (units - held.len()) * IO_UNIT)?;
        let freed = |unit: u64| units_free(tenure.storage, (unit - prefix(), 1));
        let apart = payload
            .clone()
            .all(|unit| freed(unit) != held.contains(&unit));
        holds("allocator's free units", apart)?;
        holds(
            "free payload units",
            payloads(&st.free) == unowned.collect(),
        )?;
        holds(
            "quarantined payload units",
            waiting.is_subset(&owned) && payloads(&st.quar) == waiting,
        )?;
        let took = |unit: u64| self.fills.values().any(|f| f.fact.device_unit == unit);
        let blank = { payload }.all(|unit| took(unit) || tenure.blank(unit as u32));
        holds("unwritten payload units", blank)?;
        let write = |unit: i64| st.img.get(&unit).copied().unwrap_or(-1);
        let journal = rows(SLOTS)[0];
        let payloads =
            (0..PAYLOADS).map(|unit| (unit, self.payload_reads(tenure, st, (unit, write(unit)))));
        let slots = (0..SLOTS).map(|slot| {
            let units = rows(slot);
            (
                units[0],
                self.rows_read(tenure, st, (slot, units.map(write))),
            )
        });
        let blocks = (0..BLOCKS).map(|block| {
            let unit = journal + block as i64;
            (unit, self.block_reads(tenure, st, (block, write(unit))))
        });
        let differs = payloads
            .chain(slots)
            .chain(blocks)
            .find(|(_, reads)| !reads);
        differs.map_or(Ok(()), |(unit, _)| Err(format!("unit {unit}")))
    }

    /// Whether payload unit `unit` reads as the record of the model's write `w`, or no fill took it where `w` is 0.
    fn payload_reads(&self, tenure: &Tenure<'_, '_>, st: &State, (unit, w): (i64, i64)) -> bool {
        let Some(filled) = self.fills.get(&w) else {
            return w == 0 && self.fills.values().all(|filled| filled.unit != unit);
        };
        let write = st.write(w, ("payload", unit));
        let named = write.is_some_and(|write| write.key == filled.key && write.of == w);
        let (n, tag) = (object(filled.key), filled.id.record_tag());
        let bytes = tenure.unit(filled.fact.device_unit as u32);
        let session = tenure.dev.pair().1;
        let record = (tenure.storage).record_payload(&bytes, tag, &filled.fact, session);
        let expected = (object_key(n), METADATA, &content(n, first(n))[..]);
        named && filled.unit == unit && record == Some(expected)
    }

    /// Whether slot `slot` holds the units of the capture that wrote the model's rows `ids`, with one entry for each row
    /// that names a payload, or reads as fresh media where both are 0.
    fn rows_read(&self, tenure: &Tenure<'_, '_>, st: &State, (slot, ids): (u32, [i64; 2])) -> bool {
        let width = layout().slot_units;
        let first = FIRST_SLOT_UNIT as u32 + slot * width;
        if ids == [0, 0] {
            return (first..first + width).all(|unit| tenure.blank(unit));
        }
        let captured = self.captures.get(&(ids[0] + 2));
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
        if !staged.all(|(unit, bytes)| tenure.unit(unit) == bytes[..]) {
            return false;
        }
        let media = tenure.dev.control.shared_media();
        let checkpoint = (shard(), captured.stage.named());
        let entries = checkpoint_entries(tenure.storage, &media, checkpoint);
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
                    let (key, fact) = (object_key(object(k)), &filled.fact);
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
    fn block_reads(&self, tenure: &Tenure<'_, '_>, st: &State, (block, w): (u64, i64)) -> bool {
        let Some(&(_, lsn)) = self.removals.get(&w) else {
            return w == 0 && tenure.blank(block_unit(block));
        };
        let filled = st.meta.get(&w).and_then(|tomb| self.fills.get(&tomb.of));
        filled.is_some_and(|filled| {
            let removed = CaptureEntry {
                key: object_key(object(filled.key)),
                allocation: filled.id.record_tag(),
                session: filled.fact.session,
                version: filled.fact.version,
                ..CaptureEntry::default()
            };
            let bytes = tenure.unit(block_unit(lsn));
            let records = whole_block_records(&bytes, tenure.dev.pair().1, lsn);
            lsn % BLOCKS == block && records == Some(vec![removal_of(&removed)])
        })
    }

    /// The tenure's suffix log against the model's journal: the next LSN, which is the head's successor while the open
    /// block holds a record, and each removal record as durable or pending at its LSN, for the entry its eviction took.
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
        holds("journal position", i64::try_from(next) == Ok(st.lsn))?;
        let recorded = self.removals.keys().eq(st.tombs.union(&st.pend_tomb));
        holds("removal records", recorded)?;
        for (t, (victim, lsn)) in &self.removals {
            let block = rows(SLOTS)[0] + (*lsn % BLOCKS) as i64;
            let tomb = st.write(*t, ("tomb", block));
            let named = tomb.is_some_and(|tomb| {
                let filled = self.fills.get(&tomb.of);
                let took = filled.is_some_and(|f| f.id == *victim && f.key == tomb.key);
                took && u64::try_from(tomb.lsn) == Ok(*lsn)
            });
            let held = [st.tombs.contains(t), st.pend_tomb.contains(t)];
            let agrees = named && held == [*lsn < durable, *lsn >= durable];
            holds(&format!("removal record {t}"), agrees)?;
        }
        // Each driven block holds one removal record.
        holds("pending blocks", queued == st.pend_tomb.len())
    }
}

/// The row slots the possibly named set holds quarantined, and those it holds in no way with the one a capture takes
/// next, against the model's row units.
fn row_slots_agree(tenure: &Tenure<'_, '_>, st: &State) -> Result<(), String> {
    let of = |units: &BTreeSet<i64>| -> BTreeSet<i64> {
        let row = PAYLOADS..rows(SLOTS)[0];
        units.iter().copied().filter(|u| row.contains(u)).collect()
    };
    let quarantined = tenure.possible.quarantined();
    let quar: BTreeSet<i64> = quarantined.iter().flat_map(|slot| rows(*slot)).collect();
    let held = tenure.possible.slots();
    let unheld = (0..SLOTS).filter(|slot| !held.contains(slot) && !quarantined.contains(slot));
    let unheld: Vec<u32> = unheld.collect();
    let free: BTreeSet<i64> = unheld.iter().flat_map(|slot| rows(*slot)).collect();
    holds("quarantined row slots", quar == of(&st.quar))?;
    let next = tenure.possible.free_slot() == unheld.first().copied();
    holds("free row slots", next && free == of(&st.free))
}

/// The action a recipe entry names.
fn action(entry: &str) -> &str {
    entry.split('(').next().unwrap_or(entry)
}

/// Replays the first `run.driven` steps of `json`, the trace of `run` or an altered copy of it, under `driver`, and
/// returns their actions, or the first disagreement with the index of its state. It first holds the recipe to the
/// lengths of the trace and of `run`, each entry's action to the one Quint recorded for its state, and the entry behind
/// the driven steps to `run.stop`, which the replay cannot drive. That a recipe is the one of the run's name is held by
/// the tools crate's binding of the committed traces alone.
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
    let (driven, left) = recipe.split_at(run.driven);
    let stops = left.first().is_none_or(|stop| Step::parse(stop).is_none());
    let stop = left.first().map(|stop| action(stop));
    holds("stop", stops && stop == run.stop)?;
    let (storage, buffers) = (tenure_storage(1), arena_with(4, 9));
    let mut tenure = Tenure::new(&storage, &buffers);
    let mut replay = Replay::new(driver, &tenure);
    let mut before = State::read(&states[0]).map_err(at(0))?;
    replay.agree(&tenure, &before).map_err(at(0))?;
    for (i, entry) in (1..).zip(driven) {
        let step = Step::parse(entry).ok_or_else(|| at(i)("recipe".into()))?;
        let after = State::read(&states[i]).map_err(at(i))?;
        (replay.act(&mut tenure, step, (&before, &after))).map_err(at(i))?;
        replay.agree(&tenure, &after).map_err(at(i))?;
        before = after;
    }
    Ok(driven.iter().map(|entry| action(entry).into()).collect())
}

/// Each committed trace, each of another run, agrees with the tenure at its initial state and after each step the replay
/// drives, as [`TAKEN`] counts them, and the replay stops at the trace's first action of another kind or at its end.
/// The last capture of `slotsExhausted` is refused.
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

fn int(value: i64) -> Value {
    serde_json::json!({ "#bigint": value.to_string() })
}

fn set(members: &[i64]) -> Value {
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

/// The store double acknowledges the `ackId` retry while retaining the prior record.
#[test]
fn a_retry_that_the_store_never_applies_fails_at_its_ack() {
    let run = run("warmTakeover");
    let replayed = replay(run, run.json, Driver::RetryUnapplied);
    assert_eq!(
        replayed.unwrap_err(),
        "state 5: ack: the retry writes no record"
    );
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

/// Each edit to one compared member of a recorded state, made alone, fails its trace at that state on the component the
/// row names.
#[test]
fn an_altered_preserve_trace_fails_at_the_state_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(&str, &str, Edit); 51] = [
        ("warmTakeover", "state 1: resident slots", |trace| {
            *at(trace, 1, ("live", 0)) = int(0);
        }),
        ("tombLost", "state 6: resident slots", |trace| {
            *at(trace, 6, ("live", 0)) = int(1);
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
        ("warmTakeover", "state 1: coverage pages", |trace| {
            *st(trace, 1, "acked") = set(&[1]);
        }),
        ("warmTakeover", "state 1: coverage pages", |trace| {
            *st(trace, 1, "covered") = set(&[1]);
        }),
        (
            "slotsExhausted",
            "state 5: capture Err(NoFreeCheckpointSlot)",
            |trace| {
                trace["states"][5][EV] = "capture".into();
            },
        ),
    ];
    for (name, error, edit) in rows {
        assert_eq!(failure(name, edit), error, "{name}");
    }
}

/// A trace of another model text, one whose states are not one more than its recorded steps or its recipe's entries, one
/// of another length than its run's, and one that records another action than its recipe's, also behind the driven
/// steps, are refused by name, as is a driven entry whose arguments do not read or name a key the model lacks and a
/// compared state whose map holds a key twice. A recipe
/// entry that names its recorded action with another key, Publish or tombstone of the model reaches the driver and fails
/// at that step.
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
