//! Replays the prefix model's committed traces against the checkpoint's possibly-named set, its Publish, its Confirm
//! and its slot reader.
//!
//! The model starts with slot 0 named by its capture 0, so the driver first publishes a capture into slot 0, builds the
//! tenure's set anew over the record that names it and reads the record again; that setup is no step.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `capture(n)`, accepted | `StagedCheckpoint::new`, each unit landed in the image and read back, then `publish` |
//! | `capture(n)`, refused | the constructor's refusal: `NoFreeSlot`, or `Entries` past the layout's cap |
//! | `drain` | the tenure's set built again by `PossiblyNamed::drained`, ahead of its first write |
//! | `placed(n,false)` | the calls of an accepted `capture(n)` |
//! | `placed(n,true)` | the same, with `PossiblyNamed::stray` behind the stage and ahead of its `publish` |
//! | `place(n)` | `StagedCheckpoint::new`, which reserves the stage's slot in the set |
//! | `writeUnits(s)` | each unit of that stage landed in the image and read back, and `PossiblyNamed::stray` where `s` |
//! | `publish` | `publish` of that stage |
//! | `confirm` | `confirm` over the read the host holds |
//! | `apply` | the double's application inside that `publish` or `confirm`, or of one write [`Parking`] kept |
//! | `succeed` | the call's acknowledged reply, which the host adopts |
//! | `unresolved` | none: the write's unknown reply came at its submission |
//! | `read` | the client's one read of the shard record |
//! | `recover` | a [`SlotReader`] of the stored record's checkpoint, cut and chain over the image, and its load |
//!
//! # What is compared
//!
//! After each step, and at the initial state, every variable of the model but the seven of [`LEFT`], and but `possible`
//! and `quar` inside an open call:
//!
//! - `named`, `namedId` and `ver`: the stored record's slot, capture and version. `committed`: the writes the store
//!   committed. `inflight`: the writes parked, as the store received them, and an open call's write as the slot, the
//!   capture and the version its call is about to hand the store.
//! - `known`, `knownNamed` and `knownId`: the version, slot and capture of the read the host holds. `succeeded`: the
//!   writes whose success the host adopted.
//! - `possible` and `quar`: the set's slots and its quarantine. `reuses`: whether the set takes a quarantined slot
//!   again (`PossiblyNamed::reuses`).
//! - `content`: for each slot, the capture whose staged units its leading bytes equal. `written` and `submits`: the
//!   stages made, each by its slot, its data units and its capture, and their count.
//! - `ev`: at a `capture`, whether the constructor staged or which refusal it gave. `recovered`: at `recover`, warm
//!   where the load has no damage and its verdict is warm. Such a load must read as installable by the reader's own
//!   report, with nothing withheld, and its entries the rows the named capture staged.
//!
//! `succeeded`, `submits` and the capture in `written` are the driver's own: the replies it adopted and the stages the
//! constructor gave it. So is a write's number, in each variable that holds one: the driver counts its submissions, and
//! an `apply` or a `succeed` names the write by the recipe's argument. `succeeded` thus follows the recipe once the
//! call gave its acknowledged reply, and a fault of the code fails that step and not that comparison. `committed` is
//! the writes at whose `apply` the store's count of commits rose, and `ev` is the recipe's action at each step but a
//! `capture`. A refused capture returns no stage, so the driver has no unit to land.
//!
//! The model counts versions, captures and writes from the setup's: a model version is the record's less the setup's,
//! and a model capture is the code's capture number less one. A model entry is one checkpoint unit of 41 rows, so the
//! model's cap of two entries is the layout's cap of 82 rows; a stage holds one unit more, unit 0 with its counts. The
//! model's initial `content` gives every slot capture 0; at a slot no stage has taken, which slots 1 and 2 are at the
//! start, that stands for the bytes the image was made with.
//!
//! `pending` is compared at no state. The model's holds the own writes whose reply the host awaits, and the set keeps
//! an own write pending until a success settles the set or a later write of its slot supersedes it. One case shows the
//! two counts apart at two states.
//!

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde::de::Error;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};

use super::IO_UNIT;
use super::checkpoint::tests::{
    Inline, SESSION, cut, drive, entry, layout, load_limits, own, read, seeded,
};
use super::checkpoint::{
    CaptureEpoch, Checkpoint, PLANT, PlacementRefusal, Plant, PossiblyNamed, ReserveRefusal,
    SlotReader, StageRefusal, StagedCheckpoint, WriteRefused, confirm, publish,
};
use super::device::BlockWrite;
use super::ledger::EngineBudget;
use super::record::Crc32c;
use super::recovery::checkpoint_tests::routing;
use super::recovery::{CaptureEntry, CutIntact, GuardedLoad};
use super::store::sim::{Arm, MemLog, Shared};
use super::store::{
    Client, Item, Key, Outcome, Read, Refusal, Store, StoreError, Unavailable, Version, Write,
};
use super::store_tests::{shard, stored};
use crate::failover::records::{
    FIRST_SLOT_UNIT, NamedCheckpoint, Namespace, Record, ShardRecord, Suffix, UNIT_ENTRIES,
};
use crate::failover::retire::Target;
use crate::replay_trace::{Trace, edited, fixtures, opened};

const FIXTURES: [(&str, &str); 11] = fixtures![
    "prefix_replay_fixtures";
    "slotsExhausted", "entriesAboveCap", "cxA2", "cxA2f", "confirmExact", "ceWarm", "ceE4", "unknownLands",
    "reusedBehindSuccess", "strayedKeepsTheQuarantine", "successUnderAStage",
];
const RECIPES: [&str; 11] = [
    "capture(1) capture(1) capture(1)",
    "capture(2) capture(3)",
    "capture(1) unresolvedId(1) read confirm applyId(2) succeedId(2) applyId(1)",
    "capture(1) unresolvedId(1) read confirm applyId(2) succeedId(2) capture(1) applyId(1)",
    "capture(1) applyId(1) succeedId(1) read confirm capture(1) applyId(3) succeedId(3) capture(1) applyId(2)",
    "capture(1) applyId(1) succeedId(1) recover",
    concat!(
        "capture(1) applyId(1) succeedId(1) capture(1) applyId(2) succeedId(2) capture(1) applyId(3) succeedId(3) ",
        "capture(1) recover"
    ),
    concat!(
        "capture(1) unresolvedId(1) applyId(1) recover read confirm applyId(2) succeedId(2) ",
        "capture(1) applyId(3) succeedId(3)"
    ),
    concat!(
        "drain placed(1,false) applyId(1) succeedId(1) placed(1,false) applyId(2) succeedId(2) ",
        "placed(1,false) applyId(3) succeedId(3) recover"
    ),
    concat!(
        "drain placed(1,true) applyId(1) succeedId(1) placed(1,false) applyId(2) succeedId(2) ",
        "placed(1,false) applyId(3) succeedId(3) recover"
    ),
    "place(1) writeUnits(true) confirm applyId(1) succeedId(1) publish applyId(2) succeedId(2)",
];
/// The steps of the committed traces that take each action of the model.
const TAKEN: [(&str, usize); 12] = [
    ("drain", 2),
    ("capture", 24),
    ("place", 1),
    ("writeUnits", 1),
    ("publish", 1),
    ("apply", 22),
    ("succeed", 18),
    ("unresolved", 3),
    ("read", 4),
    ("confirm", 5),
    ("stale", 0),
    ("recover", 5),
];
/// The model's other actions: its start, the frames its actions share, the names a recipe calls four of them by, and
/// its own step.
const HELPERS: [&str; 12] = [
    "init",
    "tick",
    "unchangedStore",
    "unchangedHost",
    "sameUse",
    "staged",
    "placed",
    "applyId",
    "succeedId",
    "unresolvedId",
    "staleOf",
    "step",
];
/// The variables of the model that the replay compares at no state.
const LEFT: [&str; 7] = [
    "loose",
    "nextId",
    "pending",
    "prior",
    "priorSubmits",
    "stage",
    "turn",
];
const MODEL: &[u8] = include_bytes!("../../../../quint/prefix.qnt");
/// What Quint puts ahead of a variable's name in a trace.
const PREFIX: &str = "prefixCase::prefix::";
/// The byte the image is made of ahead of every write.
const UNWRITTEN: u8 = 0xEE;

/// A control's change of a trace, of one of its states or of one variable.
type Edit = fn(&mut Value);

/// How the replay runs: as the module doc says, or with the one departure a control makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fault {
    None,
    /// The driver makes no Confirm: it opens the call and leaves it, or parks nothing where the write is delayed.
    ConfirmDropped,
    /// The driver stages a capture and lands none of its units.
    LandingDropped,
    /// The driver takes a `read` and sends the store none.
    ReadDropped,
    /// Slot 0 loses its bytes behind the setup's Publish.
    SlotErased,
    /// The store applies a write whatever its condition.
    Unconditional,
    /// The store refuses a parked write on its size.
    ParkedOversized,
    /// The store hands out a parked write and keeps it parked.
    ParkedKept,
    /// The set takes a write of unknown outcome for one that was never sent.
    UnknownAbandoned,
    /// The slot reader is given a flipped byte in the named slot's first data unit.
    UnitDamaged,
    /// The slot reader is given a stored checkpoint of no unit.
    UnitsZero,
    /// The slot reader is given a chain of one suffix, which the layout has no block for.
    SuffixUnread,
    /// Each capture stages other rows than the driver keeps for it.
    RowsSwapped,
}

/// The model's `Pub`: an own write by its number, the slot and capture it names and the version it is made at.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(deny_unknown_fields)]
struct Own {
    id: i64,
    slot: i64,
    capture: i64,
    at: i64,
}

/// The model's record of a capture's units: the slot, the capture's entries and the capture.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    #[serde(rename = "#tup")]
    of: (i64, i64, i64),
}

/// The variables of the model the replay reads: a trace's state, or what the code holds in the model's terms.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct State {
    named: i64,
    named_id: i64,
    ver: i64,
    known: i64,
    known_named: i64,
    known_id: i64,
    recovered: String,
    #[serde(deserialize_with = "set")]
    possible: BTreeSet<i64>,
    #[serde(deserialize_with = "set")]
    quar: BTreeSet<i64>,
    reuses: bool,
    #[serde(deserialize_with = "set")]
    inflight: BTreeSet<Own>,
    #[serde(deserialize_with = "set")]
    committed: BTreeSet<i64>,
    #[serde(deserialize_with = "set")]
    succeeded: BTreeSet<i64>,
    #[serde(deserialize_with = "content")]
    content: BTreeMap<i64, i64>,
    #[serde(deserialize_with = "set")]
    written: BTreeSet<Written>,
    submits: usize,
    ev: String,
}

/// The model's own variables at `state`, by name, each as ITF records it under the prefix `under`.
fn variables(state: &Value, under: &str) -> Result<serde_json::Map<String, Value>, String> {
    let members = state.as_object().ok_or("model state: no object")?;
    let unprefixed = |(name, value): (&String, &Value)| {
        let name = name.strip_prefix(under)?;
        Some((name.to_owned(), value.clone()))
    };
    Ok(members.iter().filter_map(unprefixed).collect())
}

impl State {
    /// The state that `variables` record. It passes over those of [`LEFT`].
    fn of(variables: serde_json::Map<String, Value>) -> Result<Self, String> {
        let state = Self::deserialize(Value::Object(variables));
        state.map_err(|error| format!("model state: {error}"))
    }

    /// The state of a trace that holds the model's variables under the prefix `under`.
    pub(super) fn read(state: &Value, under: &str) -> Result<Self, String> {
        Self::of(variables(state, under)?)
    }
}

/// The compared variables that are the host's memory, which a loss of the host takes.
pub(super) const HOST: [&str; 7] = [
    "known",
    "knownNamed",
    "knownId",
    "succeeded",
    "possible",
    "quar",
    "reuses",
];

/// The list that ITF records as the one member `tag` of an object.
pub(super) fn tagged<'de, T, D>(itf: D, tag: &str) -> Result<Vec<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    let mut members = BTreeMap::<String, Vec<T>>::deserialize(itf)?;
    let list = members.remove(tag).filter(|_| members.is_empty());
    list.ok_or_else(|| D::Error::custom(format!("not {tag} alone")))
}

/// A set of the model, which ITF records as a `#set` with no repeat.
pub(super) fn set<'de, T, D>(itf: D) -> Result<BTreeSet<T>, D::Error>
where
    T: Deserialize<'de> + Ord,
    D: Deserializer<'de>,
{
    let members = tagged(itf, "#set")?;
    let count = members.len();
    let set = BTreeSet::from_iter(members);
    if set.len() < count {
        return Err(D::Error::custom("a set repeats a member"));
    }
    Ok(set)
}

/// The model's `content`, which ITF records as a `#map` of pairs with each slot once.
fn content<'de, D: Deserializer<'de>>(itf: D) -> Result<BTreeMap<i64, i64>, D::Error> {
    let pairs: Vec<(i64, i64)> = tagged(itf, "#map")?;
    let count = pairs.len();
    let content = BTreeMap::from_iter(pairs);
    if content.len() < count {
        return Err(D::Error::custom("content repeats a slot"));
    }
    Ok(content)
}

/// One step of a recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Drain,
    Capture(u64),
    /// A capture whose unit command ended in another way than a posted success where the flag is set.
    Placed(u64, bool),
    /// The three steps of a capture taken apart: its placement, its unit writes and its Publish.
    Place(u64),
    WriteUnits(bool),
    Publish,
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
            ("drain", None) => Self::Drain,
            ("capture", Some(entries)) => Self::Capture(entries.parse().ok()?),
            ("placed", Some(arguments)) => {
                let (entries, strays) = arguments.split_once(',')?;
                Self::Placed(entries.parse().ok()?, strays.parse().ok()?)
            }
            ("place", Some(entries)) => Self::Place(entries.parse().ok()?),
            ("writeUnits", Some(strays)) => Self::WriteUnits(strays.parse().ok()?),
            ("publish", None) => Self::Publish,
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
            Self::Drain => "drain",
            Self::Capture(_) | Self::Placed(..) => "capture",
            Self::Place(_) => "place",
            Self::WriteUnits(_) => "writeUnits",
            Self::Publish => "publish",
            Self::Apply(_) => "apply",
            Self::Succeed(_) => "succeed",
            Self::Unresolved(_) => "unresolved",
            Self::Read => "read",
            Self::Confirm => "confirm",
            Self::Recover => "recover",
        }
    }
}

/// The steps of `recipe`. The trace must record that recipe entry by entry and a state for each, and each entry must
/// call the action Quint recorded for its state.
fn steps(trace: &Trace, recipe: &str) -> Result<Vec<Step>, String> {
    let entries: Vec<&str> = recipe.split(' ').collect();
    if trace.states.len() != entries.len() + 1 {
        return Err("fixture length".into());
    }
    let recorded = trace.meta["recipe"].as_array();
    let recorded = recorded.filter(|recorded| recorded.len() == entries.len());
    let recorded = recorded.ok_or("fixture recipe")?;
    let step = |(at, (entry, recorded)): (usize, (&&str, &Value))| {
        let taken = &trace.states[at + 1]["mbt::actionTaken"];
        let called = Step::parse(entry).filter(|_| recorded == entry);
        let step = called.filter(|(action, _)| taken == action);
        step.map(|(_, step)| step)
            .ok_or_else(|| format!("state {}: recipe", at + 1))
    };
    let entries = entries.iter().zip(recorded);
    entries.enumerate().map(step).collect()
}

/// A store over the double that parks a write under the number it was told: it keeps the request, answers it unknown and
/// hands the double nothing, until a caller takes that one write out. The double's own `Arm::Hold` parks as well, but
/// the double's `release` applies every parked write in order, where `cxA2f` and `confirmExact` apply one of two.
#[derive(Clone)]
pub(super) struct Parking {
    double: Shared,
    /// The number the next write parks under.
    next: Rc<Cell<Option<i64>>>,
    parked: Rc<RefCell<BTreeMap<i64, (Key, Write)>>>,
    /// The departure the replay runs under.
    fault: Fault,
}

impl Parking {
    /// The store over `double`, which parks nothing yet.
    pub(super) fn over(double: Shared, fault: Fault) -> Self {
        Self {
            double,
            next: Rc::default(),
            parked: Rc::default(),
            fault,
        }
    }

    /// A client of the store whose log holds no watermark.
    pub(super) fn client(&self) -> Client<Self, MemLog> {
        Client::open(self.clone(), MemLog::default()).unwrap()
    }

    /// The cut that each parked write names, or none for one that is no shard record.
    pub(super) fn parked_cuts(&self) -> Vec<Option<u64>> {
        let parked = self.parked.borrow();
        let cut = |(_, write): &(Key, Write)| {
            let (Write::Exact { value, .. } | Write::Create(value)) = write;
            ShardRecord::decode(value).ok().map(|record| record.cut)
        };
        parked.values().map(cut).collect()
    }

    /// Hands out the write parked under `id`, the one way a write leaves the store. Under [`Fault::ParkedKept`] the
    /// write stays parked.
    fn take(&self, id: i64) -> Option<(Key, Write)> {
        let mut parked = self.parked.borrow_mut();
        match self.fault {
            Fault::ParkedKept => parked.get(&id).cloned(),
            _ => parked.remove(&id),
        }
    }
}

impl Store for Parking {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.double.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let Some(id) = self.next.take() else {
            return self.double.write(key, write);
        };
        self.parked.borrow_mut().insert(id, (*key, write.clone()));
        Outcome::Unknown
    }

    fn namespace(&self) -> Namespace {
        self.double.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.double.request_us()
    }
}

/// What the driver acts on, all of it the caller's: it takes each part from here at each call and holds a borrow of none.
pub(super) struct World<'a> {
    pub(super) store: &'a mut Parking,
    pub(super) client: &'a mut Client<Parking, MemLog>,
    pub(super) possible: &'a mut PossiblyNamed,
    /// The prefix the set's layout maps, a double of the device.
    pub(super) image: &'a mut [u8],
    pub(super) own: Target,
}

impl World<'_> {
    /// The writes of the shard record that the double committed.
    fn commits(&self) -> usize {
        let double = self.store.double.0.borrow();
        double.commit_count(&Key::Shard(shard()))
    }

    /// The reads of the shard record that reached the double, whose every write is of that record.
    fn reads(&self) -> u64 {
        let double = self.store.double.0.borrow();
        double.requests(&Key::Shard(shard())) - double.received()
    }

    /// Where the bytes of unit `unit` of slot `slot` start in the image.
    fn unit(&self, slot: u32, unit: u32) -> usize {
        self.possible.layout().prefix_unit(slot, unit).unwrap() as usize * IO_UNIT
    }

    /// The bytes of slot `slot`.
    fn slot(&self, slot: u32) -> &[u8] {
        let units = self.possible.layout().slot_units as usize;
        &self.image[self.unit(slot, 0)..][..units * IO_UNIT]
    }

    /// Stages `rows` as `checkpoint`, which reserves a slot in the set.
    pub(super) fn stage(
        &mut self,
        checkpoint: Checkpoint,
        rows: &[CaptureEntry],
    ) -> Result<StagedCheckpoint, StageRefusal> {
        StagedCheckpoint::new(
            (Crc32c::detect(), BlockWrite::Atomic),
            self.possible,
            (checkpoint, rows),
            &EngineBudget::unlimited(),
        )
    }

    /// Writes unit `unit` of `stage` into the image; the write is complete when this returns. Its place is the slot's by
    /// the replay's own arithmetic, which holds the layout's mapping that every reader here goes through.
    pub(super) fn write_unit(&mut self, stage: &mut StagedCheckpoint, unit: u32) {
        let slot_units = self.possible.layout().slot_units;
        let at = FIRST_SLOT_UNIT as usize + (stage.slot() * slot_units + unit) as usize;
        let at = at * IO_UNIT;
        stage.wrote(unit);
        self.image[at..at + IO_UNIT].copy_from_slice(&stage.units()[unit as usize][..]);
        stage.returned();
    }

    /// Hands `stage` the read-back of its unit `unit` from the image.
    pub(super) fn read_unit(&self, stage: &mut StagedCheckpoint, unit: u32) {
        let at = self.unit(stage.slot(), unit);
        let read = self.image[at..at + IO_UNIT].try_into().unwrap();
        stage.read_back((stage.slot(), unit), read);
    }
}

/// The code's number of model capture `id`.
fn number(id: i64) -> u32 {
    u32::try_from(id + 1).unwrap()
}

/// The checkpoint that model capture `id` stages.
fn checkpoint(id: i64) -> Checkpoint {
    Checkpoint {
        shard: shard(),
        session: SESSION,
        capture: number(id),
    }
}

/// The rows of model capture `id` of `entries` entries, a checkpoint unit each. No two captures share a row.
fn rows(id: i64, entries: u64) -> Vec<CaptureEntry> {
    let rows = 0..entries * UNIT_ENTRIES;
    rows.map(|at| entry(at as usize, number(id), 8 * at))
        .collect()
}

/// What a pass gives its Publish: the proof of its cut and the storage's capture epoch.
pub(super) type Proof = (CutIntact, CaptureEpoch);

/// A Publish of its stage, or a Confirm where it has none, from its submission to its reply.
struct Call {
    id: i64,
    stage: Option<(StagedCheckpoint, Proof)>,
    reply: Option<Read<ShardRecord>>,
}

impl Call {
    fn make(
        &mut self,
        world: &mut World<'_>,
        held: &Read<ShardRecord>,
    ) -> Result<Read<ShardRecord>, WriteRefused> {
        let (client, possible) = (&mut *world.client, &mut *world.possible);
        let Some((stage, (proof, epoch))) = &mut self.stage else {
            return confirm(client, possible, held, world.own);
        };
        // The tenure knows the checkpoint that its set holds, as the owner reads it.
        let known = (held.value().checkpoint).filter(|named| possible.contains(named.slot));
        let tenure = (world.own, known);
        publish(client, possible, held, tenure, (proof, *epoch), stage)
    }
}

/// `stage` with the proof of the slot tests' one-slot pass under its capture's number.
fn proven(stage: StagedCheckpoint) -> (StagedCheckpoint, Proof) {
    let proof = cut(stage.named().capture);
    (stage, (proof, CaptureEpoch::default()))
}

/// A stage a capture made, with the rows the capture was given and the units as it staged them.
#[derive(Clone)]
pub(super) struct Staged {
    /// The checkpoint that a record which names the stage holds.
    pub(super) named: NamedCheckpoint,
    capture: i64,
    entries: i64,
    pub(super) rows: Vec<CaptureEntry>,
    pub(super) units: Vec<u8>,
}

impl Staged {
    /// The model's capture 0 as `named`, which a record names ahead of the first step: `units`, with no entry.
    pub(super) fn empty(named: NamedCheckpoint, units: Vec<u8>) -> Self {
        Self {
            named,
            capture: 0,
            entries: 0,
            rows: Vec::new(),
            units,
        }
    }

    /// What `stage` holds of the model's capture `capture`, which counts `entries` entries: `rows` under the number and the
    /// session of `checkpoint`, as the driver gave them to the stage.
    fn of(
        stage: &StagedCheckpoint,
        checkpoint: Checkpoint,
        (capture, entries): (i64, i64),
        rows: Vec<CaptureEntry>,
    ) -> Self {
        let units = stage.units();
        Self {
            named: NamedCheckpoint {
                slot: stage.slot(),
                session: checkpoint.session,
                capture: checkpoint.capture,
                units: units.len() as u32,
            },
            capture,
            entries,
            rows,
            units: units.iter().flat_map(|unit| unit.iter()).copied().collect(),
        }
    }
}

/// What the caller of [`Driver::agree`] compares itself, or where no host stands.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Apart {
    /// The slot of a stage that the caller writes unit by unit, with the capture that the model holds there until the
    /// Publish.
    pub(super) staged: Option<(u32, i64)>,
    /// The host was lost, and its memory with it.
    pub(super) lost: bool,
}

/// One host's steps over a [`World`] and what it holds of them.
pub(super) struct Driver {
    fault: Fault,
    /// The record's version at the model's start.
    start: u64,
    held: Read<ShardRecord>,
    /// The number of the next write, and of the capture that submits it.
    next: i64,
    /// The setup's stage, then each capture's.
    stages: Vec<Staged>,
    /// The stage of a capture taken apart, from its placement to its Publish, with its capture and its entries.
    placed: Option<(StagedCheckpoint, i64, u64)>,
    /// The call from its submission to its `succeed`. It holds its reply from its `apply` on.
    open: Option<Call>,
    /// The writes answered unknown that no `unresolved` took.
    unknown: BTreeSet<i64>,
    committed: BTreeSet<i64>,
    succeeded: BTreeSet<i64>,
    recovered: &'static str,
    ev: &'static str,
}

impl Driver {
    /// The driver over `world`, whose record names the first of `stages`, the model's capture 0, with that record read. The
    /// model's version 0 is the one the record stands at.
    pub(super) fn over(world: &mut World<'_>, stages: Vec<Staged>, fault: Fault) -> Self {
        let held = read(world.client);
        Self {
            fault,
            start: held.version().get(),
            held,
            next: 1,
            stages,
            placed: None,
            open: None,
            unknown: BTreeSet::new(),
            committed: BTreeSet::new(),
            succeeded: BTreeSet::new(),
            recovered: "none",
            ev: "init",
        }
    }

    /// The model's start over `world`: a capture published into slot 0 as write and capture 0, the tenure's set built
    /// anew over the record that names it, and a read behind it.
    fn new(world: &mut World<'_>, fault: Fault) -> Self {
        let mut driver = Self::over(world, Vec::new(), fault);
        let stage = driver.stage(world, 0, 1).unwrap();
        let mut setup = Call {
            id: 0,
            stage: Some(proven(stage)),
            reply: None,
        };
        let named = setup.make(world, &driver.held).unwrap().value().checkpoint;
        let layout = *world.possible.layout();
        *world.possible = PossiblyNamed::new((shard(), SESSION), layout, named);
        driver.held = read(world.client);
        driver.start = driver.held.version().get();
        if fault == Fault::SlotErased {
            world.image.fill(UNWRITTEN);
        }
        driver
    }

    /// Stages capture `id` of `entries` entries, which reserves its slot in the set.
    fn place(
        &mut self,
        world: &mut World<'_>,
        id: i64,
        entries: u64,
    ) -> Result<StagedCheckpoint, StageRefusal> {
        match self.fault {
            Fault::RowsSwapped => world.stage(checkpoint(id), &rows(id + 1, entries)),
            _ => world.stage(checkpoint(id), &rows(id, entries)),
        }
    }

    /// Keeps `stage`, capture `id` of `entries` entries, then writes each of its units into the image and reads it
    /// back.
    fn write(
        &mut self,
        world: &mut World<'_>,
        (id, entries): (i64, u64),
        stage: &mut StagedCheckpoint,
    ) {
        // The model's number is the stage's own less the one of the setup's capture.
        let capture = i64::from(stage.named().capture) - 1;
        let staged = (capture, stage.units().len() as i64 - 1);
        let staged = Staged::of(stage, checkpoint(id), staged, rows(id, entries));
        self.stages.push(staged);
        // The setup's stage lands under every fault, since a Publish refuses a unit that was not read back.
        if id == 0 || self.fault != Fault::LandingDropped {
            for unit in 0..stage.units().len() as u32 {
                world.write_unit(stage, unit);
                world.read_unit(stage, unit);
            }
        }
    }

    /// Stages capture `id` of `entries` entries, keeps the stage, then writes each of its units into the image and reads
    /// it back.
    fn stage(
        &mut self,
        world: &mut World<'_>,
        id: i64,
        entries: u64,
    ) -> Result<StagedCheckpoint, StageRefusal> {
        let mut stage = self.place(world, id, entries)?;
        self.write(world, (id, entries), &mut stage);
        Ok(stage)
    }

    /// Takes `step`, which the trace's step `following` follows.
    pub(super) fn step(
        &mut self,
        world: &mut World<'_>,
        step: Step,
        following: Option<Step>,
    ) -> Result<(), String> {
        self.ev = step.action();
        if let Some(call) = &self.open
            && ![Step::Apply(call.id), Step::Succeed(call.id)].contains(&step)
        {
            return Err(format!("{} inside call {}", self.ev, call.id));
        }
        match step {
            Step::Drain => {
                let layout = *world.possible.layout();
                let fresh = PossiblyNamed::new((shard(), SESSION), layout, None);
                *world.possible = std::mem::replace(world.possible, fresh).drained(true);
            }
            Step::Capture(entries) | Step::Placed(entries, _) => {
                match self.stage(world, self.next, entries) {
                    Ok(stage) => {
                        if step == Step::Placed(entries, true) {
                            world.possible.stray();
                        }
                        self.submit(world, Some(proven(stage)), following)?;
                    }
                    Err(refusal) => self.ev = refused(refusal)?,
                }
            }
            Step::Place(entries) => {
                let stage = self.place(world, self.next, entries);
                let stage = stage.map_err(|refusal| format!("place: {refusal:?}"))?;
                self.placed = Some((stage, self.next, entries));
            }
            Step::WriteUnits(strays) => {
                let placed = self.placed.take().ok_or("writeUnits with no stage")?;
                let (mut stage, id, entries) = placed;
                self.write(world, (id, entries), &mut stage);
                if strays {
                    world.possible.stray();
                }
                self.placed = Some((stage, id, entries));
            }
            Step::Publish => {
                let (stage, ..) = self.placed.take().ok_or("publish with no stage")?;
                self.submit(world, Some(proven(stage)), following)?;
            }
            Step::Confirm => self.submit(world, None, following)?,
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
            Step::Read if self.fault == Fault::ReadDropped => {}
            Step::Read => {
                let held = world.client.read(Key::Shard(shard()));
                self.held = held.map_err(|error| format!("read: {error:?}"))?;
            }
            Step::Recover => self.recovered = self.recover(world)?,
        }
        Ok(())
    }

    /// Submits the Publish of `stage`, which the caller took through its placement and each unit's write and read-back, as
    /// the model's `capture` of `staged`, and returns the number of its write. The trace's step `following` follows.
    pub(super) fn capture(
        &mut self,
        world: &mut World<'_>,
        (stage, staged): ((StagedCheckpoint, Proof), Staged),
        following: Option<Step>,
    ) -> Result<i64, String> {
        self.ev = Step::Capture(0).action();
        self.stages.push(staged);
        let id = self.next;
        self.submit(world, Some(stage), following)?;
        Ok(id)
    }

    /// Takes the load that the caller made as the model's `recover`: `warm` where it is whole and its guard admits it.
    pub(super) fn loaded(&mut self, warm: bool) {
        self.ev = Step::Recover.action();
        self.recovered = if warm { "warm" } else { "cold" };
    }

    /// The record that the host holds, of its last read or of its last acknowledged write.
    pub(super) fn held(&self) -> &ShardRecord {
        self.held.value()
    }

    /// Whether the driver holds a call that it has yet to make, so that the next `apply` is the call's own.
    pub(super) fn waits(&self) -> bool {
        self.open.as_ref().is_some_and(|call| call.reply.is_none())
    }

    /// Whether the store committed write `id`.
    pub(super) fn committed(&self, id: i64) -> bool {
        self.committed.contains(&id)
    }

    /// What `stage` holds as the model's next capture, where an entry of the model is one of `rows`.
    pub(super) fn staged(
        &self,
        stage: &StagedCheckpoint,
        checkpoint: Checkpoint,
        rows: &[CaptureEntry],
    ) -> Staged {
        let counted = (self.next, rows.len() as i64);
        Staged::of(stage, checkpoint, counted, rows.to_vec())
    }

    /// Submits the next write: a Publish of `stage`, or a Confirm of the held read. The call stays open where the trace
    /// applies the write next; otherwise the store parks the write, and the call ends unknown.
    fn submit(
        &mut self,
        world: &mut World<'_>,
        stage: Option<(StagedCheckpoint, Proof)>,
        following: Option<Step>,
    ) -> Result<(), String> {
        let (id, reply) = (self.next, None);
        self.next += 1;
        let mut call = Call { id, stage, reply };
        if following == Some(Step::Apply(id)) {
            self.open = Some(call);
            return Ok(());
        }
        if call.stage.is_none() && self.fault == Fault::ConfirmDropped {
            return Ok(());
        }
        world.store.next.set(Some(id));
        let reply = call.make(world, &self.held);
        if reply != Err(WriteRefused::Store(StoreError::Unknown)) {
            return Err(format!("parked write {id}: {reply:?}"));
        }
        self.unknown.insert(id);
        Ok(())
    }

    /// The double applies write `id`: the open call's, which the driver makes here, or one the store parked, which the
    /// double commits or refuses on its condition.
    fn apply(&mut self, world: &mut World<'_>, id: i64) -> Result<(), String> {
        let before = world.commits();
        match self.fault {
            Fault::Unconditional => world.store.double.schedule(Arm::DoubleWin),
            Fault::ParkedOversized if self.open.is_none() => {
                world.store.double.0.borrow_mut().limit = 0;
            }
            _ => {}
        }
        match &mut self.open {
            Some(call) if call.stage.is_none() && self.fault == Fault::ConfirmDropped => {}
            Some(call) => {
                let reply = call.make(world, &self.held);
                call.reply = Some(reply.map_err(|error| format!("write {id}: {error:?}"))?);
            }
            None => {
                let parked = world.store.take(id);
                let (key, write) = parked.ok_or("apply of a write not parked")?;
                match world.store.double.write(&key, &write) {
                    Outcome::Committed(_) | Outcome::NotCommitted(Refusal::Condition) => {}
                    outcome => return Err(format!("parked write {id}: {outcome:?}")),
                }
            }
        }
        if world.commits() > before {
            self.committed.insert(id);
        }
        Ok(())
    }

    /// The model's name of the load of the checkpoint the stored record names, read from the image alone: warm where the
    /// load has no damage and its verdict is warm. Such a load must read as installable by the reader's own report, with
    /// nothing withheld, and hold the rows the named capture staged. The replay installs no load.
    fn recover(&self, world: &World<'_>) -> Result<&'static str, String> {
        let (_, record) = stored(&world.store.double);
        let mut named = record.checkpoint.ok_or("recover: no checkpoint named")?;
        let staged = self.stages.iter().find(|of| of.named == named);
        let staged = staged.ok_or("recover: no capture staged the named checkpoint")?;
        let mut chain = record.ancestry.as_slice().to_vec();
        let mut image = world.image.to_vec();
        match self.fault {
            Fault::UnitDamaged => image[world.unit(named.slot, 1)] ^= 1,
            Fault::UnitsZero => named.units = 0,
            Fault::SuffixUnread => chain.push(Suffix {
                session: SESSION,
                start: 0,
                certified: 0,
                end: 1,
            }),
            _ => {}
        }
        let mut reader = SlotReader::new(
            Crc32c::detect(),
            world.possible.layout(),
            shard(),
            (named, record.cut, &chain),
            SESSION,
            (load_limits(staged.rows.len()), &EngineBudget::unlimited()),
            routing(4),
        )
        .map_err(|refusal| format!("recover: {refusal:?}"))?;
        drive(&mut reader, &image, |_| 0);
        let slot = Inline::load(reader);
        let withheld = slot.slot_withheld > 0 || slot.suffix.withheld > 0;
        match (&slot.damage, slot.load()) {
            (None, GuardedLoad::Warm(_)) if withheld || !slot.installable() => {
                Err("recover: a load that does not install".into())
            }
            (None, GuardedLoad::Warm(rows)) if rows != staged.rows => {
                Err("recover: other rows".into())
            }
            (None, GuardedLoad::Warm(_)) => Ok("warm"),
            _ => Ok("cold"),
        }
    }

    /// The slot and the model capture that `checkpoint` names, by the stage that the driver knows under that name, or a pair
    /// no state of the model holds where it names none.
    fn names(&self, checkpoint: Option<NamedCheckpoint>) -> (i64, i64) {
        let staged = self.stages.iter().find(|of| Some(of.named) == checkpoint);
        staged.map_or((-1, -1), |of| (of.named.slot.into(), of.capture))
    }

    /// The model's capture whose units slot `slot` holds, or -1 for bytes that no capture staged there.
    pub(super) fn content(&self, world: &World<'_>, slot: u32) -> i64 {
        let bytes = world.slot(slot);
        let mut staged = self.stages.iter();
        let staged = staged.find(|of| of.named.slot == slot && bytes.starts_with(&of.units));
        // The bytes the image was made with stand for capture 0 only where no stage has taken the slot.
        let untaken = self.stages.iter().all(|of| of.named.slot != slot);
        let unwritten = untaken && bytes.iter().all(|&byte| byte == UNWRITTEN);
        let capture = staged.map(|of| of.capture).or(unwritten.then_some(0));
        capture.unwrap_or(-1)
    }

    /// The model's variables as the store, the host, the set and the image hold them.
    fn observe(&self, world: &World<'_>) -> State {
        let at = |version: Version| version.get() as i64 - self.start as i64;
        let write = |id, checkpoint, expect: Option<Version>| {
            let (slot, capture) = self.names(checkpoint);
            Own {
                id,
                slot,
                capture,
                at: expect.map_or(-1, at),
            }
        };
        // A parked request that is no exact-version write of a record naming a checkpoint equals no write of the model.
        let parked = world.store.parked.borrow();
        let parked = parked.iter().map(|(&id, (_, request))| {
            let (value, expect) = match request {
                Write::Exact { expect, value } => (value, Some(*expect)),
                Write::Create(value) => (value, None),
            };
            let record = ShardRecord::decode(value).ok();
            write(id, record.and_then(|record| record.checkpoint), expect)
        });
        let held = self.held.value().checkpoint;
        let unsent = self.open.iter().filter(|call| call.reply.is_none());
        let unsent = unsent.map(|call| {
            let staged = call.stage.as_ref().map(|(stage, _)| stage.named());
            write(call.id, staged.or(held), Some(self.held.version()))
        });
        let content = |slot: u32| (slot.into(), self.content(world, slot));
        let written = self.stages[1..].iter().map(|of| {
            let of = (of.named.slot.into(), of.entries, of.capture);
            Written { of }
        });
        let (version, record) = stored(&world.store.double);
        let (named, named_id) = self.names(record.checkpoint);
        let (known_named, known_id) = self.names(held);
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
            reuses: world.possible.reuses(),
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
    /// call is open. Behind a loss no row of [`HOST`] is compared. `apart` names what the caller compares itself.
    pub(super) fn agree(&self, world: &World<'_>, st: &State, apart: Apart) -> Result<(), String> {
        let mut code = self.observe(world);
        if let Some((slot, capture)) = apart.staged {
            code.content.insert(slot.into(), capture);
        }
        let in_call = self.open.is_some();
        let compared = [
            ("named", code.named == st.named),
            ("namedId", code.named_id == st.named_id),
            ("ver", code.ver == st.ver),
            ("committed", code.committed == st.committed),
            ("inflight", code.inflight == st.inflight),
            ("known", code.known == st.known),
            ("knownNamed", code.known_named == st.known_named),
            ("knownId", code.known_id == st.known_id),
            ("succeeded", code.succeeded == st.succeeded),
            ("possible", in_call || code.possible == st.possible),
            ("quar", in_call || code.quar == st.quar),
            ("reuses", code.reuses == st.reuses),
            ("content", code.content == st.content),
            ("written", code.written == st.written),
            ("submits", code.submits == st.submits),
            ("ev", code.ev == st.ev),
            ("recovered", code.recovered == st.recovered),
        ];
        let left = |variable: &str| apart.lost && HOST.contains(&variable);
        let differs = |(variable, agrees): &&(&str, bool)| !agrees && !left(variable);
        match compared.iter().find(differs) {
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

/// What a replay to the last state gives.
#[derive(Debug)]
struct Replayed {
    steps: Vec<Step>,
    /// At each state outside a call, the count of the model's `pending` and of the set's pending writes.
    pending: Vec<Option<(usize, usize)>>,
}

/// Replays `json`, whose recipe is `recipe`, under `fault`, or names the first state that disagrees and its variable. A
/// trace of another model text, step count or recipe is refused ahead of the world.
fn replay((json, recipe): (&str, &str), fault: Fault) -> Result<Replayed, String> {
    let trace = opened::<i64>(json, MODEL, "prefix")?;
    let steps = steps(&trace, recipe)?;
    let (mut store, layout) = (Parking::over(seeded(), fault), layout(3));
    let mut world = World {
        client: &mut store.client(),
        store: &mut store,
        possible: &mut PossiblyNamed::new((shard(), SESSION), layout, None),
        image: &mut vec![UNWRITTEN; layout.units as usize * IO_UNIT],
        own: own(),
    };
    let mut driver = Driver::new(&mut world, fault);
    PLANT.set((fault == Fault::UnknownAbandoned).then_some(Plant::AbandonUnknown));
    let mut state = |i: usize| {
        if let Some(step) = i.checked_sub(1).map(|at| steps[at]) {
            let before = world.reads();
            driver.step(&mut world, step, steps.get(i).copied())?;
            let reads = world.reads() - before;
            if reads != u64::from(step == Step::Read) {
                return Err(format!("{reads} reads at {}", step.action()));
            }
        }
        let mut variables = variables(&trace.states[i], PREFIX)?;
        let pending = set(variables.remove("pending").unwrap_or_default());
        let pending: BTreeSet<Own> =
            pending.map_err(|error| format!("model state: pending: {error}"))?;
        driver.agree(&world, &State::of(variables)?, Apart::default())?;
        let outside = driver.open.is_none();
        Ok(outside.then(|| (pending.len(), world.possible.pending_count())))
    };
    let pending: Result<_, _> = (0..=steps.len())
        .map(|i| state(i).map_err(|error: String| format!("state {i}: {error}")))
        .collect();
    PLANT.set(None);
    let pending = pending?;
    Ok(Replayed { steps, pending })
}

/// The committed trace `name` with its recipe.
fn trace(name: &str) -> (&'static str, &'static str) {
    let mut traces = FIXTURES.into_iter().zip(RECIPES);
    let ((_, json), recipe) = traces.find(|((trace, _), _)| *trace == name).unwrap();
    (json, recipe)
}

#[test]
fn committed_prefix_traces_replay() {
    let (mut actions, mut states) = (Vec::new(), Vec::new());
    for ((name, json), recipe) in FIXTURES.into_iter().zip(RECIPES) {
        let replayed = replay((json, recipe), Fault::None);
        let replayed = replayed.unwrap_or_else(|error| panic!("{name}: {error}"));
        actions.extend(replayed.steps.into_iter().map(Step::action));
        states.extend(replayed.pending);
    }
    let taken =
        TAKEN.map(|(action, _)| (action, actions.iter().filter(|of| **of == action).count()));
    assert_eq!(taken, TAKEN);
    let outside = states.iter().flatten().count();
    assert_eq!(
        (actions.len(), states.len(), outside),
        (86, 97, 61),
        "steps, states, and the states outside a call"
    );
    let declared = std::str::from_utf8(MODEL).unwrap().lines();
    let declared = declared.filter_map(|line| line.trim_start().strip_prefix("action "));
    let declared = declared.filter_map(|line| line.split(['(', ':', ' ']).next());
    let known = TAKEN.map(|(action, _)| action).into_iter().chain(HELPERS);
    assert_eq!(
        BTreeSet::from_iter(declared),
        BTreeSet::from_iter(known),
        "the model's actions, and those counted or named as helpers"
    );
}

/// The one difference between the model and the set, which no comparison reads, at the two states that the ruled
/// difference names: a write answered unknown leaves the model's `pending` and stays in the set's, and a success that
/// settles the set drops an earlier write from the set's and not from the model's.
#[test]
fn the_model_and_the_set_count_other_pending_writes_at_two_states() {
    for (name, state, counts) in [("cxA2", 2, (0, 1)), ("confirmExact", 10, (2, 1))] {
        let pending = replay(trace(name), Fault::None).unwrap().pending;
        assert_eq!(
            pending[state],
            Some(counts),
            "{name}: the model's, the set's"
        );
    }
}

/// Each departure of the driver, the store, the set or what the slot reader is given fails at the first state that
/// shows it.
#[test]
fn a_departure_of_the_driver_the_store_the_set_or_the_reader_fails_at_its_state() {
    for (name, fault, error) in [
        ("cxA2", Fault::ConfirmDropped, "state 5: ver"),
        ("confirmExact", Fault::ConfirmDropped, "state 5: inflight"),
        ("ceWarm", Fault::LandingDropped, "state 1: content"),
        ("cxA2", Fault::ReadDropped, "state 3: 0 reads at read"),
        ("cxA2", Fault::SlotErased, "state 0: content"),
        ("cxA2f", Fault::Unconditional, "state 8: named"),
        (
            "cxA2",
            Fault::ParkedOversized,
            "state 7: parked write 1: NotCommitted(Rejected)",
        ),
        ("cxA2", Fault::ParkedKept, "state 7: inflight"),
        ("cxA2", Fault::UnknownAbandoned, "state 1: possible"),
        ("ceWarm", Fault::UnitDamaged, "state 4: recovered"),
        ("ceWarm", Fault::UnitsZero, "state 4: recover: Slot"),
        (
            "ceWarm",
            Fault::SuffixUnread,
            "state 4: recover: a load that does not install",
        ),
        ("ceWarm", Fault::RowsSwapped, "state 4: recover: other rows"),
    ] {
        assert_eq!(replay(trace(name), fault).unwrap_err(), error, "{fault:?}");
    }
}

/// One edit of one recorded variable, for each variable the replay compares, fails its trace at the edited state on
/// that variable, as the row's text names them. `inflight` has a second row, at a state inside a call, whose write the
/// store has not received.
#[test]
fn an_altered_prefix_trace_fails_at_the_state_and_the_variable_it_changes() {
    let rows: [(&str, &str, Edit); 18] = [
        ("cxA2f", "state 8: named", |v| *v = json!(1)),
        ("ceWarm", "state 2: namedId", |v| *v = json!(0)),
        ("confirmExact", "state 10: ver", |v| *v = json!(3)),
        ("cxA2", "state 7: committed", |v| {
            *v = json!({ "#set": [1, 2] });
        }),
        ("confirmExact", "state 9: inflight", |v| {
            v["#set"][1]["at"] = json!(1);
        }),
        ("confirmExact", "state 1: inflight", |v| {
            v["#set"][0]["slot"] = json!(2);
        }),
        ("cxA2", "state 6: known", |v| *v = json!(0)),
        ("confirmExact", "state 8: knownNamed", |v| *v = json!(1)),
        ("confirmExact", "state 8: knownId", |v| *v = json!(1)),
        ("ceE4", "state 6: succeeded", |v| {
            *v = json!({ "#set": [1] });
        }),
        ("cxA2", "state 2: possible", |v| {
            *v = json!({ "#set": [0] });
        }),
        ("ceE4", "state 9: quar", |v| *v = json!({ "#set": [1] })),
        ("reusedBehindSuccess", "state 1: reuses", |v| {
            *v = json!(false);
        }),
        ("confirmExact", "state 6: content", |v| {
            v["#map"][0][1] = json!(0);
        }),
        ("entriesAboveCap", "state 1: written", |v| {
            v["#set"][0]["#tup"][1] = json!(1);
        }),
        ("slotsExhausted", "state 3: submits", |v| *v = json!(3)),
        ("slotsExhausted", "state 3: ev", |v| {
            *v = "refusedEntries".into();
        }),
        ("ceWarm", "state 4: recovered", |v| *v = "cold".into()),
    ];
    let place = |failure: &'static str| {
        let (state, variable) = failure
            .strip_prefix("state ")
            .unwrap()
            .split_once(": ")
            .unwrap();
        (state.parse::<usize>().unwrap(), variable)
    };
    let recorded = opened::<i64>(trace("cxA2").0, MODEL, "prefix").unwrap();
    let recorded = variables(&recorded.states[0], PREFIX).unwrap();
    let compared = recorded.keys().map(String::as_str);
    let compared: BTreeSet<&str> = compared.filter(|name| !LEFT.contains(name)).collect();
    let changed: BTreeSet<&str> = rows
        .iter()
        .map(|(_, failure, _)| place(failure).1)
        .collect();
    assert_eq!(changed, compared, "each compared variable has its edit");
    for (name, failure, edit) in rows {
        let (json, recipe) = trace(name);
        let (state, variable) = place(failure);
        let json = edited(json, |trace| {
            edit(&mut trace["states"][state][format!("{PREFIX}{variable}")]);
        });
        let failed = replay((&json, recipe), Fault::None).unwrap_err();
        assert_eq!(failed, failure, "{name}");
    }
}

/// A recorded state of another shape than ITF gives the model's variables is refused under its index: one that is no
/// object, a `pending` that is null, a set that is a bare list, has a member beside its tag, repeats a member or holds
/// no write, and a `content` that gives one slot two captures. No row takes a variable out of a state.
#[test]
fn a_state_of_another_shape_is_refused_under_its_index() {
    fn variable<'a>(state: &'a mut Value, name: &str) -> &'a mut Value {
        &mut state[format!("{PREFIX}{name}")]
    }
    let rows: [(usize, &str, Edit); 7] = [
        (0, "no object", |state| *state = Value::Null),
        (1, "pending: invalid type: null", |state| {
            *variable(state, "pending") = Value::Null;
        }),
        (1, "pending: invalid type: null", |state| {
            variable(state, "pending")["#set"][0] = Value::Null;
        }),
        (0, "invalid type: sequence", |state| {
            *variable(state, "possible") = json!([0]);
        }),
        (0, "not #set alone", |state| {
            variable(state, "possible")["more"] = json!([]);
        }),
        (1, "a set repeats a member", |state| {
            *variable(state, "possible") = json!({ "#set": [0, 1, 1] });
        }),
        (1, "content repeats a slot", |state| {
            let pairs = variable(state, "content")["#map"].as_array_mut().unwrap();
            pairs.insert(0, json!([1, 0]));
        }),
    ];
    let (json, recipe) = trace("ceWarm");
    for (state, error, edit) in rows {
        let json = edited(json, |trace| edit(&mut trace["states"][state]));
        let failed = replay((&json, recipe), Fault::None).unwrap_err();
        let expected = format!("state {state}: model state: {error}");
        assert!(failed.starts_with(&expected), "{failed}");
    }
}

/// A trace of another model text, step count or recipe is refused ahead of the replay: one cut short with its recipe
/// and its count, one whose recipe alone is cut, and an entry with another action or another argument, a refused
/// capture's among them, whose entries no variable of the model holds.
#[test]
fn a_prefix_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    fn recipe(trace: &mut Value) -> &mut Vec<Value> {
        let recipe = &mut trace["#meta"]["prefix"]["recipe"];
        recipe.as_array_mut().unwrap()
    }
    let rows: [(&str, &str, Edit); 9] = [
        ("cxA2", "fixture model digest", |trace| {
            trace["#meta"]["prefix"]["model_sha256"] = "0".repeat(64).into();
        }),
        ("cxA2", "fixture length", |trace| {
            trace["states"].as_array_mut().unwrap().pop();
        }),
        ("ceWarm", "fixture length", |trace| {
            trace["states"].as_array_mut().unwrap().pop();
            recipe(trace).pop();
            trace["#meta"]["prefix"]["steps"] = json!(3);
        }),
        ("cxA2", "fixture recipe", |trace| {
            recipe(trace).pop();
        }),
        ("cxA2", "state 4: recipe", |trace| {
            recipe(trace)[3] = "read".into();
        }),
        ("cxA2", "state 7: recipe", |trace| {
            trace["states"][7]["mbt::actionTaken"] = "succeedId".into();
        }),
        ("cxA2", "state 1: recipe", |trace| {
            recipe(trace)[0] = "capture(2)".into();
        }),
        ("slotsExhausted", "state 3: recipe", |trace| {
            recipe(trace)[2] = "capture(2)".into();
        }),
        ("entriesAboveCap", "state 2: recipe", |trace| {
            recipe(trace)[1] = "capture(4)".into();
        }),
    ];
    for (name, error, edit) in rows {
        let (json, recipe) = trace(name);
        let failed = replay((&edited(json, edit), recipe), Fault::None).unwrap_err();
        assert_eq!(failed, error, "{name}");
    }
}

/// A recipe with a step the driver has no call for stops at that step: `cxA2` with one entry changed, in the trace and
/// in the recipe it is held to.
#[test]
fn a_recipe_the_driver_cannot_take_stops_at_its_step() {
    let (json, recipe) = trace("cxA2");
    for (state, entry, error) in [
        (2, "unresolvedId(2)", "the write has a known reply"),
        (
            2,
            "succeedId(1)",
            "succeed of a write with no acknowledged reply",
        ),
        (6, "succeedId(1)", "succeed inside call 2"),
        (7, "applyId(2)", "apply of a write not parked"),
    ] {
        let mut entries: Vec<&str> = recipe.split(' ').collect();
        entries[state - 1] = entry;
        let json = edited(json, |trace| {
            trace["#meta"]["prefix"]["recipe"][state - 1] = entry.into();
            trace["states"][state]["mbt::actionTaken"] = entry.split('(').next().into();
        });
        let failed = replay((&json, &entries.join(" ")), Fault::None).unwrap_err();
        assert_eq!(failed, format!("state {state}: {error}"));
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
    for ((name, committed), recipe) in FIXTURES.into_iter().zip(RECIPES) {
        let generated = made.trace(name);
        assert!(
            generated == committed,
            "{name}: the committed trace differs from the model's"
        );
        let replayed = replay((&generated, recipe), Fault::None);
        let replayed = replayed.unwrap_or_else(|error| panic!("{name}: {error}"));
        actions += replayed.steps.len();
    }
    println!(
        "core replay: traces={} actions={actions} agreement=all",
        FIXTURES.len()
    );
}
