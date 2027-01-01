//! Replays the capture model's committed traces against a live [`Storage`] and its capture pass.
//!
//! Each trace under `capture_replay_fixtures` is one directed run of `quint/capture.qnt`: the recipes of the
//! model's three runs and the schedule of its cursor mutant, each as the unchanged model takes it, 43 steps
//! together. The replay drives a heap storage of the model's shape, three slots over four payload units with the
//! one-unit reserve, through each recorded step ahead of a `crash` and compares the storage with the trace's state
//! after each one; from the `crash` on it compares what the crash kept.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `bind(slot, unit)` | the claim cursor pointed at `slot`, then a reservation, completed under the slot's key |
//! | `publish(slot)` | the bound owner's publication |
//! | `start` | a capture start with a side list of [`CAP`] entries |
//! | `remove(slot)` | the exact removal of the slot's published incarnation |
//! | `release(slot)` | one certification, then service until a retired slot returns, which must be `slot` |
//! | `scan` | one slot through `capture_next` |
//! | `complete` | `capture_saved`, then the pass's finish |
//! | `crash` | the checkpoint's entries through an encode and a decode, then the storage dropped |
//! | `load` | `guarded_load` over the decoded entries under the dropped storage's limits |
//!
//! `bind`, `remove`, `release` and `complete` are several calls where the model takes one step: a `bind` points
//! the claim cursor, reserves, marks the write and completes, and the test removal makes the exact removal and
//! records the retirement. The replay makes them back to back, no trace places another step between them, and
//! the comparison follows the last call. `crash` runs no cache code: the encoding is the test build's JSON of
//! the entries, and the checkpoint image's own encoding lies outside the replay.
//!
//! # What is compared
//!
//! A model unit stands for the extent its `bind` reserved, and a model entry for the checkpoint entry of its
//! reservation, which names the slot, the key, the incarnation its reservation took and that extent; wherever
//! the replay compares an entry by value, its insertion step stands against the slot word read just after
//! publication for that model id, or against zero where no word is recorded. While the storage stands, at the
//! initial state and after each of the 37 steps that are
//! neither a `crash` nor a `load`, each state is compared on: the live, bound and retiring entries by slot, as
//! the slot's state, incarnation and step word, zero for a bound entry and nonzero for a live one, and for a
//! resident slot as the entry its tables hold, which is
//! its reservation's; the free units, as the allocator's free set through the unit map and its total;
//! the free and owned counts of the raw ledger; the insert clock; the cursor while a pass is in flight and not
//! abandoned, and that no pass stands where the model's phase is not `capture`; `t0`, which the pass itself
//! gives while it is in flight and not abandoned and for which the replay's reading of the insert clock at the
//! start, zero ahead of the first, stands at every other such state, since `batch(1)` gives no `t0` when the
//! pass is abandoned or no pass is in flight; the entries emitted so far; the side list's length while a pass
//! is in flight and not abandoned, and its entries at `complete`; the abandonment; and the checkpoint. An
//! abandoned pass refuses the replay's reads of its cursor and side list. Its finish returns the entries it
//! still holds, but no committed trace finishes an abandoned pass: at the one abandoned state, state 10 of
//! `overflow`, the model's cursor value, side-list length and two side entries are not compared. The slots,
//! free units, ledger counts, insert clock, abandonment, emitted entries and checkpoint are compared there,
//! and `t0` is compared with the start's reading. The storage holds no checkpoint:
//! the model's stands against the entries the scans emitted joined by the replay with the side list `complete`
//! took, both compared in the same state, and the host's own join of a cut lies outside the replay. At the
//! three `crash` and three `load` steps no storage stands: the checkpoint is the decoded entries, and at
//! `load` the guard's verdict stands against the model's alarm and the admitted entries against the entries
//! the model's load binds. The model's `snapshot`, `loaded`, `loadTurn` and the turn counter are compared
//! nowhere. A value outside the model's own domains agrees with nothing: an entry of the live, bound and
//! retiring sets whose slot is none of the three or which a second of those entries also names, a free unit
//! that is none of the four, a key that does not fit the storage key's byte, and a recipe entry that names a
//! slot or a unit outside them. A reservation or a completion the storage refuses at a `bind` is that state's
//! mismatch.
//!
//! # What is not reached
//!
//! The replay installs nothing: behind `crash` and `load` the model's sets, its `free` and its ledger stand
//! against nothing but the checkpoint and the entries the guard admits, and no trace takes a step after
//! `load`. No trace removes an entry with no pass in flight, an entry published after the start, or an entry
//! after the abandonment. One scan of the nine emits, from slot 0; no emitted set, no side list compared by its
//! entries and no checkpoint holds two entries, so the guard judges no pair and refuses nothing; no slot is
//! bound twice. No trace completes a pass the storage would publish: on each of the three that complete, the
//! membership changes behind the start with no suffix record, by a removal of a member of the snapshot on
//! `reuse` and `visited` and by a publication on `boundExcluded`, so the storage holds the pass released and
//! refuses a unit of its cut, which the replay requires ahead of each `complete`. The publication proof, which
//! refuses a cut across a change the suffix did not record, a stage's unit writes and the journal lie outside
//! the model and the replay.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::extent::ExtentLocator;
use super::held::Held;
use super::keyops_replay_tests::{altered, n, plain, text};
use super::lenses::SlotFact;
use super::owner_fixture::Commit;
use super::portable::scripted::TEST_EARLIEST;
use super::publish_tests::{TRIES, budget, index_config, key, storage};
use super::recovery::CutIntact;
use super::recovery::capture_tests::try_observed_completed;
use super::recovery::checkpoint::SideList;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::volume_fixture::Device;
use super::writable_tests::reserve;
use super::{
    AllocationId, CaptureEntry, CaptureError, Completed, EngineBudget, GuardedLoad, IO_UNIT,
    LoadLimits, Storage, WritableFill, finish_test_capture, guarded_load,
};
use crate::index::ShardIndex;
use crate::net::ownership::Shard;

use crate::replay_trace;

const FIXTURES: [(&str, &str); 4] = [
    (
        "reuse",
        include_str!("capture_replay_fixtures/reuse.itf.json"),
    ),
    (
        "boundExcluded",
        include_str!("capture_replay_fixtures/boundExcluded.itf.json"),
    ),
    (
        "overflow",
        include_str!("capture_replay_fixtures/overflow.itf.json"),
    ),
    (
        "visited",
        include_str!("capture_replay_fixtures/visited.itf.json"),
    ),
];
/// The steps each committed trace records, in the order of `FIXTURES`; 43 together.
const STEPS: [(&str, usize); 4] = [
    ("reuse", 13),
    ("boundExcluded", 9),
    ("overflow", 10),
    ("visited", 11),
];
const MODEL: &[u8] = include_bytes!("../../../../quint/capture.qnt");
/// The model's `step`, whose nine choices the replay drives, with the draws of their arguments.
const STEP: &str = "  action step = {
    nondet slot = SLOTS.oneOf()
    nondet unit = UNITS.oneOf()
    any {bind(slot,unit),publish(slot),start,remove(slot),release(slot),scan,complete,crash,load}
  }";
/// The model's `SLOTS`, `UNITS` and `CAP`.
pub(super) const SLOTS: usize = 3;
const UNITS: usize = 4;
const CAP: usize = 2;
/// Calls of `service` a release may take to return its slot.
const SERVICES: usize = 4;

/// How the replay drives the storage: as the table of the module doc says, or with the one step a control
/// drops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Driver {
    Faithful,
    /// A `scan` step makes no call.
    ScanDropped,
    /// A `release` step makes no call.
    ReleaseDropped,
}

/// One step of a recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Bind { slot: usize, unit: i64 },
    Publish(usize),
    Start,
    Remove(usize),
    Release(usize),
    Scan,
    Complete,
    Crash,
    Load,
}

impl Step {
    /// The step a recipe entry names, as `bind(0,0)`, `publish(0)` or `scan`, over the model's slots and units.
    pub(super) fn parse(entry: &str) -> Option<Self> {
        let (name, arguments) = match entry.split_once('(') {
            Some((name, rest)) => (name, rest.strip_suffix(')')?),
            None => (entry, ""),
        };
        // An empty list holds no argument. An empty field of a longer one does not read.
        let arguments: Vec<usize> = arguments
            .split(',')
            .filter(|_| !arguments.is_empty())
            .map(|argument| argument.trim().parse())
            .collect::<Result<_, _>>()
            .ok()?;
        Some(match (name, arguments.as_slice()) {
            (_, &[slot, ..]) if slot >= SLOTS => return None,
            ("bind", &[_, unit]) if unit >= UNITS => return None,
            ("bind", &[slot, unit]) => Self::Bind {
                slot,
                unit: unit as i64,
            },
            ("publish", &[slot]) => Self::Publish(slot),
            ("start", []) => Self::Start,
            ("remove", &[slot]) => Self::Remove(slot),
            ("release", &[slot]) => Self::Release(slot),
            ("scan", []) => Self::Scan,
            ("complete", []) => Self::Complete,
            ("crash", []) => Self::Crash,
            ("load", []) => Self::Load,
            _ => return None,
        })
    }

    /// The choice of the model's `step` this step takes.
    fn choice(self) -> &'static str {
        match self {
            Self::Bind { .. } => "bind",
            Self::Publish(_) => "publish",
            Self::Start => "start",
            Self::Remove(_) => "remove",
            Self::Release(_) => "release",
            Self::Scan => "scan",
            Self::Complete => "complete",
            Self::Crash => "crash",
            Self::Load => "load",
        }
    }
}

/// One entry of a model state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Entry {
    slot: usize,
    key: i64,
    unit: i64,
    insert: u64,
    id: i64,
}

/// The entries of `st`'s set `name`.
fn entries(st: &Value, name: &str) -> Vec<Entry> {
    let members = st[name].as_array().unwrap();
    let entry = |member: &Value| Entry {
        slot: n(member, "slot") as usize,
        key: n(member, "key"),
        unit: n(member, "unit"),
        insert: n(member, "insert") as u64,
        id: n(member, "id"),
    };
    members.iter().map(entry).collect()
}

fn var<'v>(state: &'v Value, name: &str) -> &'v Value {
    &state[format!("captureCase::capture::{name}")]
}

/// The trace with its ITF values plain, once its record under `key` of `#meta` names the digest of `model` and a
/// step for each state behind the first.
pub(super) fn parsed(json: &str, key: &str, model: &[u8]) -> Result<Value, String> {
    let mut trace: Value = serde_json::from_str(json).map_err(|_| "fixture json")?;
    let record = &trace["#meta"][key];
    if record["model_sha256"] != replay_trace::digest(model) {
        return Err("fixture model digest".into());
    }
    let states = trace["states"].as_array().ok_or("fixture states")?.len();
    let recipe = record["recipe"].as_array().ok_or("fixture recipe")?.len();
    if record["steps"].as_u64() != Some(recipe as u64) || states != recipe + 1 {
        return Err("fixture steps".into());
    }
    plain(&mut trace)?;
    Ok(trace)
}

/// The step recipe entry `i - 1` names, which is the action Quint recorded for state `i`.
fn declared(trace: &Value, i: usize) -> Result<Step, String> {
    let entry = trace["#meta"]["capture"]["recipe"][i - 1].as_str();
    let step = entry.and_then(Step::parse);
    step.filter(|step| trace["states"][i]["mbt::actionTaken"] == step.choice())
        .ok_or_else(|| "recipe".into())
}

/// The storage key of model key `k`, where `k` fits the key's byte.
fn object(k: i64) -> Option<crate::index::Key> {
    u8::try_from(k).ok()?.checked_add(1).map(key)
}

fn by_slot(mut entries: Vec<CaptureEntry>) -> Vec<CaptureEntry> {
    entries.sort_by_key(CaptureEntry::slot);
    entries
}

/// What the model's names stand for in the storage.
#[derive(Default)]
struct Names {
    /// The checkpoint entry of each model incarnation's reservation.
    entries: BTreeMap<i64, CaptureEntry>,
    /// The extent words each model unit's reservation took.
    units: BTreeMap<i64, Vec<u64>>,
    /// The step word each model incarnation's publication gave its slot.
    steps: BTreeMap<i64, u64>,
}

impl Names {
    /// The checkpoint entry model entry `e` stands for, where its slot, key and unit are the reservation's and
    /// its insertion step is the step word its publication gave the slot, zero ahead of one.
    fn entry(&self, e: &Entry) -> Option<&CaptureEntry> {
        let entry = self.entries.get(&e.id)?;
        let named = entry.slot() == e.slot
            && Some(entry.key) == object(e.key)
            && self.units.get(&e.unit) == Some(&entry.extents)
            && self.steps.get(&e.id).copied().unwrap_or(0) == e.insert;
        named.then_some(entry)
    }

    /// The model unit whose reservation took the extents `words`.
    fn unit(&self, words: &[u64]) -> Option<i64> {
        let mut units = self.units.iter();
        units.find_map(|(unit, taken)| (*taken == words).then_some(*unit))
    }

    /// Whether `held` is the set of checkpoint entries the model's set `name` stands for: both in slot order,
    /// and a model entry that names no reservation stands for nothing.
    fn stands(&self, st: &Value, name: &str, held: &[CaptureEntry]) -> bool {
        let named = entries(st, name);
        let named: Option<Vec<CaptureEntry>> =
            named.iter().map(|e| self.entry(e).cloned()).collect();
        named.map(by_slot) == Some(by_slot(held.to_vec()))
    }
}

/// The limits a load of a checkpoint of `storage` is held to.
pub(super) fn limits(storage: &Storage<TestPlatform>) -> LoadLimits {
    let pool = storage.pool();
    let descriptor = pool.descriptor();
    LoadLimits {
        payload_start: 0,
        payload_end: descriptor.geometry.payload_units(),
        reserve_units: pool.image.reserve_units,
        slot_count: descriptor.slot_count,
        n_max: SLOTS,
        record_chunk_len: storage.record.chunk_len(),
        extents: crate::storage::geometry::EXTENT_LIMIT as usize,
        tails: false,
    }
}

/// What holds a bound slot, from its `bind` to its `publish`.
enum Owner<'s, 'a> {
    Completed(Completed<'s, TestPlatform>),
    /// A fill whose record an attached volume has written. Its publication completes it.
    Fill(Box<WritableFill<'s, 'a, TestPlatform>>),
}

/// One storage under replay and what the driver holds of it.
pub(super) struct Replay<'s, 'a> {
    storage: &'s Storage<TestPlatform>,
    driver: Driver,
    names: Names,
    /// The model's turn: the steps that the storage took. A `bind` names its entry by the turn behind it.
    turn: i64,
    /// The model incarnation, the key and the owner of each bound slot, from its `bind` to its `publish`.
    bound: BTreeMap<usize, (i64, crate::index::Key, Owner<'s, 'a>)>,
    /// The model incarnation, the key and the allocation of each published slot, from its `publish` to its `remove`.
    live: BTreeMap<usize, (i64, crate::index::Key, AllocationId)>,
    /// The pass's counter, from the `start`.
    pub(super) counter: Option<u32>,
    /// The insert clock as the `start` read it.
    t0: u64,
    emitted: Vec<CaptureEntry>,
    /// The side list `complete` took.
    saved: Vec<CaptureEntry>,
    checkpoint: Vec<CaptureEntry>,
    /// The publication proof that `complete` took of a pass whose changes the suffix log recorded.
    proof: Option<CutIntact>,
    /// The caller expects the pass that gave its side list to stand, for its units and its Publish. The caller alone sets
    /// it, so a pass that ends early or late disagrees.
    pub(super) stands: bool,
}

impl<'s, 'a> Replay<'s, 'a> {
    pub(super) fn new(storage: &'s Storage<TestPlatform>, driver: Driver) -> Self {
        Self {
            storage,
            driver,
            names: Names::default(),
            turn: 0,
            bound: BTreeMap::new(),
            live: BTreeMap::new(),
            counter: None,
            t0: 0,
            emitted: Vec::new(),
            saved: Vec::new(),
            checkpoint: Vec::new(),
            proof: None,
            stands: false,
        }
    }

    fn state(&self, slot: usize) -> SlotState {
        self.storage.slot_state(SlotIndex(slot)).unwrap().0
    }

    fn clock(&self) -> u64 {
        self.storage.pool().insert_step.load(Ordering::Relaxed)
    }

    /// Points the claim cursor at `slot` and gives model unit `unit` what `reserve` takes there under the slot's key.
    fn bind(
        &mut self,
        (slot, unit): (usize, i64),
        reserve: impl FnOnce(crate::index::Key) -> Result<(Owner<'s, 'a>, CaptureEntry), String>,
    ) -> Result<(), String> {
        if self.state(slot) != SlotState::Free {
            return Err("bind of a held slot".into());
        }
        self.storage.pool().claim_next(slot);
        // The model's `bind` keys the entry by its slot and names it by the turn behind the step.
        let key = object(slot as i64).ok_or("bind of a slot with no key")?;
        let named = self.turn + 1;
        let (owner, entry) = reserve(key).map_err(|error| format!("bind {error}"))?;
        if entry.slot() != slot {
            return Err("bind took another slot".into());
        }
        // The unit's earlier reservation took this extent, and no other unit's did.
        let units = &self.names.units;
        let other =
            (units.iter()).any(|(known, words)| (*known == unit) != (*words == entry.extents));
        if other {
            return Err("bind took another extent".into());
        }
        self.names.units.insert(unit, entry.extents.clone());
        self.names.entries.insert(named, entry);
        self.bound.insert(slot, (named, key, owner));
        Ok(())
    }

    /// Publishes the owner of `slot`: a completed one by itself, and a fill through the volume of `dev`.
    fn publish(&mut self, slot: usize, dev: Option<&mut Device<'s, 'a>>) -> Result<(), String> {
        let (named, key, owner) = self.bound.remove(&slot).ok_or("publish without an owner")?;
        let id = match (owner, dev) {
            (Owner::Completed(owner), None) => owner
                .publish(TRIES, &mut budget())
                .map_err(|(_, error)| format!("publish {error:?}"))?,
            (Owner::Fill(fill), Some(dev)) => {
                let lease = fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget());
                let id = lease.map_err(|error| format!("publish {error:?}"))?.id();
                let serviced = self.storage.service_fills(ShardIndex(0), 1, &mut budget());
                serviced.map_err(|error| format!("publish service {error:?}"))?;
                id
            }
            _ => return Err("publish of an owner of another tenure".into()),
        };
        let word = self.storage.pool().steps()[slot].load(Ordering::Relaxed);
        self.names.steps.insert(named, word);
        self.live.insert(slot, (named, key, id));
        Ok(())
    }

    /// Finishes the pass, whose checkpoint is what the scans emitted joined with the side list. `tenure` names the
    /// tenure whose suffix log recorded each change behind the start, under which the pass gives its publication proof.
    /// With none, a change released the pass, which then refuses a unit of its cut ahead of the unit's submission.
    fn complete(&mut self, tenure: Option<(Shard, u64)>) -> Result<(), String> {
        self.walked(tenure.is_some())?;
        if let Some(tenure) = tenure {
            self.proof = Some(self.proved(tenure)?);
        }
        self.finish()
    }

    /// Takes the side list of the pass that walked each slot, whose checkpoint is what the scans emitted joined with that
    /// list. The pass stays in flight, and it submits a unit of its cut exactly where the suffix log `recorded` each change
    /// behind the start.
    fn walked(&mut self, recorded: bool) -> Result<u32, String> {
        let storage = self.storage;
        let counter = self.counter.ok_or("complete without a pass")?;
        let mut submitted = false;
        let unit = storage.submit_capture_unit(counter, || submitted = true);
        match (unit, recorded) {
            (Ok(()), false) => return Err("complete of a pass the storage would publish".into()),
            (Err(CaptureError::Released), false) if submitted => {
                return Err("complete submitted a unit of a released pass".into());
            }
            (Ok(()), true) | (Err(CaptureError::Released), false) => {}
            (Err(error), _) => return Err(format!("complete {error:?}")),
        }
        let saved = storage.capture_saved(counter);
        let saved = saved.map_err(|error| format!("complete {error:?}"))?;
        self.saved = saved.into_iter().collect();
        self.checkpoint = (self.emitted.iter().chain(&self.saved).cloned()).collect();
        Ok(counter)
    }

    /// The publication proof of the pass in flight under `tenure`.
    pub(super) fn proved(&self, tenure: (Shard, u64)) -> Result<CutIntact, String> {
        let counter = self.counter.ok_or("proof without a pass")?;
        let proof = self.storage.cut_intact(tenure, counter);
        proof.map_err(|error| format!("proof {error:?}"))
    }

    /// Ends the pass in flight.
    pub(super) fn finish(&mut self) -> Result<(), String> {
        let counter = self.counter.ok_or("finish without a pass")?;
        finish_test_capture(self.storage, counter).map_err(|error| format!("finish {error:?}"))
    }

    /// Takes the model's `complete` as the owner's walk ends: the side list is taken, and the pass stays in flight for its
    /// units and its Publish until [`finish`](Self::finish). It returns the pass's counter, and the entries that the scans
    /// emitted and those of the side list, which together are the checkpoint's.
    pub(super) fn complete_walk(&mut self) -> Result<(u32, [&[CaptureEntry]; 2]), String> {
        let counter = self.walked(true)?;
        self.turn += 1;
        Ok((counter, [&self.emitted, &self.saved]))
    }

    /// Runs `step`, which takes the model to its next turn.
    fn act(&mut self, step: Step) -> Result<(), String> {
        let storage = self.storage;
        match step {
            Step::Bind { slot, unit } => self.bind((slot, unit), |key| {
                let (owner, entry) = try_observed_completed(storage, key)?;
                Ok((Owner::Completed(owner), entry))
            })?,
            Step::Publish(slot) => self.publish(slot, None)?,
            Step::Start => {
                self.t0 = self.clock();
                let started = storage.start_capture(SLOTS, true, CAP);
                self.counter = Some(started.map_err(|error| format!("start {error:?}"))?);
                self.emitted.clear();
                self.saved.clear();
                self.checkpoint.clear();
                self.proof = None;
            }
            Step::Remove(slot) => {
                let (_, key, id) = self.live.remove(&slot).ok_or("remove without a member")?;
                storage
                    .remove(&key, id, TRIES, &mut budget())
                    .map_err(|error| format!("remove {error:?}"))?;
            }
            Step::Release(_) if self.driver == Driver::ReleaseDropped => {}
            Step::Release(slot) => self.release(slot)?,
            Step::Scan if self.driver == Driver::ScanDropped => {}
            Step::Scan => {
                let counter = self.counter.ok_or("scan without a pass")?;
                let entry = storage.capture_next(counter);
                self.emitted
                    .extend(entry.map_err(|error| format!("scan {error:?}"))?);
            }
            Step::Complete => self.complete(None)?,
            Step::Crash | Step::Load => return Err("a standing storage takes neither".into()),
        }
        self.turn += 1;
        Ok(())
    }

    /// Runs `step` as [`act`](Self::act) does, over a storage whose volume `dev` holds and whose suffix log records each
    /// change: a `bind` reserves and streams a fill, a `publish` publishes it, a `remove` evicts the slot's entry, and
    /// `complete` takes the pass's proof. It returns whether the storage took the step: a `remove` whose record the log
    /// refuses changes nothing, and the model's turn stands.
    pub(super) fn act_attached(
        &mut self,
        dev: &mut Device<'s, 'a>,
        step: Step,
    ) -> Result<bool, String> {
        let storage = self.storage;
        match step {
            Step::Bind { slot, unit } => {
                let turn = self.turn + 1;
                self.bind((slot, unit), |key| streamed(storage, dev, (key, turn)))?;
            }
            Step::Publish(slot) => self.publish(slot, Some(dev))?,
            Step::Remove(slot) => {
                let (.., id) = *self.live.get(&slot).ok_or("remove without a member")?;
                let step = storage.evict_step(&mut budget(), |_, _| true);
                match step.map_err(|error| format!("remove {error:?}"))?.commit {
                    Some(Commit::Evicted { victim, .. }) if victim == id => {
                        self.live.remove(&slot);
                    }
                    // The hand chooses the entry, which must be the step's.
                    Some(Commit::Evicted { victim, .. }) => {
                        return Err(format!("the hand took slot {}", victim.slot_index()));
                    }
                    Some(Commit::History) => return Ok(false),
                    commit => return Err(format!("remove {commit:?}")),
                }
            }
            Step::Complete => self.complete(Some(dev.pair()))?,
            _ => return self.act(step).map(|()| true),
        }
        self.turn += 1;
        Ok(true)
    }

    /// The checkpoint entry that stands for model id `id`, and its model unit.
    pub(super) fn entry(&self, id: i64) -> Option<(&CaptureEntry, i64)> {
        let entry = self.names.entries.get(&id)?;
        Some((entry, self.names.unit(&entry.extents)?))
    }

    /// The model unit of each retired slot, with the position that the slot's own word waits for.
    pub(super) fn retired(&self) -> Result<Vec<(i64, u64)>, String> {
        let pool = self.storage.pool();
        let mut access = pool.lock().ok_or("the pool gate")?;
        let mut tables = access.tables();
        let slots = (0..SLOTS).filter(|slot| pool.gate_state(*slot).0 == SlotState::Retired);
        let retired: Option<Vec<_>> = slots
            .map(|slot| match tables.held(slot) {
                Held::Direct(extent) => {
                    let unit = self.names.unit(&[extent.bits()])?;
                    Some((unit, tables.journal().position(slot)))
                }
                _ => None,
            })
            .collect();
        access.release();
        retired.ok_or_else(|| "a retired slot of no unit".into())
    }

    /// Whether the side list that the pass in flight holds is, entry by entry, the set `side` of the model state `st`,
    /// which holds one entry at most: the list keeps an order that the set has not.
    pub(super) fn side_stands(&self, st: &Value) -> bool {
        let side = entries(st, "side");
        let side: Option<Vec<_>> = side.iter().map(|e| self.names.entry(e).cloned()).collect();
        let capture = self.storage.pool().capture_lock();
        let capture = capture.expect("no other holder");
        side.is_some_and(|side| side.len() < 2 && *capture.side_kept() == SideList::from(side))
    }

    /// The model id that `slot` is bound under, from its `bind` to its `publish`.
    pub(super) fn bound(&self, slot: usize) -> Option<i64> {
        self.bound.get(&slot).map(|(id, ..)| *id)
    }

    /// The model id that `slot` is published under, from its `publish` to its `remove`.
    pub(super) fn published(&self, slot: usize) -> Option<i64> {
        self.live.get(&slot).map(|(id, ..)| *id)
    }

    /// The proof and the checkpoint of the pass that `complete` finished, once.
    pub(super) fn finished(&mut self) -> Option<(CutIntact, &[CaptureEntry])> {
        Some((self.proof.take()?, &self.checkpoint))
    }

    /// One certification, then service until a retired slot returns, which must be `slot` alone.
    fn release(&self, slot: usize) -> Result<(), String> {
        let certified = self.storage.certify(&mut budget());
        let certified = certified.map_err(|error| format!("certify {error:?}"))?;
        if certified.certified.is_none() {
            return Err("certification left its pass unfinished".into());
        }
        let retired: Vec<usize> = (0..SLOTS)
            .filter(|slot| self.state(*slot) == SlotState::Retired)
            .collect();
        for _ in 0..SERVICES {
            let serviced = self.storage.service(&mut budget());
            serviced.map_err(|error| format!("service {error:?}"))?;
            let returned: Vec<usize> = (retired.iter().copied())
                .filter(|slot| self.state(*slot) == SlotState::Free)
                .collect();
            if !returned.is_empty() {
                return if returned == [slot] {
                    Ok(())
                } else {
                    Err(format!("release returned the slots {returned:?}"))
                };
            }
        }
        Err("release returned no slot".into())
    }

    /// Compares the storage with the model state `st`, which `step` produced, and names the first component
    /// that differs.
    pub(super) fn agree(&self, st: &Value, step: Option<Step>) -> Result<(), String> {
        let pool = self.storage.pool();
        let mut access = pool.lock().ok_or("the pool gate")?;
        let mut tables = access.tables();
        let slot_words: Vec<u64> = (0..SLOTS).map(|slot| tables.step(slot)).collect();
        let (free, raw) = (tables.extents().free_set(), tables.extents().ledger());
        // What each resident slot's tables hold of its entry, read as a scan or a removal reads it.
        let stored: Vec<Option<CaptureEntry>> = (0..SLOTS)
            .map(|slot| match pool.gate_state(slot).0 {
                SlotState::Resident => {
                    let entry = pool.capture_entry(&mut tables, slot).ok();
                    entry.map(|(entry, _)| entry)
                }
                _ => None,
            })
            .collect();
        access.release();
        // A completed owner's slot is resident ahead of its publication with a zero step word, and its
        // publication gives the slot a nonzero one: the slot's step word tells a bound entry from a live one. A
        // fill's slot is filling until its publication.
        let filled = |e: &Entry| matches!(self.bound.get(&e.slot), Some((.., Owner::Fill(_))));
        const SETS: [(&str, SlotState, bool); 3] = [
            ("live", SlotState::Resident, true),
            ("bound", SlotState::Resident, false),
            ("retiring", SlotState::Retired, false),
        ];
        let held: Vec<(Entry, SlotState, bool)> = (SETS.iter())
            .flat_map(|(set, held_as, stepped)| {
                let named = entries(st, set).into_iter();
                named.map(|e| match *set == "bound" && filled(&e) {
                    true => (e, SlotState::Filling, *stepped),
                    false => (e, *held_as, *stepped),
                })
            })
            .collect();
        // A model entry names one of the slots, and no two entries of the three sets name the same one.
        if let Some((e, ..)) = held.iter().find(|(e, ..)| e.slot >= SLOTS) {
            return Err(format!("slot {}", e.slot));
        }
        for (slot, word) in slot_words.into_iter().enumerate() {
            let (state, incarnation) = self.storage.slot_state(SlotIndex(slot)).unwrap();
            let mut named = held.iter().filter(|(e, ..)| e.slot == slot);
            let agrees = match (named.next(), named.next()) {
                (None, _) => (state, word) == (SlotState::Free, 0),
                (Some(_), Some(_)) => false,
                (Some((e, held_as, stepped)), None) => self.names.entry(e).is_some_and(|entry| {
                    let id = AllocationId::of_record_tag(entry.allocation);
                    // The removal clears the step word, where the model's retiring entry keeps its step.
                    let insert = if *held_as == SlotState::Retired {
                        0
                    } else {
                        e.insert
                    };
                    // The tables of a resident slot hold the entry its reservation took.
                    let kept =
                        *held_as != SlotState::Resident || stored[slot].as_ref() == Some(entry);
                    kept && (state, incarnation, word) == (*held_as, id.incarnation(), insert)
                        && (word != 0) == *stepped
                }),
            };
            if !agrees {
                return Err(format!("slot {slot}"));
            }
        }
        let units: BTreeSet<i64> = (st["free"].as_array().unwrap().iter())
            .map(|unit| unit.as_i64().unwrap())
            .collect();
        let is_free = |extents: &[u64]| {
            extents.iter().all(|bits| {
                let extent = ExtentLocator::from_bits(*bits);
                let (start, len) = (extent.start_unit(), u64::from(extent.len_units()));
                (free.iter()).any(|(run, held)| *run <= start && start + len <= run + held)
            })
        };
        let total: u64 = free.iter().map(|(_, held)| held).sum();
        let named = &self.names.units;
        if total != units.len() as u64
            || units.iter().any(|unit| !(0..UNITS as i64).contains(unit))
            || (named.iter()).any(|(unit, extents)| is_free(extents) != units.contains(unit))
        {
            return Err("free units".into());
        }
        let owned = [raw.reserved, raw.resident, raw.retired, raw.waste];
        let owned = owned.into_iter().try_fold(0, usize::checked_add);
        let owned = owned.ok_or("ledger")?;
        // A count whose bytes no `usize` holds is no count of the ledger.
        let ledger = ["ledgerFree", "ledgerOwned"].map(|field| {
            let units = usize::try_from(st[field].as_u64()?).ok()?;
            units.checked_mul(IO_UNIT)
        });
        if [Some(raw.free), Some(owned)] != ledger {
            return Err("ledger".into());
        }
        if self.clock() != n(st, "clock") as u64 {
            return Err("insert clock".into());
        }
        let capture = pool.capture_lock();
        let capture = capture.map_err(|error| format!("capture {error:?}"))?;
        let (cursor, batch) = (capture.cursor(), capture.batch(1));
        drop(capture);
        let abandoned = st["abandoned"].as_bool().unwrap();
        if (cursor == Err(CaptureError::Abandoned)) != abandoned {
            return Err("abandonment".into());
        }
        let phase = text(st, "phase");
        if self.stands && phase != "done" {
            return Err("phase".into());
        }
        let passing = phase == "capture" && !abandoned;
        let live = passing || self.stands;
        // An abandoned pass has no cursor to read.
        let expected = match (live, phase) {
            (true, _) => Some(Ok(n(st, "cursor") as usize)),
            (false, "capture") => None,
            (false, _) => Some(Err(CaptureError::Idle)),
        };
        if expected.is_some_and(|expected| cursor != expected) {
            return Err("cursor".into());
        }
        // The pass gives its own `t0` while it is in flight; where none is, the start's reading of the insert
        // clock stands for it.
        let held = if live {
            batch.map(|(own, _)| own).ok()
        } else {
            Some(self.t0)
        };
        if held != Some(n(st, "t0") as u64) {
            return Err("t0".into());
        }
        if !self.names.stands(st, "out", &self.emitted) {
            return Err("emitted entries".into());
        }
        let length = (self.counter).map(|counter| self.storage.capture_side_len(counter));
        // The model keeps the entries of the side list that the `complete` took out of the pass.
        let taken = self.stands || step == Some(Step::Complete);
        if passing && length != Some(Ok(entries(st, "side").len()))
            || self.stands && length != Some(Ok(0))
            || taken && !self.names.stands(st, "side", &self.saved)
        {
            return Err("side list".into());
        }
        if !self.names.stands(st, "checkpoint", &self.checkpoint) {
            return Err("checkpoint".into());
        }
        Ok(())
    }

    /// What a crash keeps of this storage: the checkpoint's entries through an encode and a decode, and the
    /// limits a load of them is held to.
    fn crash(self) -> Result<Kept, String> {
        let encoded = serde_json::to_vec(&self.checkpoint).map_err(|_| "checkpoint encoding")?;
        let checkpoint = serde_json::from_slice(&encoded).map_err(|_| "checkpoint decoding")?;
        Ok(Kept {
            limits: limits(self.storage),
            names: self.names,
            checkpoint,
        })
    }
}

/// The bytes of metadata and of body that a fill of the replay streams.
const METADATA: usize = 4;
const BODY: usize = 20;

/// The metadata and behind it the body of the fill of `key` that the model binds at `turn`: the first bytes of a digest
/// of both, so a later fill of the same key differs from an earlier one in either part.
fn content(key: &crate::index::Key, turn: i64) -> [u8; METADATA + BODY] {
    let bytes = Sha256::digest([&key[..], &turn.to_le_bytes()].concat());
    std::array::from_fn(|at| bytes[at])
}

/// A fill of `key` that the volume of `dev` has written whole with the [`content`] of `turn`, and the checkpoint entry it
/// stands for once it is published. Its pair is the one that the fixture's inputs give a deadline of `u64::MAX`: the
/// lifetime at its cap, and the deadline that cap past the earliest bound of the volume's one clock reading.
fn streamed<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    (key, turn): (crate::index::Key, i64),
) -> Result<(Owner<'s, 'a>, CaptureEntry), String> {
    let reserved = reserve(storage, &key, METADATA, BODY);
    let mut fill = reserved.map_err(|error| format!("reserve {error:?}"))?;
    dev.fill(&mut fill, &content(&key, turn));
    let mut access = storage.pool().lock().ok_or("the pool gate")?;
    let held = access.tables().held(fill.id().slot_index());
    access.release();
    let Held::Direct(locator) = held else {
        return Err("a fill of several extents".into());
    };
    let entry = CaptureEntry {
        key,
        allocation: fill.id().record_tag(),
        session: dev.pair().1,
        version: 0,
        deadline_ns: TEST_EARLIEST + u64::from(u32::MAX) * 1_000_000,
        lifetime_ms: u32::MAX,
        tail: (fill.layout().record().record_len() % IO_UNIT as u64) as u16,
        extents: vec![locator.bits()],
    };
    Ok((Owner::Fill(Box::new(fill)), entry))
}

/// Whether `media`, from the first byte of the extent that `entry` names on, holds the record that [`streamed`] wrote for
/// it at `turn`: its header, read by the record's own reader as a reader of session `reader`, names the entry's key,
/// allocation, session and version, and its metadata and its body are the [`content`] of that turn.
pub(super) fn recorded(
    storage: &Storage<TestPlatform>,
    (entry, turn): (&CaptureEntry, i64),
    reader: u64,
    media: &[u8],
) -> bool {
    let extent = ExtentLocator::from_bits(entry.extents[0]);
    let fact = SlotFact {
        incarnation: AllocationId::of_record_tag(entry.allocation).incarnation(),
        resident: true,
        fingerprint: 0,
        session: entry.session,
        version: entry.version,
        device_unit: extent.start_unit(),
        len_units: extent.len_units(),
    };
    let len_units = extent.len_units();
    let extent = media.get(..len_units as usize * IO_UNIT);
    let read = extent.and_then(|extent| {
        // The volume's read of a whole direct extent refuses a compact header, which the lens admits.
        let lengths = Some((METADATA as u32, BODY as u32));
        let whole = storage
            .record
            .claimed_whole(extent, (0, len_units), lengths);
        whole.ok()?;
        storage.record_payload(extent, entry.allocation, &fact, reader)
    });
    let content = content(&entry.key, turn);
    read.is_some_and(|(key, len, payload)| {
        (key, len as usize, payload) == (entry.key, METADATA, &content[..])
    })
}

/// What stands behind a crash, with no storage.
struct Kept {
    names: Names,
    checkpoint: Vec<CaptureEntry>,
    limits: LoadLimits,
}

impl Kept {
    /// Takes `step`, a `crash` or a `load`, and compares what is kept with the model state `st`: the
    /// checkpoint, and at a `load` the guard's verdict and the entries it admits. It names the first component
    /// that differs.
    fn agree(&self, st: &Value, step: Step) -> Result<(), String> {
        if !matches!(step, Step::Crash | Step::Load) {
            return Err(format!("no storage stands for {}", step.choice()));
        }
        if !self.names.stands(st, "checkpoint", &self.checkpoint) {
            return Err("checkpoint".into());
        }
        if step == Step::Load {
            let engine = EngineBudget::unlimited();
            let (alarm, admitted) =
                match guarded_load(self.checkpoint.clone(), self.limits, &engine) {
                    GuardedLoad::Warm(entries) => (false, entries),
                    GuardedLoad::Cold { .. } => (true, Vec::new()),
                };
            if st["alarm"] != alarm {
                return Err("load verdict".into());
            }
            if !self.names.stands(st, "bound", &admitted) {
                return Err("admitted entries".into());
            }
        }
        Ok(())
    }
}

/// Replays `json` under `driver` and returns the choice of the model's `step` each of its steps took, or the
/// first disagreement with the index of its state. A trace whose text or record is refused, and a storage of another
/// shape, give an error with no index.
fn replay(json: &str, driver: Driver) -> Result<Vec<&'static str>, String> {
    let trace = parsed(json, "capture", MODEL)?;
    let states = trace["states"].as_array().unwrap();
    let at = |i: usize| move |error: String| format!("state {i}: {error}");
    let storage = storage(SLOTS, &index_config(&[SLOTS], (1, 1), 2));
    let mut run = Replay::new(&storage, driver);
    let limits = limits(&storage);
    if (limits.payload_end, limits.reserve_units, limits.slot_count) != (UNITS as u64, 1, SLOTS) {
        return Err("the storage has another shape than the model".into());
    }
    run.agree(var(&states[0], "st"), None).map_err(at(0))?;
    let mut taken = Vec::with_capacity(states.len() - 1);
    let mut crashed = None;
    for (i, state) in states.iter().enumerate().skip(1) {
        let step = declared(&trace, i).map_err(at(i))?;
        if step == Step::Crash {
            crashed = Some(i);
            break;
        }
        let st = var(state, "st");
        run.act(step).map_err(at(i))?;
        run.agree(st, Some(step)).map_err(at(i))?;
        taken.push(step.choice());
    }
    let Some(crashed) = crashed else {
        return Ok(taken);
    };
    let kept = run.crash().map_err(at(crashed))?;
    drop(storage);
    for (i, state) in states.iter().enumerate().skip(crashed) {
        let step = declared(&trace, i).map_err(at(i))?;
        kept.agree(var(state, "st"), step).map_err(at(i))?;
        taken.push(step.choice());
    }
    Ok(taken)
}

/// Each committed trace replays with every compared observation equal after each of its recorded steps, 43
/// together: the storage after the 37 steps it stands for, and the kept checkpoint after the three `crash` and
/// three `load` steps, with the guard's verdict and the entries it admits at each `load`. The traces take each
/// of the nine choices of the model's `step`: the comparison holds the names that `step` calls, and not the draw that
/// it passes as each argument.
#[test]
fn committed_capture_traces_replay() {
    let replayed = FIXTURES.map(|(name, json)| {
        let taken = replay(json, Driver::Faithful);
        (
            name,
            taken.unwrap_or_else(|error| panic!("{name}: {error}")),
        )
    });
    let steps = replayed
        .each_ref()
        .map(|(name, taken)| (*name, taken.len()));
    assert_eq!(
        steps, STEPS,
        "each replay ran and compared every step its trace records"
    );
    let taken: BTreeSet<&str> = replayed
        .iter()
        .flat_map(|(_, taken)| taken)
        .copied()
        .collect();
    assert_eq!(
        replay_trace::step_line(std::str::from_utf8(MODEL).unwrap(), STEP),
        Ok(())
    );
    assert_eq!(
        Ok(taken),
        replay_trace::choices(STEP),
        "the traces take each choice of the model's step"
    );
    let steps: usize = steps.iter().map(|(_, steps)| steps).sum();
    assert_eq!(steps, 43);
    println!(
        "core replay: traces={} actions={steps} agreement=all",
        FIXTURES.len()
    );
}

fn fixture(name: &str) -> &'static str {
    FIXTURES
        .iter()
        .find_map(|(fixture, json)| (*fixture == name).then_some(*json))
        .unwrap()
}

/// The model state of state `i` in a trace as Quint wrote it.
fn st(trace: &mut Value, i: usize) -> &mut Value {
    &mut trace["states"][i]["captureCase::capture::st"]
}

pub(super) fn int(value: i64) -> Value {
    serde_json::json!({ "#bigint": value.to_string() })
}

pub(super) fn empty() -> Value {
    serde_json::json!({ "#set": [] })
}

/// A text of the model whose `step` holds one more choice is refused, also beside the committed declaration in a
/// comment. So is a `step` whose alternatives stand behind another choice, which the list of their names leaves out.
#[test]
fn negative_control_a_capture_model_whose_step_holds_one_more_choice_is_refused() {
    replay_trace::refuses_a_grown_step(MODEL, STEP);
    replay_trace::refuses_a_choice_ahead(STEP);
}

/// A driver that makes no call for a `scan` or for a `release` disagrees at the first state that step
/// produces: the cursor stands where it stood, and the retired slot stays retired.
#[test]
fn a_driver_that_drops_a_scan_or_a_release_fails_at_that_state() {
    for (name, driver, error) in [
        ("reuse", Driver::ScanDropped, "state 8: cursor"),
        ("visited", Driver::ScanDropped, "state 4: cursor"),
        ("reuse", Driver::ReleaseDropped, "state 5: slot 0"),
        ("visited", Driver::ReleaseDropped, "state 6: slot 0"),
    ] {
        let failed = replay(fixture(name), driver).unwrap_err();
        assert_eq!(failed, error, "{name} under {driver:?}");
    }
}

/// Each of thirty-two edits to a recorded state, made alone, fails its trace at the state it changes, on the
/// component the row names: among them an entry moved from the bound set to the live set and from the live set to
/// the bound set, a side entry at `complete` replaced by the state's live entry, an entry's insertion step in
/// each set whose entries the replay compares, a slot that two of the live, bound and retiring sets name, and a
/// slot, a free unit and a key outside the model's.
#[test]
fn an_altered_capture_trace_fails_at_the_state_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(&str, &str, Edit); 32] = [
        ("reuse", "state 1: slot 0", |trace| {
            st(trace, 1)["bound"]["#set"][0]["insert"] = int(1);
        }),
        ("reuse", "state 1: slot 0", |trace| {
            st(trace, 1)["bound"]["#set"][0]["key"] = int(1);
        }),
        ("reuse", "state 1: slot 0", |trace| {
            st(trace, 1)["bound"]["#set"][0]["id"] = int(2);
        }),
        ("reuse", "state 2: slot 0", |trace| {
            st(trace, 2)["live"]["#set"][0]["insert"] = int(2);
        }),
        ("reuse", "state 1: slot 0", |trace| {
            let bound = st(trace, 1)["bound"].clone();
            st(trace, 1)["live"] = bound;
            st(trace, 1)["bound"] = empty();
        }),
        ("reuse", "state 2: slot 0", |trace| {
            let live = st(trace, 2)["live"].clone();
            st(trace, 2)["bound"] = live;
            st(trace, 2)["live"] = empty();
        }),
        ("reuse", "state 1: free units", |trace| {
            st(trace, 1)["free"] = serde_json::json!({ "#set": [int(1), int(2)] });
        }),
        ("reuse", "state 6: free units", |trace| {
            st(trace, 6)["free"] = serde_json::json!({ "#set": [int(0), int(2), int(3)] });
        }),
        ("overflow", "state 3: ledger", |trace| {
            st(trace, 3)["ledgerOwned"] = int(1);
        }),
        ("boundExcluded", "state 3: insert clock", |trace| {
            st(trace, 3)["clock"] = int(0);
        }),
        ("boundExcluded", "state 2: t0", |trace| {
            st(trace, 2)["t0"] = int(1);
        }),
        ("overflow", "state 10: t0", |trace| {
            st(trace, 10)["t0"] = int(0);
        }),
        ("overflow", "state 10: abandonment", |trace| {
            st(trace, 10)["abandoned"] = false.into();
        }),
        ("visited", "state 7: cursor", |trace| {
            st(trace, 7)["cursor"] = int(1);
        }),
        ("reuse", "state 3: cursor", |trace| {
            st(trace, 3)["phase"] = "idle".into();
        }),
        ("visited", "state 4: emitted entries", |trace| {
            st(trace, 4)["out"] = empty();
        }),
        ("reuse", "state 4: side list", |trace| {
            st(trace, 4)["side"] = empty();
        }),
        ("reuse", "state 11: side list", |trace| {
            st(trace, 11)["side"]["#set"][0]["unit"] = int(1);
        }),
        ("reuse", "state 11: side list", |trace| {
            let live = st(trace, 11)["live"]["#set"][0].clone();
            st(trace, 11)["side"]["#set"][0] = live;
        }),
        ("visited", "state 9: checkpoint", |trace| {
            st(trace, 9)["checkpoint"] = empty();
        }),
        ("reuse", "state 12: checkpoint", |trace| {
            st(trace, 12)["checkpoint"] = empty();
        }),
        ("reuse", "state 13: load verdict", |trace| {
            st(trace, 13)["alarm"] = true.into();
        }),
        ("reuse", "state 13: admitted entries", |trace| {
            st(trace, 13)["bound"] = empty();
        }),
        ("reuse", "state 2: slot 0", |trace| {
            let live = st(trace, 2)["live"].clone();
            st(trace, 2)["retiring"] = live;
        }),
        ("reuse", "state 2: slot 3", |trace| {
            let mut outside = st(trace, 2)["live"]["#set"][0].clone();
            outside["slot"] = int(3);
            st(trace, 2)["bound"] = serde_json::json!({ "#set": [outside] });
        }),
        ("reuse", "state 1: free units", |trace| {
            st(trace, 1)["free"] = serde_json::json!({ "#set": [int(1), int(2), int(4)] });
        }),
        ("reuse", "state 2: slot 0", |trace| {
            st(trace, 2)["live"]["#set"][0]["key"] = int(256);
        }),
        ("reuse", "state 4: slot 0", |trace| {
            st(trace, 4)["retiring"]["#set"][0]["insert"] = int(2);
        }),
        ("visited", "state 4: emitted entries", |trace| {
            st(trace, 4)["out"]["#set"][0]["insert"] = int(2);
        }),
        ("reuse", "state 11: side list", |trace| {
            st(trace, 11)["side"]["#set"][0]["insert"] = int(2);
        }),
        ("reuse", "state 12: checkpoint", |trace| {
            st(trace, 12)["checkpoint"]["#set"][0]["insert"] = int(2);
        }),
        ("reuse", "state 13: admitted entries", |trace| {
            st(trace, 13)["bound"]["#set"][0]["insert"] = int(2);
        }),
    ];
    for (name, error, edit) in rows {
        let failed = replay(&altered(fixture(name), edit), Driver::Faithful).unwrap_err();
        assert_eq!(failed, error, "{name}");
    }
}

/// A trace of another model text, a trace whose recorded step count is not its recipe's length or whose state
/// count is not one more than that length, and a trace off its declared recipe are refused before or at the
/// step; a recipe entry that names a slot or a unit outside the
/// model's names no step. Two recipe entries of `reuse` that name their recorded action with another slot or unit
/// of the model's reach the driver, which refuses each by the reading it fails: `release(1)` at entry 4 by the
/// release's returned-slot check, and `bind(1,1)` at entry 5 by the unit map's guard at `bind`.
#[test]
fn a_capture_trace_of_another_model_text_state_count_or_recipe_is_refused() {
    let stale = altered(fixture("reuse"), |trace| {
        trace["#meta"]["capture"]["model_sha256"] = "stale".into();
    });
    assert_eq!(
        replay(&stale, Driver::Faithful).unwrap_err(),
        "fixture model digest"
    );
    let short = altered(fixture("reuse"), |trace| {
        trace["states"].as_array_mut().unwrap().pop();
    });
    assert_eq!(
        replay(&short, Driver::Faithful).unwrap_err(),
        "fixture steps"
    );
    let miscounted = altered(fixture("reuse"), |trace| {
        trace["#meta"]["capture"]["steps"] = 12.into();
    });
    assert_eq!(
        replay(&miscounted, Driver::Faithful).unwrap_err(),
        "fixture steps"
    );
    for (index, entry) in [
        (0, "publish(0)"),
        (7, "complete"),
        (8, "scan(1)"),
        (0, "bind(3,0)"),
        (0, "bind(0,4)"),
        (0, "bind(0,,0)"),
    ] {
        let undeclared = altered(fixture("reuse"), |trace| {
            trace["#meta"]["capture"]["recipe"][index] = entry.into();
        });
        assert_eq!(
            replay(&undeclared, Driver::Faithful).unwrap_err(),
            format!("state {}: recipe", index + 1)
        );
    }
    for (index, entry, error) in [
        (4, "release(1)", "state 5: release returned the slots [0]"),
        (5, "bind(1,1)", "state 6: bind took another extent"),
    ] {
        let argued = altered(fixture("reuse"), |trace| {
            trace["#meta"]["capture"]["recipe"][index] = entry.into();
        });
        assert_eq!(replay(&argued, Driver::Faithful).unwrap_err(), error);
    }
    let renamed = altered(fixture("reuse"), |trace| {
        trace["states"][8]["mbt::actionTaken"] = "complete".into();
    });
    assert_eq!(
        replay(&renamed, Driver::Faithful).unwrap_err(),
        "state 8: recipe"
    );
}

/// Quint makes each recipe's trace again; the committed fixture must equal it byte for byte, so the workspace
/// replay of the committed fixtures replays the model's traces.
#[test]
#[ignore = "generated capture traces; the quint lane runs it with Quint on PATH"]
fn generated_capture_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    let traces = ReplayScratch::tool("capture", "capture_fixtures", &[]);
    let mut steps = 0;
    for (name, committed) in FIXTURES {
        let generated = traces.trace(name);
        assert!(
            generated == committed,
            "{name}: the committed trace differs from the model's"
        );
        let taken = replay(&generated, Driver::Faithful);
        steps += taken
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .len();
    }
    println!(
        "core replay: traces={} actions={steps} agreement=all",
        FIXTURES.len()
    );
}
