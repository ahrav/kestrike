//! Replays the prefix model's committed traces against the checkpoint's possibly-named set, its Publish, its Confirm
//! and its slot reader.
//!
//! Each trace under `prefix_replay_fixtures` is one registered run of `quint/prefix.qnt`, its recipe as the unchanged
//! model takes it: seven traces of 45 steps. The world is one shared store double, one client, one [`PossiblyNamed`]
//! under a layout of three slots and an image of the layout's prefix. The model starts with slot 0 named by its
//! capture 0, so the driver first publishes a capture into slot 0, builds the tenure's set anew over the record that
//! names it and reads the record again; that setup is no step.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `capture(n)`, accepted | `StagedCheckpoint::new`, each unit landed in the image and read back, then `publish` |
//! | `capture(n)`, refused | the constructor's refusal: `NoFreeSlot`, or `Entries` past the layout's cap |
//! | `confirm` | `confirm` over the read the host holds |
//! | `apply` | the store's application inside that `publish` or `confirm`, or of one write the store parked |
//! | `succeed` | the call's acknowledged reply, which the host adopts |
//! | `unresolved` | none: the write's unknown reply came at its submission |
//! | `read` | the client's read of the shard record |
//! | `recover` | a [`SlotReader`] of the stored record's checkpoint, cut and chain over the image, and its load |
//!
//! Where the `apply` of a write directly follows its submission, one `publish` or `confirm` spans the submission, the
//! `apply` and the `succeed`. The call is open from the submission's state on: the driver makes it at the `apply` and
//! hands its reply to the host at the `succeed`. Every other write is delayed: the driver makes its call at the
//! submission, and the store parks the write and answers unknown. A later `apply`, which three of these eight writes
//! have, sends the store that one write again, under its condition. `recover` makes no Confirm ahead of its read.
//!
//! # What is compared
//!
//! After each step, and at the initial state, every variable of the model but the five of [`LEFT`]:
//!
//! - `named`, `namedId` and `ver`: the stored record's slot, capture and version. `committed`: the writes the store
//!   committed. `inflight`: the parked writes as the store received them, and an open call's write as the slot, the
//!   capture and the version its call is about to hand the store.
//! - `known`, `knownNamed` and `knownId`: the version, slot and capture of the read the host holds. `succeeded`: the
//!   writes whose success the host adopted.
//! - `possible` and `quar`: the set's slots and its quarantine, at each state outside an open call. The driver makes
//!   an open call at its `apply`, so the set has not taken the write at the submission and has settled at the `apply`,
//!   and the two are compared at neither: 16 of the 52 states.
//! - `content`: for each slot, the capture whose staged units its leading bytes equal. `written` and `submits`: the
//!   stages made, each by its slot, its data units and its capture, and their count.
//! - `ev`: at a `capture`, whether the constructor staged or which refusal it gave. `recovered`: at `recover`, warm
//!   where the load has no damage and its verdict is warm, whose entries must be the named capture's.
//!
//! `succeeded`, `submits` and the capture in `written` are the driver's own: the replies it adopted and the stages the
//! constructor gave it. `committed` is the writes at whose `apply` the store's count of commits rose, and `ev` is the
//! recipe's action at each step but a `capture`. A refused capture returns no stage, so the driver has no unit to
//! land.
//!
//! The model counts versions, captures and writes from the setup's: a model version is the record's less the setup's,
//! and a model capture is the code's capture number less one. A model entry is one checkpoint unit of 41 rows, so the
//! model's cap of two entries is the layout's cap of 82 rows. The model's initial `content` gives every slot capture
//! 0; at slots 1 and 2 that stands for the bytes the image was made with.
//!
//! `pending` is compared at no state. The model's holds the own writes whose reply the host awaits, and the set keeps
//! an own write pending until a success settles the set or a later write of its slot supersedes it. One case holds
//! the two counts at the seven states outside an open call where they differ.
//!
//! # What is not reached
//!
//! No trace takes `stale`: a written slot never becomes free in the unchanged model, so no later capture writes it.
//! No write is submitted at a version the record has passed, so no call returns the store's refusal. No parked write
//! commits when it is applied, each `read` returns the record the host already holds, no success leaves the set
//! unshrunk, and every `recover` is warm.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value, json};

use super::IO_UNIT;
use super::checkpoint::tests::{
    Inline, SESSION, cut, drive, entry, land, layout, load_limits, own, read, seeded,
};
use super::checkpoint::{
    CaptureEpoch, Checkpoint, PLANT, PlacementRefusal, Plant, PossiblyNamed, ReserveRefusal,
    SlotReader, StageRefusal, StagedCheckpoint, WriteRefused, confirm, publish,
};
use super::device::BlockWrite;
use super::keyops_replay_tests::plain;
use super::ledger::EngineBudget;
use super::record::Crc32c;
use super::recovery::checkpoint_tests::routing;
use super::recovery::{CaptureEntry, GuardedLoad};
use super::store::sim::{Arm, MemLog, Shared};
use super::store::{Client, Key, Read, Store, StoreError, Version, Write};
use super::store_tests::{client, shard, stored};
use crate::failover::records::{NamedCheckpoint, Record, ShardRecord, UNIT_ENTRIES};
use crate::failover::retire::Target;
use crate::replay_trace::{Trace, edited, fixtures, opened};

const FIXTURES: [(&str, &str); 7] = fixtures![
    "prefix_replay_fixtures";
    "slotsExhausted", "entriesAboveCap", "cxA2", "cxA2f", "confirmExact", "ceWarm", "ceE4",
];
/// The steps each committed trace records, in the order of `FIXTURES`; 45 together.
const STEPS: [usize; 7] = [3, 2, 7, 8, 10, 4, 11];
/// The steps of the committed traces that take each action of the model.
const TAKEN: [(&str, usize); 8] = [
    ("capture", 16),
    ("apply", 11),
    ("succeed", 8),
    ("unresolved", 2),
    ("read", 3),
    ("confirm", 3),
    ("stale", 0),
    ("recover", 2),
];
/// The variables of the model that the replay compares at no state.
const LEFT: [&str; 5] = ["nextId", "pending", "prior", "priorSubmits", "turn"];
const MODEL: &[u8] = include_bytes!("../../../../quint/prefix.qnt");
/// What Quint puts ahead of a variable's name in a trace.
const PREFIX: &str = "prefixCase::prefix::";
/// The byte the image is made of ahead of every write.
const UNWRITTEN: u8 = 0xEE;

/// How the replay runs: as the module doc says, or with the one departure a control makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    /// The driver opens a Confirm and never calls it.
    ConfirmDropped,
    /// The driver stages a capture and lands none of its units.
    LandingDropped,
    /// The store applies a write whatever its condition.
    Unconditional,
    /// The set takes a write of unknown outcome for one that was never sent.
    UnknownAbandoned,
}

/// The model's `Pub`: an own write by its number, the slot and capture it names and the version it is made at.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Own {
    id: i64,
    slot: i64,
    capture: i64,
    at: i64,
}

/// The model's record of a capture's units: the slot, the capture's entries and the capture.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Written {
    #[serde(rename = "#tup")]
    of: (i64, i64, i64),
}

/// The variables of the model the replay reads: a trace's state, or what the code holds in the model's terms.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    named: i64,
    named_id: i64,
    ver: i64,
    known: i64,
    known_named: i64,
    known_id: i64,
    recovered: String,
    possible: BTreeSet<i64>,
    quar: BTreeSet<i64>,
    inflight: BTreeSet<Own>,
    committed: BTreeSet<i64>,
    succeeded: BTreeSet<i64>,
    content: BTreeMap<i64, i64>,
    written: BTreeSet<Written>,
    submits: usize,
    ev: String,
}

/// The model's own variables at `state`, by name, with each set as an array and each map as an object.
fn variables(state: &Value) -> serde_json::Map<String, Value> {
    let own = |(name, value): (&String, &Value)| {
        let mut value = value.clone();
        plain(&mut value);
        Some((name.strip_prefix(PREFIX)?.to_owned(), value))
    };
    state.as_object().unwrap().iter().filter_map(own).collect()
}

/// One step of a recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Capture(u64),
    Apply(i64),
    Succeed(i64),
    Unresolved(i64),
    Read,
    Confirm,
    Recover,
}

impl Step {
    /// The step a recipe entry calls by its action's name in `prefix.qnt` and its argument.
    fn parse(entry: &str) -> Option<(&str, Self)> {
        let (action, argument) = match entry.split_once('(') {
            Some((action, rest)) => (action, Some(rest.strip_suffix(')')?)),
            None => (entry, None),
        };
        let step = match (action, argument) {
            ("capture", Some(entries)) => Self::Capture(entries.parse().ok()?),
            ("applyId", Some(id)) => Self::Apply(id.parse().ok()?),
            ("succeedId", Some(id)) => Self::Succeed(id.parse().ok()?),
            ("unresolvedId", Some(id)) => Self::Unresolved(id.parse().ok()?),
            ("read", None) => Self::Read,
            ("confirm", None) => Self::Confirm,
            ("recover", None) => Self::Recover,
            _ => return None,
        };
        Some((action, step))
    }

    /// The model's action, which its state names in `ev` unless a capture is refused.
    fn action(self) -> &'static str {
        match self {
            Self::Capture(_) => "capture",
            Self::Apply(_) => "apply",
            Self::Succeed(_) => "succeed",
            Self::Unresolved(_) => "unresolved",
            Self::Read => "read",
            Self::Confirm => "confirm",
            Self::Recover => "recover",
        }
    }
}

/// The steps of `trace`'s recipe, each of which must call the action Quint recorded for its state.
fn steps(trace: &Trace) -> Result<Vec<Step>, String> {
    let recipe = trace.meta["recipe"].as_array().ok_or("fixture recipe")?;
    if recipe.len() + 1 != trace.states.len() {
        return Err("fixture recipe".into());
    }
    let step = |(at, (entry, state)): (usize, (&Value, &Value))| {
        let called = entry.as_str().and_then(Step::parse);
        let step = called.filter(|(action, _)| state["mbt::actionTaken"] == *action);
        step.map(|(_, step)| step)
            .ok_or_else(|| format!("state {}: recipe", at + 1))
    };
    let entries = recipe.iter().zip(&trace.states[1..]);
    entries.enumerate().map(step).collect()
}

/// What the driver acts on: it takes each part from here at each call and holds a borrow of none.
struct World {
    store: Shared,
    client: Client<Shared, MemLog>,
    possible: PossiblyNamed,
    /// The prefix the set's layout maps, a double of the device.
    image: Vec<u8>,
    own: Target,
}

impl World {
    fn new() -> Self {
        let store = seeded();
        let layout = layout(3);
        Self {
            client: client(&store),
            store,
            possible: PossiblyNamed::new((shard(), SESSION), layout, None),
            image: vec![UNWRITTEN; layout.units as usize * IO_UNIT],
            own: own(),
        }
    }

    /// The writes of the shard record that the store committed.
    fn commits(&self) -> usize {
        self.store.0.borrow().commit_count(&Key::Shard(shard()))
    }

    /// The bytes of slot `slot`.
    fn slot(&self, slot: u32) -> &[u8] {
        let layout = self.possible.layout();
        let first = layout.prefix_unit(slot, 0).unwrap() as usize * IO_UNIT;
        &self.image[first..][..layout.slot_units as usize * IO_UNIT]
    }

    /// Stages model capture `id` of `entries` entries.
    fn stage(&mut self, id: i64, entries: u64) -> Result<StagedCheckpoint, StageRefusal> {
        let checkpoint = Checkpoint {
            shard: shard(),
            session: SESSION,
            capture: number(id),
        };
        StagedCheckpoint::new(
            (Crc32c::detect(), BlockWrite::Atomic),
            &mut self.possible,
            (checkpoint, &rows(id, entries)),
            &EngineBudget::unlimited(),
        )
    }
}

/// The code's number of model capture `id`.
fn number(id: i64) -> u32 {
    u32::try_from(id + 1).unwrap()
}

/// The rows of model capture `id` of `entries` entries, a checkpoint unit each. No two captures share a row.
fn rows(id: i64, entries: u64) -> Vec<CaptureEntry> {
    let rows = 0..entries * UNIT_ENTRIES;
    rows.map(|at| entry(at as usize, number(id), 8 * at))
        .collect()
}

/// The slot and the model capture that `checkpoint` names.
fn names(checkpoint: Option<NamedCheckpoint>) -> (i64, i64) {
    let named = checkpoint.expect("the record names a checkpoint from the setup on");
    (named.slot.into(), i64::from(named.capture) - 1)
}

/// A Publish of its stage, or a Confirm where it has none, from its submission to its reply.
struct Call {
    id: i64,
    stage: Option<StagedCheckpoint>,
    reply: Option<Read<ShardRecord>>,
}

impl Call {
    fn make(
        &mut self,
        world: &mut World,
        held: &Read<ShardRecord>,
    ) -> Result<Read<ShardRecord>, WriteRefused> {
        let (client, possible) = (&mut world.client, &mut world.possible);
        let Some(stage) = &mut self.stage else {
            return confirm(client, possible, held, world.own);
        };
        let tenure = (world.own, held.value().checkpoint);
        let proof = cut(stage.named().capture);
        let proof = (&proof, CaptureEpoch::default());
        publish(client, possible, held, tenure, proof, stage)
    }
}

/// A stage a capture made, with its units as it staged them.
struct Staged {
    slot: u32,
    capture: i64,
    units: Vec<u8>,
}

/// One host's steps over a [`World`] and what it holds of them.
struct Driver {
    fault: Fault,
    /// The record's version at the model's start.
    start: u64,
    held: Read<ShardRecord>,
    /// The number of the next write, and of the capture that submits it.
    next: i64,
    /// The setup's stage, then each capture's.
    stages: Vec<Staged>,
    /// The call from its submission to its `succeed`. It holds its reply from its `apply` on.
    open: Option<Call>,
    /// A copy of each write the store parked and no `apply` took. The store applies its own only at a release, which
    /// takes every parked write at once, so the driver sends the copy of the one an `apply` names.
    parked: BTreeMap<i64, (Key, Write)>,
    /// The writes answered unknown that no `unresolved` took.
    unknown: BTreeSet<i64>,
    committed: BTreeSet<i64>,
    succeeded: BTreeSet<i64>,
    recovered: &'static str,
    ev: &'static str,
}

impl Driver {
    /// The model's start over `world`: a capture published into slot 0 as write and capture 0, the tenure's set built
    /// anew over the record that names it, and a read behind it.
    fn new(world: &mut World, fault: Fault) -> Self {
        let held = read(&mut world.client);
        let mut driver = Self {
            fault,
            start: 0,
            held,
            next: 1,
            stages: Vec::new(),
            open: None,
            parked: BTreeMap::new(),
            unknown: BTreeSet::new(),
            committed: BTreeSet::new(),
            succeeded: BTreeSet::new(),
            recovered: "none",
            ev: "init",
        };
        let mut stage = world.stage(0, 1).unwrap();
        driver.land(world, 0, &mut stage);
        let mut setup = Call {
            id: 0,
            stage: Some(stage),
            reply: None,
        };
        let named = setup.make(world, &driver.held).unwrap().value().checkpoint;
        let layout = *world.possible.layout();
        world.possible = PossiblyNamed::new((shard(), SESSION), layout, named);
        driver.held = read(&mut world.client);
        driver.start = driver.held.version().get();
        driver
    }

    /// Keeps `stage`, capture `id`'s, then writes each of its units into the image and reads it back.
    fn land(&mut self, world: &mut World, id: i64, stage: &mut StagedCheckpoint) {
        let units = stage.units().iter().flat_map(|unit| unit.iter());
        self.stages.push(Staged {
            slot: stage.slot(),
            capture: id,
            units: units.copied().collect(),
        });
        // The setup's stage lands under every fault, since a Publish refuses a unit that was not read back.
        if id == 0 || self.fault != Fault::LandingDropped {
            let layout = *world.possible.layout();
            land(&layout, stage, &mut world.image);
        }
    }

    /// Takes `step`, which the trace's step `next` follows.
    fn step(&mut self, world: &mut World, step: Step, next: Option<Step>) -> Result<(), String> {
        self.ev = step.action();
        if let Some(call) = &self.open
            && ![Step::Apply(call.id), Step::Succeed(call.id)].contains(&step)
        {
            return Err(format!("{} inside call {}", self.ev, call.id));
        }
        match step {
            Step::Capture(entries) => match world.stage(self.next, entries) {
                Ok(mut stage) => {
                    self.land(world, self.next, &mut stage);
                    self.submit(world, Some(stage), next)?;
                }
                Err(refusal) => self.ev = refused(refusal)?,
            },
            Step::Confirm => self.submit(world, None, next)?,
            Step::Apply(id) => self.apply(world, id)?,
            Step::Succeed(id) => {
                let reply = self.open.take().and_then(|call| call.reply);
                self.held = reply.ok_or("succeed of a write with no acknowledged reply")?;
                self.succeeded.insert(id);
            }
            Step::Unresolved(id) => {
                let unknown = self.unknown.remove(&id);
                unknown.then_some(()).ok_or("the write has a known reply")?;
            }
            Step::Read => self.held = read(&mut world.client),
            Step::Recover => self.recovered = recover(world)?,
        }
        Ok(())
    }

    /// Submits the next write: a Publish of `stage`, or a Confirm of the held read. The call stays open where the trace
    /// applies the write next; otherwise the store parks the write, and the call ends unknown.
    fn submit(
        &mut self,
        world: &mut World,
        stage: Option<StagedCheckpoint>,
        next: Option<Step>,
    ) -> Result<(), String> {
        let (id, reply) = (self.next, None);
        self.next += 1;
        let mut call = Call { id, stage, reply };
        if next == Some(Step::Apply(id)) {
            self.open = Some(call);
            return Ok(());
        }
        world.store.schedule(Arm::Hold);
        let reply = call.make(world, &self.held);
        if reply != Err(WriteRefused::Store(StoreError::Unknown)) {
            return Err(format!("parked write {id}: {reply:?}"));
        }
        let store = world.store.0.borrow();
        let write = store.parked().back().ok_or("the store parked no write")?;
        self.parked.insert(id, write.clone());
        self.unknown.insert(id);
        Ok(())
    }

    /// The store applies write `id`: the open call's, which the driver makes here, or one it parked.
    fn apply(&mut self, world: &mut World, id: i64) -> Result<(), String> {
        let before = world.commits();
        if self.fault == Fault::Unconditional {
            world.store.schedule(Arm::DoubleWin);
        }
        match &mut self.open {
            Some(call) if call.stage.is_none() && self.fault == Fault::ConfirmDropped => {}
            Some(call) => {
                let reply = call.make(world, &self.held);
                call.reply = Some(reply.map_err(|error| format!("write {id}: {error:?}"))?);
            }
            None => {
                let parked = self.parked.remove(&id);
                let (key, write) = parked.ok_or("apply of a write not parked")?;
                world.store.write(&key, &write);
            }
        }
        if world.commits() > before {
            self.committed.insert(id);
        }
        Ok(())
    }

    /// The model's variables as the store, the host, the set and the image hold them.
    fn observe(&self, world: &World) -> State {
        let at = |version: Version| version.get() as i64 - self.start as i64;
        let own = |id, checkpoint, expect| {
            let (slot, capture) = names(checkpoint);
            let at = at(expect);
            Own {
                id,
                slot,
                capture,
                at,
            }
        };
        let parked = self.parked.iter().map(|(&id, (_, write))| {
            let Write::Exact { expect, value } = write else {
                panic!("an own write is an exact-version write")
            };
            own(id, ShardRecord::decode(value).unwrap().checkpoint, *expect)
        });
        let held = self.held.value().checkpoint;
        let unsent = self.open.iter().filter(|call| call.reply.is_none());
        let unsent = unsent.map(|call| {
            let staged = call.stage.as_ref().map(StagedCheckpoint::named);
            own(call.id, staged.or(held), self.held.version())
        });
        let content = |slot: u32| {
            let bytes = world.slot(slot);
            let mut staged = self.stages.iter();
            let staged = staged.find(|of| of.slot == slot && bytes.starts_with(&of.units));
            let unwritten = bytes.iter().all(|&byte| byte == UNWRITTEN);
            let capture = staged.map(|of| of.capture).or(unwritten.then_some(0));
            (slot.into(), capture.unwrap_or(-1))
        };
        let written = self.stages[1..].iter().map(|of| {
            let entries = of.units.len() / IO_UNIT - 1;
            let of = (of.slot.into(), entries as i64, of.capture);
            Written { of }
        });
        let (version, record) = stored(&world.store);
        let (named, named_id) = names(record.checkpoint);
        let (known_named, known_id) = names(held);
        let slots = |slots: &[u32]| slots.iter().map(|&slot| slot.into()).collect();
        State {
            named,
            named_id,
            ver: at(version),
            known: at(self.held.version()),
            known_named,
            known_id,
            recovered: self.recovered.into(),
            possible: slots(&world.possible.slots()),
            quar: slots(world.possible.quarantined()),
            inflight: parked.chain(unsent).collect(),
            committed: self.committed.clone(),
            succeeded: self.succeeded.clone(),
            content: (0..world.possible.layout().slots).map(content).collect(),
            written: written.collect(),
            submits: self.stages.len() - 1,
            ev: self.ev.into(),
        }
    }

    /// Compares the model's state `st` with what the code holds and names the first variable that differs. The driver
    /// makes an open call at its `apply`: ahead of it the set lacks the write that the model's holds, and behind it the
    /// set has settled where the model's settles at the `succeed`. So the set's two variables stand uncompared while a
    /// call is open.
    fn agree(&self, world: &World, st: &State) -> Result<(), String> {
        let own = self.observe(world);
        let open = self.open.is_some();
        let compared = [
            ("named", own.named == st.named),
            ("namedId", own.named_id == st.named_id),
            ("ver", own.ver == st.ver),
            ("committed", own.committed == st.committed),
            ("inflight", own.inflight == st.inflight),
            ("known", own.known == st.known),
            ("knownNamed", own.known_named == st.known_named),
            ("knownId", own.known_id == st.known_id),
            ("succeeded", own.succeeded == st.succeeded),
            ("possible", open || own.possible == st.possible),
            ("quar", open || own.quar == st.quar),
            ("content", own.content == st.content),
            ("written", own.written == st.written),
            ("submits", own.submits == st.submits),
            ("ev", own.ev == st.ev),
            ("recovered", own.recovered == st.recovered),
        ];
        match compared.iter().find(|(_, agrees)| !agrees) {
            Some((variable, _)) => Err((*variable).into()),
            None => Ok(()),
        }
    }
}

/// The model's name of a refused capture.
fn refused(refusal: StageRefusal) -> Result<&'static str, String> {
    match refusal {
        StageRefusal::Reserve(ReserveRefusal::Placement(PlacementRefusal::NoFreeSlot)) => {
            Ok("refusedSlot")
        }
        StageRefusal::Reserve(ReserveRefusal::Placement(PlacementRefusal::Entries { .. })) => {
            Ok("refusedEntries")
        }
        refusal => Err(format!("capture {refusal:?}")),
    }
}

/// The model's name of the load of the checkpoint the stored record names, read from the image alone: a warm load
/// holds the named capture's entries.
fn recover(world: &World) -> Result<&'static str, String> {
    let (_, record) = stored(&world.store);
    let named = record
        .checkpoint
        .ok_or("recover with no checkpoint named")?;
    let captured = rows(i64::from(named.capture) - 1, u64::from(named.units) - 1);
    let mut reader = SlotReader::new(
        Crc32c::detect(),
        world.possible.layout(),
        shard(),
        (named, record.cut, record.ancestry.as_slice()),
        SESSION,
        (load_limits(captured.len()), &EngineBudget::unlimited()),
        routing(4),
    )
    .map_err(|refusal| format!("recover {refusal:?}"))?;
    drive(&mut reader, &world.image, |_| 0);
    let slot = Inline::load(reader);
    match (&slot.damage, slot.load()) {
        (None, GuardedLoad::Warm(entries)) if entries == captured => Ok("warm"),
        (None, GuardedLoad::Warm(_)) => Err("recover loaded other entries".into()),
        _ => Ok("cold"),
    }
}

/// What a replay to the last state gives.
#[derive(Debug)]
struct Replayed {
    steps: Vec<Step>,
    /// At each state outside a call, the count of the model's `pending` and of the set's pending writes.
    pending: Vec<Option<(usize, usize)>>,
}

/// Replays `json` under `fault`, or names the first state that disagrees and its variable. A trace of another model
/// text or step count, or whose recipe calls another action than Quint recorded, is refused ahead of the world.
fn replay(json: &str, fault: Fault) -> Result<Replayed, String> {
    let trace = opened::<i64>(json, MODEL, "prefix")?;
    let steps = steps(&trace)?;
    let mut world = World::new();
    let mut driver = Driver::new(&mut world, fault);
    PLANT.set((fault == Fault::UnknownAbandoned).then_some(Plant::AbandonUnknown));
    let mut state = |i: usize| {
        if let Some(step) = i.checked_sub(1) {
            driver.step(&mut world, steps[step], steps.get(i).copied())?;
        }
        let variables = variables(&trace.states[i]);
        let pending = variables["pending"].as_array().unwrap().len();
        let model = State::deserialize(Value::Object(variables));
        let model = model.map_err(|error| format!("model state: {error}"))?;
        driver.agree(&world, &model)?;
        let outside = driver.open.is_none();
        Ok(outside.then(|| (pending, world.possible.pending_count())))
    };
    let pending: Result<_, _> = (0..=steps.len())
        .map(|i| state(i).map_err(|error: String| format!("state {i}: {error}")))
        .collect();
    PLANT.set(None);
    let pending = pending?;
    Ok(Replayed { steps, pending })
}

fn trace(name: &str) -> &'static str {
    let mut named = FIXTURES.iter().filter(|(trace, _)| *trace == name);
    named.next().unwrap().1
}

/// Each committed trace replays to its last state with every compared variable equal at each of its states, 45 steps
/// together, which take each action of the model as [`TAKEN`] counts them. The set is compared at 36 of the 52 states.
#[test]
fn committed_prefix_traces_replay() {
    let (mut actions, mut states) = (Vec::new(), Vec::new());
    for ((name, json), steps) in FIXTURES.into_iter().zip(STEPS) {
        let replayed = replay(json, Fault::None).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(replayed.steps.len(), steps, "{name}");
        actions.extend(replayed.steps.into_iter().map(Step::action));
        states.extend(replayed.pending);
    }
    let taken =
        TAKEN.map(|(action, _)| (action, actions.iter().filter(|of| **of == action).count()));
    assert_eq!(taken, TAKEN);
    let outside = states.iter().flatten().count();
    assert_eq!(
        (states.len(), outside),
        (52, 36),
        "states, and those outside a call"
    );
}

/// The one difference between the model and the set, which no comparison reads: a write answered unknown leaves the
/// model's `pending` and stays in the set's, and a success that settles the set drops an earlier write from the set's
/// and not from the model's. The two counts differ at these seven states outside a call and at no other.
#[test]
fn the_model_and_the_set_count_other_pending_writes_at_seven_states() {
    let mut differ = Vec::new();
    for (name, json) in FIXTURES {
        let pending = replay(json, Fault::None).unwrap().pending;
        for (i, counts) in pending.into_iter().enumerate() {
            let apart = counts.filter(|(model, set)| model != set);
            differ.extend(apart.map(|counts| (name, i, counts)));
        }
    }
    let counts = [
        ("cxA2", 2, (0, 1)),
        ("cxA2", 3, (0, 1)),
        ("cxA2f", 2, (0, 1)),
        ("cxA2f", 3, (0, 1)),
        ("confirmExact", 8, (1, 0)),
        ("confirmExact", 9, (2, 1)),
        ("confirmExact", 10, (2, 1)),
    ];
    assert_eq!(differ, counts);
}

/// A driver that makes no Confirm or lands no unit, a store that applies a write whatever its condition and a set
/// that abandons a write of unknown outcome each fail at the first state that shows it.
#[test]
fn a_dropped_call_an_unconditional_store_and_an_abandoned_write_fail_at_their_states() {
    for (name, fault, error) in [
        ("cxA2", Fault::ConfirmDropped, "state 5: ver"),
        ("ceWarm", Fault::LandingDropped, "state 1: content"),
        ("cxA2f", Fault::Unconditional, "state 8: named"),
        ("cxA2", Fault::UnknownAbandoned, "state 1: possible"),
    ] {
        assert_eq!(replay(trace(name), fault).unwrap_err(), error, "{fault:?}");
    }
}

/// One edit of one recorded variable, for each variable the replay compares, fails its trace at the edited state on
/// that variable. `inflight` has a second row, at a state inside a call, whose write the store has not received.
#[test]
fn an_altered_prefix_trace_fails_at_the_state_and_the_variable_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(&str, usize, &str, Edit); 17] = [
        ("cxA2f", 8, "named", |v| *v = json!(1)),
        ("ceWarm", 2, "namedId", |v| *v = json!(0)),
        ("confirmExact", 10, "ver", |v| *v = json!(3)),
        ("cxA2", 7, "committed", |v| *v = json!({ "#set": [1, 2] })),
        ("confirmExact", 9, "inflight", |v| {
            v["#set"][1]["at"] = json!(1);
        }),
        ("confirmExact", 1, "inflight", |v| {
            v["#set"][0]["slot"] = json!(2);
        }),
        ("cxA2", 6, "known", |v| *v = json!(0)),
        ("confirmExact", 8, "knownNamed", |v| *v = json!(1)),
        ("confirmExact", 8, "knownId", |v| *v = json!(1)),
        ("ceE4", 6, "succeeded", |v| *v = json!({ "#set": [1] })),
        ("cxA2", 2, "possible", |v| *v = json!({ "#set": [0] })),
        ("ceE4", 9, "quar", |v| *v = json!({ "#set": [1] })),
        ("confirmExact", 6, "content", |v| {
            v["#map"][0][1] = json!(0);
        }),
        ("entriesAboveCap", 1, "written", |v| {
            v["#set"][0]["#tup"][1] = json!(1);
        }),
        ("slotsExhausted", 3, "submits", |v| *v = json!(3)),
        ("slotsExhausted", 3, "ev", |v| {
            *v = "refusedEntries".into();
        }),
        ("ceWarm", 4, "recovered", |v| *v = "cold".into()),
    ];
    let recorded: Value = serde_json::from_str(trace("cxA2")).unwrap();
    let recorded = variables(&recorded["states"][0]);
    let compared = recorded.keys().map(String::as_str);
    let compared: BTreeSet<&str> = compared.filter(|name| !LEFT.contains(name)).collect();
    let changed: BTreeSet<&str> = rows.iter().map(|(_, _, variable, _)| *variable).collect();
    assert_eq!(changed, compared, "each compared variable has its edit");
    for (name, state, variable, edit) in rows {
        let json = edited(trace(name), |trace| {
            edit(&mut trace["states"][state][format!("{PREFIX}{variable}")]);
        });
        let failed = replay(&json, Fault::None).unwrap_err();
        assert_eq!(failed, format!("state {state}: {variable}"), "{name}");
    }
}

/// A trace of another model text or step count and one whose recipe calls another action than Quint recorded, at its
/// last step as well, are refused ahead of the replay. An entry that calls the recorded action with another argument
/// is replayed and fails at its own state, unless it is a refused capture, whose entries no variable holds.
#[test]
fn a_prefix_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    type Edit = fn(&mut Value);
    let rows: [(&str, Edit); 6] = [
        ("fixture model digest", |trace| {
            trace["#meta"]["prefix"]["model_sha256"] = "stale".into();
        }),
        ("fixture length", |trace| {
            trace["states"].as_array_mut().unwrap().pop();
        }),
        ("state 4: recipe", |trace| {
            trace["#meta"]["prefix"]["recipe"][3] = "read".into();
        }),
        ("state 7: recipe", |trace| {
            trace["states"][7]["mbt::actionTaken"] = "succeedId".into();
        }),
        ("state 1: written", |trace| {
            trace["#meta"]["prefix"]["recipe"][0] = "capture(2)".into();
        }),
        ("state 7: apply of a write not parked", |trace| {
            trace["#meta"]["prefix"]["recipe"][6] = "applyId(2)".into();
        }),
    ];
    for (error, edit) in rows {
        let failed = replay(&edited(trace("cxA2"), edit), Fault::None).unwrap_err();
        assert_eq!(failed, error);
    }
}

/// Quint makes each recipe's trace again; the committed trace must equal it byte for byte, so the workspace's replay
/// of the committed traces replays the model's.
#[test]
#[ignore = "generated prefix traces; the quint lane runs it with Quint on PATH"]
fn generated_prefix_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    let made = ReplayScratch::tool("prefix", "prefix_fixtures", &[]);
    let mut actions = 0;
    for (name, committed) in FIXTURES {
        let generated = made.trace(name);
        assert!(
            generated == committed,
            "{name}: the committed trace differs from the model's"
        );
        let replayed = replay(&generated, Fault::None);
        let replayed = replayed.unwrap_or_else(|error| panic!("{name}: {error}"));
        actions += replayed.steps.len();
    }
    println!(
        "core replay: traces={} actions={actions} agreement=all",
        FIXTURES.len()
    );
}
