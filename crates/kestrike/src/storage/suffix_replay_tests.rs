//! Replays the suffix model's committed traces against a live [`SuffixLog`] and the delta region its blocks land in.
//!
//! Each trace under `suffix_replay_fixtures` is one run of the suffix family. The replay drives a trace while its steps
//! are of the kinds in the table, and compares the log and
//! the region with the trace's state at the initial state and after each of those steps. [`RUNS`] names, for each
//! trace, the steps driven and the action it stops at. `handoffResumeAdmitsFill` opens with an action of the planned
//! exit, so its initial state alone is compared.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `fill(k, u, split)` | `SuffixLog::frame` and `record` with the INSERT of a new entry |
//! | `evict(r)` | the same with the REMOVE of `r`'s identity |
//! | `replace(r, u, split)` | the same with the REPLACE of `r`'s identity by a new entry |
//! | `seal` | `seal_cut` |
//! | `land(b)` | `take_within`, and the block copied to the unit the log maps it to |
//! | `complete(b)` | the same, then `written` |
//!
//! The log opens where the model starts: session 2 of the model from LSN 0 to the reserved end 3, which it excludes,
//! certified to 0, with a capacity of 4 blocks, over a layout whose delta region holds 4 blocks behind three
//! checkpoint slots. The region is the last four units of an image of that layout's prefix, and every block is packed
//! and read under `BlockWrite::Atomic`. A trace records the model's uncertified limit, and the log runs under it. The
//! model has no queue bound, no flush interval, no stall bound and no recovery I/O share, so the log's stand out of
//! reach: each block is taken through the test's `SuffixLog::take`, which calls `take_within` at tick 0 under a new
//! share that holds the block.
//!
//! The driver borrows the log and the image, and it calls the log directly, below the owner's admission. A model entry
//! stands for a checkpoint entry whose key is the model key's, whose identity names the model id, and whose first
//! extent is the model unit. Each id takes a slot of its own, since the model has no slots. A `split` record's entry
//! names 600 extents, the others in a range that no other entry names, which makes its record span two blocks from an
//! empty one. The owner's publication path would refuse that entry over this layout, whose entry cap is 41 rows, and
//! the log's append does not read the cap.
//!
//! # What is compared
//!
//! - The answer to an append: the block of the position a taken record gets, and for a refused one that the log is
//!   unchanged, that the record names what the model's does, and that the cause is the first bound it reaches by the
//!   model's state and the recorded limit, in the order the log tests them: a span that never fits, the tenure's bound,
//!   the capacity, the reserved end and the uncertified limit.
//! - The head, the durable prefix, the capacity, and the recorded suffix: its session, start, certified end and
//!   reserved end. No driven step moves the capacity or the recorded suffix, so each stands at its opening value.
//! - Whether the open block holds a record. The model's open record is the one the driver appended, and the log's
//!   bytes of it are read from the `seal` on.
//! - The count of pending blocks, and the front one's LSN, session and record, read as the unit a write attempt
//!   carries and handed back through `failed`, behind which the log prints as before. A pending block behind the front
//!   is held to the part the driver sealed under its LSN; its bytes are read once it is the front or lands. Where the
//!   model has none pending, the log hands out a block only behind a split record's append. The replay keeps that
//!   block, and the unit the log hands out for its LSN behind the `seal` must hold the same bytes.
//! - Each unit of the region: the block that `delta::open` reads there, by its LSN, session and record, or the bytes
//!   the image was made with where the model holds its empty block.
//! - The payload units held for a removal: those whose newest removal's position `reusable` refuses against the
//!   durable prefix, with no right outstanding and admission open. The driver pairs the unit with the position its
//!   append returned; no slot is retired, so no slot's stored position is read.
//!
//! Two values of the model are held to the driver and to no answer of the log: its event `ev`, the name of the step's
//! action or `refusedRange` behind an append, and `nextId`, one past the entries that the taken appends brought.
//!
//! Each block the replay reads is compared with its part of the record's bytes as the codec writes them, under the
//! number that a count of the taken appends gives the record, which both parts of a split record carry. Those bytes must
//! decode to the record, and its own fields must name the model's kind and the key, the id and the unit of the entry it
//! brings. A removal carries no unit: it must name the entry the driver appended for the model's old id, and that entry
//! the removed key, id and unit.
//!
//! One mapping stands between the two at a split record. The model's `seal` gives both its blocks their LSNs, where
//! `record` seals and queues the first block at the append and raises the head past it. At the state behind such an
//! append, the log's head is the model's and that one block. The count that `queued` returns is the model's pending
//! blocks, that early block, the open block where it holds a record, and the landed block behind a `land`, which the log
//! holds as its outstanding write and the model no longer counts as pending. In that last state the log hands out no
//! block, and the front one is read once the last state the replay drives is compared and the landed write
//! acknowledged, which is no step of the model.
//!
//! A trace is held to its own recipe by the names of the recorded actions, and a driven step takes its picks as Quint
//! recorded them. The tools crate holds each committed file to the recipe and the limit registered for its name, and
//! the Quint lane makes the bytes again, the picks among them.
//!
//! Every other variable of the model is compared nowhere, its membership, `payload`, pass and ghosts among them. A
//! part's sequence number has no counterpart in the model.
//!
//! # What is not reached
//!
//! No trace is driven to its last state. No driven step appends while a block is pending, completes a block behind a
//! `land`, replaces with a record that fits one block, or is refused at a `replace`, as a span that never fits, at the
//! capacity or past both bounds. None writes a split record's first block ahead of the `seal`, though the log hands it
//! out from the append on. No take meets a refused share or a charge kept past a failed write, since each take's share
//! is new. No block takes an LSN above 2, so none wraps the region. No step drives `certify`, `extend`, `publish`,
//! `startPass`, `publishPass`, `corrupt`, `lose`, `recover`, `fallBack` or an action of the planned exit.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use super::IO_UNIT;
use super::capture_replay_tests::{int, parsed};
use super::checkpoint::tests::{SESSION, entry, layout};
use super::device::BlockWrite;
use super::extent::ExtentLocator;
use super::keyops_replay_tests::altered;
use super::record::Crc32c;
use super::recovery::delta::{self, Cause, PART_HEADER, Record, identity_of, room};
use super::recovery::suffix::{SuffixLimits, SuffixLog, SuffixRefusal};
use super::recovery::suffix_tests::take;
use super::recovery::{CaptureEntry, LSN_SHIFT, reusable};
use super::store_tests::shard;
use crate::failover::records::{Layout, Suffix};

/// One run of the model, its committed trace and how far the replay drives it.
pub(super) struct Run {
    pub(super) name: &'static str,
    pub(super) json: &'static str,
    /// The steps the trace records.
    steps: usize,
    /// The leading steps the replay drives.
    driven: usize,
    /// The action behind them, which the replay does not drive.
    stop: &'static str,
}

macro_rules! runs {
    ($($name:literal: $driven:literal of $steps:literal, $stop:expr;)*) => {
        [$(Run {
            name: $name,
            json: include_str!(concat!("suffix_replay_fixtures/", $name, ".itf.json")),
            steps: $steps,
            driven: $driven,
            stop: $stop,
        }),*]
    };
}

static RUNS: [Run; 36] = runs![
    "tombLost": 3 of 8, "publish";
    "replaceOther": 3 of 9, "publish";
    "replaceWhole": 3 of 10, "publish";
    "removeLostInsertRetained": 3 of 14, "publish";
    "splitCut": 3 of 5, "lose";
    "midRegion": 6 of 12, "publish";
    "logFull": 10 of 12, "extend";
    "chainABC": 3 of 9, "lose";
    "ringReuse": 3 of 14, "publish";
    "wrapRefused": 3 of 9, "lose";
    "sameLevelDamage": 6 of 13, "certify";
    "frontierBehindHole": 3 of 11, "publish";
    "crossLevelDamage": 3 of 16, "publish";
    "exhaustedSuccessor": 3 of 19, "extend";
    "staleUnit": 3 of 13, "publish";
    "publishAfterRecordedRemoval": 3 of 13, "startPass";
    "uncertifiedCap": 7 of 9, "certify";
    "damagedTombReused": 5 of 22, "lose";
    "splitTombFirstDamaged": 7 of 13, "certify";
    "splitTombLastDamaged": 7 of 13, "certify";
    "removedAgain": 5 of 14, "lose";
    "coldFallback": 6 of 11, "certify";
    "coldFallbackRemovedKey": 3 of 15, "publish";
    "coldThenWarm": 6 of 17, "certify";
    "coldAgain": 6 of 16, "certify";
    "fallBackUnnames": 6 of 10, "certify";
    "stopBetweenWrites": 5 of 11, "lose";
    "splitAtClosedEnd": 3 of 10, "lose";
    "damageBelowClosedEnd": 3 of 8, "lose";
    "landBeforeRaise": 5 of 12, "lose";
    "wholeBehindDamage": 6 of 9, "corrupt";
    "damagedTail": 6 of 9, "corrupt";
    "handoffCutExact": 5 of 15, "stopFills";
    "handoffCutDamageReported": 5 of 16, "stopFills";
    "handoffLostDuringDrain": 3 of 9, "stopFills";
    "handoffResumeAdmitsFill": 0 of 3, "stopFills";
];
/// The steps the replay drives, by the action they take. Later steps of these actions stand behind a trace's stop.
const TAKEN: [(&str, usize); 6] = [
    ("complete", 48),
    ("evict", 7),
    ("fill", 47),
    ("land", 2),
    ("replace", 2),
    ("seal", 54),
];
/// The model's `J`.
const BLOCKS: u64 = 4;
/// The model's `RESERVE`, the first tenure's reserved end.
const RESERVE: u64 = 3;
/// The byte the image is made of ahead of every write.
const UNWRITTEN: u8 = 0xEE;
/// The extents of a split record's entry: with either body, more than one block's part holds and less than two.
const SPLIT_EXTENTS: u64 = 600;
/// The units kept for each model id's extents behind its first, the model's own units among those of no id.
const SPLIT_UNITS: u64 = 1 << 10;
/// The bytes of a block's payload ahead of its first part's header: the block's first sequence number and its count of
/// parts.
const FIRST_HEADER: usize = 10;
/// The body bytes of the first part of a record that spans blocks.
const FIRST_PART: usize = room() - FIRST_HEADER - PART_HEADER;

pub(super) fn first_module() -> &'static [u8] {
    let file = include_str!("../../../../quint/suffix.qnt");
    let close = file
        .find("\n}\n")
        .expect("the model closes its first module");
    &file.as_bytes()[..close + "\n}\n".len()]
}

/// How the replay drives the log: as the table of the module doc says, or with the one departure a control makes.
#[derive(Debug, Clone, Copy)]
enum Driver {
    Faithful,
    /// A `complete` step lands its block and makes no call of `written`.
    WrittenDropped,
    /// A `fill` hands the log its entry under another version than the one the replay holds.
    AnotherVersion,
    /// The entry that stands for a new model id departs from it by this edit.
    Entry(fn(&mut CaptureEntry)),
    /// The identity that a removal names departs from the removed entry's by this edit.
    Removed(fn(&mut delta::Identity)),
    /// A `replace` stands for the INSERT of its new entry alone.
    InsertForReplace,
    /// The second block of a split record lands under the sequence number behind its record's.
    AnotherSequence,
    /// A `land` hands its block back through `failed` behind the copy.
    LandFailed,
    /// A comparison takes the front block and keeps it.
    FrontKept,
    /// The block of a split record that the replay keeps ahead of the `seal` is kept with one byte altered.
    EarlyAltered,
    /// The log is closed ahead of an append that the model refuses.
    Closed,
    /// The log is closed behind an append that the model takes, which drops the open block's record.
    OpenDropped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Ins,
    Rem,
    Rep,
}

/// The model's `Mutation`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Mutation {
    pub(super) kind: Kind,
    pub(super) key: u8,
    pub(super) unit: u64,
    pub(super) id: u64,
    pub(super) old: u64,
    old_unit: u64,
    pub(super) split: bool,
}

/// The model's `Block`, whose LSN is -1 where no block landed.
#[derive(Debug, Clone, serde::Deserialize)]
pub(super) struct Block {
    pub(super) lsn: i64,
    session: u64,
    recs: Vec<Mutation>,
    pub(super) damaged: bool,
}

/// The variables of a model state that the replay reads.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    session: u64,
    next_id: u64,
    lsn_head: u64,
    open: Vec<Mutation>,
    reserved: u64,
    capacity: u64,
    start: u64,
    region: BTreeMap<String, Block>,
    pending: Vec<Block>,
    durable: u64,
    certified: u64,
    held: BTreeSet<u64>,
    ev: String,
}

/// State `i` of `trace`, or the variable that is missing or outside its type.
pub(super) fn state<T: serde::de::DeserializeOwned>(trace: &Value, i: usize) -> Result<T, String> {
    let state = trace["states"][i].as_object().ok_or("model state")?;
    let own = |(name, value): (&String, &Value)| {
        let name = name.strip_prefix("suffixCase::suffix::")?;
        Some((name.to_owned(), value.clone()))
    };
    let variables: serde_json::Map<_, _> = state.iter().filter_map(own).collect();
    serde_json::from_value(variables.into()).map_err(|error| format!("model state: {error}"))
}

impl State {
    fn read(trace: &Value, i: usize) -> Result<Self, String> {
        state(trace, i)
    }

    /// Whether the model refused the append this state follows.
    fn refused(&self) -> bool {
        self.ev == "refusedRange"
    }

    /// The cause for which the log refuses, at this state and under the uncertified limit `uncertified`, a record whose
    /// last block lies `span` blocks behind the head: the first bound the record reaches in the order
    /// `SuffixLog::record` documents; `None` where it reaches none.
    fn refusal(&self, span: u64, uncertified: u64) -> Option<SuffixRefusal> {
        if span >= BLOCKS.min(uncertified) {
            return Some(SuffixRefusal::Body);
        }
        let ends = [
            (self.start + BLOCKS, SuffixRefusal::Exhausted),
            (self.capacity, SuffixRefusal::Capacity),
            (self.reserved, SuffixRefusal::Reserved),
            (self.certified + uncertified, SuffixRefusal::Uncertified),
        ];
        let last = self.lsn_head + span;
        let reached = ends.into_iter().find(|&(end, _)| last >= end);
        reached.map(|(_, cause)| cause)
    }
}

/// One step of a trace that the replay drives.
#[derive(Debug)]
enum Step {
    Fill {
        key: u8,
        unit: u64,
        split: bool,
    },
    Evict(Mutation),
    Replace {
        member: Mutation,
        unit: u64,
        split: bool,
    },
    Seal,
    Land(i64),
    Complete(i64),
}

impl Step {
    /// Whether the step appends a record, which the model may refuse.
    fn appends(&self) -> bool {
        match self {
            Self::Fill { .. } | Self::Evict(_) | Self::Replace { .. } => true,
            Self::Seal | Self::Land(_) | Self::Complete(_) => false,
        }
    }

    /// The step of `action` with its arguments, a pick of the model's by its name in `picks`; `None` for an action
    /// the replay does not drive and for arguments that do not read.
    fn parse(action: &str, arguments: &str, picks: &Value) -> Option<Self> {
        let arguments: Vec<&str> = arguments.split(", ").collect();
        let pick = |name: &str| (picks[name]["tag"] == "Some").then(|| &picks[name]["value"]);
        let member = || serde_json::from_value(pick("r")?.clone()).ok();
        let block = || pick("b")?["lsn"].as_i64();
        Some(match (action, arguments.as_slice()) {
            ("fill", [key, unit, split]) => Self::Fill {
                key: key.parse().ok()?,
                unit: unit.parse().ok()?,
                split: split.parse().ok()?,
            },
            ("evict", ["r"]) => Self::Evict(member()?),
            ("replace", ["r", unit, split]) => Self::Replace {
                member: member()?,
                unit: unit.parse().ok()?,
                split: split.parse().ok()?,
            },
            ("seal", [""]) => Self::Seal,
            ("land", ["b"]) => Self::Land(block()?),
            ("complete", ["b"]) => Self::Complete(block()?),
            _ => return None,
        })
    }
}

/// The action recipe entry `i - 1` calls behind its picks, with its arguments. Its name is the action Quint recorded
/// for state `i`.
pub(super) fn declared(trace: &Value, i: usize) -> Result<(&str, &str), String> {
    let entry = trace["#meta"]["suffix"]["recipe"][i - 1].as_str();
    let call = entry.map(|entry| match entry.rsplit_once(".oneOf() ") {
        Some((_, call)) => call,
        None => entry,
    });
    let call = call.map(|call| call.split_once('(').unwrap_or((call, ")")));
    let call = call.and_then(|(action, rest)| Some((action, rest.strip_suffix(')')?)));
    call.filter(|(action, _)| trace["states"][i]["mbt::actionTaken"] == *action)
        .ok_or_else(|| "recipe".into())
}

/// The session that model session `session` stands for: the first tenure's is [`SESSION`].
fn session_of(session: u64) -> u64 {
    SESSION - 2 + session
}

/// The log at the model's start under the uncertified limit `uncertified`, and an unwritten image of its layout's
/// prefix.
fn opened(uncertified: u64) -> (SuffixLog, Vec<u8>) {
    let slots = layout(2);
    let layout = Layout {
        units: slots.units + BLOCKS,
        ..slots
    };
    let limits = SuffixLimits {
        flush_ns: u64::MAX - 1,
        queue_blocks: usize::MAX,
        oldest_ns: u64::MAX,
        uncertified,
    };
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: RESERVE,
    };
    let mut log = SuffixLog::default();
    let opened = log.open((Crc32c::detect(), shard()), (limits, &layout), suffix, 0);
    assert!(opened, "the log opens at the model's start");
    let image = vec![UNWRITTEN; layout.units as usize * IO_UNIT];
    (log, image)
}

/// The log under replay and the image of the prefix of the layout it opened over, whose last [`BLOCKS`] units are the
/// delta region. Both belong to the caller.
struct World<'a> {
    log: &'a mut SuffixLog,
    image: &'a mut [u8],
}

impl World<'_> {
    /// The units of the prefix.
    fn units(&self) -> u64 {
        (self.image.len() / IO_UNIT) as u64
    }

    /// The bytes of prefix unit `unit`.
    fn unit(&mut self, unit: u64) -> &mut [u8] {
        let start = unit as usize * IO_UNIT;
        &mut self.image[start..start + IO_UNIT]
    }
}

/// The block that the log hands a write attempt, where it hands one out: its LSN and its unit.
type Offered = Option<(u64, Box<[u8; IO_UNIT]>)>;

/// The part of a record that a sealed block carries.
struct Part {
    record: Mutation,
    /// The part's place among the record's.
    index: u16,
    /// The sequence number of the record.
    seq: u64,
}

/// What the driver holds of a world it drives: the entries that stand for the model's ids, and what each step left
/// for the comparison.
struct Replay {
    driver: Driver,
    /// The uncertified limit the log runs under.
    uncertified: u64,
    /// The entry each model id's fill or replacement appended. An id joins it with its append and leaves it where the
    /// log refuses that append for the model's cause.
    entries: BTreeMap<u64, CaptureEntry>,
    /// The appends the log took, whose records it numbers from 0.
    appended: u64,
    /// The record of the open block, from its append to the `seal`.
    open: Option<Mutation>,
    /// The part each sealed block carries, by the block's LSN.
    sealed: BTreeMap<i64, Part>,
    /// The block that a `land` left as the log's outstanding write.
    landed: Option<i64>,
    /// The block that the log handed out when the model last had none pending: a split record's first, ahead of the
    /// `seal`.
    early: Offered,
    /// The position of the newest removal of each model unit's entry.
    removals: BTreeMap<u64, u64>,
}

impl Replay {
    fn new(driver: Driver, uncertified: u64) -> Self {
        Self {
            driver,
            uncertified,
            entries: BTreeMap::new(),
            appended: 0,
            open: None,
            sealed: BTreeMap::new(),
            landed: None,
            early: None,
            removals: BTreeMap::new(),
        }
    }

    /// The record that the model's mutation `m` stands for; `None` where `m` names an id no append gave an entry.
    fn record(&self, m: &Mutation) -> Option<Record> {
        let old = || {
            let mut old = self.entries.get(&m.old).map(identity_of)?;
            if let Driver::Removed(edit) = self.driver {
                edit(&mut old);
            }
            Some(old)
        };
        let new = || self.entries.get(&m.id).cloned();
        let cause = Cause::Evict;
        Some(match m.kind {
            Kind::Ins => Record::Insert(new()?),
            Kind::Rep if matches!(self.driver, Driver::InsertForReplace) => Record::Insert(new()?),
            Kind::Rem => Record::Remove {
                identity: old()?,
                cause,
            },
            Kind::Rep => Record::Replace {
                old: old()?,
                cause,
                new: new()?,
            },
        })
    }

    /// Whether `record` names what the model's mutation `m` names: its kind, and for the entry it brings the key, the
    /// model id and the unit, which the entry's first extent covers alone. A removal carries an identity and no unit, so
    /// it must name the entry that its id appended, and that entry the key, the id and the unit.
    fn names(&self, record: &Record, m: &Mutation) -> bool {
        let stands = |entry: &CaptureEntry, id: u64, unit: u64| {
            let (own, others) = entry.extents.split_first().unwrap();
            (entry.key, (entry.allocation >> 32) + 1) == ([m.key; 32], id)
                && delta::span(*own) == (unit, unit + 1)
                && others
                    .iter()
                    .all(|&bits| delta::span(bits).0 >= SPLIT_UNITS)
        };
        let brought = |entry: &CaptureEntry| stands(entry, m.id, m.unit);
        let removed = |identity: &delta::Identity| {
            let entry = self.entries.get(&m.old);
            entry.is_some_and(|entry| {
                *identity == identity_of(entry) && stands(entry, m.old, m.old_unit)
            })
        };
        match (m.kind, record) {
            (Kind::Ins, Record::Insert(new)) => brought(new),
            (Kind::Rem, Record::Remove { identity, .. }) => removed(identity),
            (Kind::Rep, Record::Replace { old, new, .. }) => removed(old) && brought(new),
            _ => false,
        }
    }

    /// Runs `step`, which takes `world` from the model state `before` to `after`.
    fn act(
        &mut self,
        world: &mut World<'_>,
        step: Step,
        (before, after): (&State, &State),
    ) -> Result<(), String> {
        let removal = |member: &Mutation| Mutation {
            kind: Kind::Rem,
            key: member.key,
            unit: member.unit,
            id: 0,
            old: member.id,
            old_unit: member.unit,
            split: false,
        };
        match step {
            Step::Fill { key, unit, split } => {
                let fill = Mutation {
                    kind: Kind::Ins,
                    key,
                    unit,
                    id: before.next_id,
                    old: 0,
                    old_unit: 0,
                    split,
                };
                self.append(world, fill, (before, after))
            }
            Step::Evict(member) => self.append(world, removal(&member), (before, after)),
            Step::Replace {
                member,
                unit,
                split,
            } => {
                let replacement = Mutation {
                    kind: Kind::Rep,
                    unit,
                    id: before.next_id,
                    split,
                    ..removal(&member)
                };
                self.append(world, replacement, (before, after))
            }
            Step::Seal => {
                let m = self.open.take().ok_or("seal of an empty block")?;
                let head = before.lsn_head as i64;
                if world.log.next_seq() != self.appended {
                    return Err("record sequence".into());
                }
                let seq = self.appended - 1;
                let part = |record: Mutation, index| Part { record, index, seq };
                if m.split {
                    self.sealed.insert(head + 1, part(m.clone(), 1));
                }
                self.sealed.insert(head, part(m, 0));
                match world.log.seal_cut() == after.lsn_head {
                    true => Ok(()),
                    false => Err("cut".into()),
                }
            }
            Step::Land(lsn) => {
                self.landed = Some(lsn);
                self.land(world, lsn)?;
                if matches!(self.driver, Driver::LandFailed) {
                    world.log.failed(lsn as u64);
                }
                Ok(())
            }
            Step::Complete(lsn) => {
                self.land(world, lsn)?;
                if !matches!(self.driver, Driver::WrittenDropped) {
                    world.log.written(lsn as u64);
                }
                Ok(())
            }
        }
    }

    /// Appends the record of `m` and compares the log's answer with the model's.
    fn append(
        &mut self,
        world: &mut World<'_>,
        m: Mutation,
        (before, after): (&State, &State),
    ) -> Result<(), String> {
        if m.kind != Kind::Rem {
            let mut new = entry(m.id as usize - 1, 1, m.unit);
            (new.key, new.session) = ([m.key; 32], session_of(before.session));
            if m.split {
                let own = |at| ExtentLocator::new(m.id * SPLIT_UNITS + at, 1);
                let own = (1..SPLIT_EXTENTS).map(own);
                new.extents.extend(own.map(|extent| extent.unwrap().bits()));
            }
            if let Driver::Entry(edit) = self.driver {
                edit(&mut new);
            }
            self.entries.insert(m.id, new);
        }
        let mut record = self.record(&m).ok_or("append of no known entry")?;
        if matches!(self.driver, Driver::AnotherVersion)
            && let Record::Insert(new) = &mut record
        {
            new.version += 1;
        }
        if matches!(self.driver, Driver::Closed) && after.refused() {
            world.log.close();
        }
        let unchanged = format!("{:?}", world.log);
        let answer = world.log.append(0, &record);
        let span = u64::from(m.split);
        let last = before.lsn_head + span;
        match answer {
            Ok(position) if !after.refused() && position >> LSN_SHIFT == last => {
                if m.kind != Kind::Ins {
                    self.removals.insert(m.old_unit, position);
                }
                self.appended += 1;
                self.open = Some(m);
                if matches!(self.driver, Driver::OpenDropped) {
                    world.log.close();
                }
                Ok(())
            }
            Err(cause)
                if after.refused() && Some(cause) == before.refusal(span, self.uncertified) =>
            {
                // No sealed block will show a refused record, so it is held to the model's mutation here.
                if !self.names(&record, &m) {
                    return Err("refused record".into());
                }
                self.entries.remove(&m.id);
                match format!("{:?}", world.log) == unchanged {
                    true => Ok(()),
                    false => Err("a refused append changed the log".into()),
                }
            }
            _ => {
                let block = answer.map(|position| position >> LSN_SHIFT);
                Err(format!("append {block:?}"))
            }
        }
    }

    /// Lands the block the log hands its writer, which must be block `lsn`, on the unit the log maps it to.
    fn land(&self, world: &mut World<'_>, lsn: i64) -> Result<(), String> {
        let (taken, mut bytes) = take(world.log).ok_or("no block waits for its write")?;
        if taken as i64 != lsn {
            return Err(format!("the writer gives block {taken}"));
        }
        let second = self.sealed.get(&lsn).filter(|part| part.index == 1);
        if let (Driver::AnotherSequence, Some(part)) = (self.driver, second) {
            let block = delta::Block {
                shard: shard(),
                session: SESSION,
                lsn: taken,
            };
            let mut payload = bytes[bytes.len() - room()..].to_vec();
            // The block's first sequence, and that of its one part's header behind the kind and the length.
            payload[0] += 1;
            payload[FIRST_HEADER + 4] += 1;
            delta::seal_into(Crc32c::detect(), block, &payload, &mut bytes);
            // The block still reads as one part, under the number it was given, so the comparison alone refuses it.
            let read = delta::decode(Crc32c::detect(), block, SESSION, &bytes[..], Vec::new());
            let numbers = read.map(|parts| parts.iter().map(|(head, _)| head.seq).collect());
            assert_eq!(numbers, Ok(vec![part.seq + 1]));
        }
        let units = world.units();
        let unit = world.log.unit(taken).filter(|&unit| unit < units);
        let unit = unit.ok_or("the log maps no unit")?;
        world.unit(unit).copy_from_slice(&bytes[..]);
        Ok(())
    }

    /// The part sealed under the LSN of the model's `block`, where the block's records are those it should name: the
    /// part's record at the record's first part, and none at its second.
    fn part(&self, block: &Block) -> Option<&Part> {
        let part = self.sealed.get(&block.lsn)?;
        let named = match part.index {
            0 => block.recs == [part.record.clone()],
            _ => block.recs.is_empty(),
        };
        named.then_some(part)
    }

    /// Whether `bytes` read as the model's `block`: its LSN and session, and the [`part`](Self::part) sealed under
    /// that LSN.
    fn reads(&self, block: &Block, bytes: &[u8]) -> bool {
        let Some(part) = self.part(block) else {
            return false;
        };
        let m = &part.record;
        let Some(record) = self.record(m) else {
            return false;
        };
        let (kind, body) = record.body().unwrap();
        if !self.names(&record, m) || Record::decode(kind, &body) != Some(record) {
            return false;
        }
        let (count, body) = match (m.split, part.index) {
            (false, _) => (1, &body[..]),
            (true, 0) => (2, &body[..FIRST_PART]),
            (true, _) => (2, &body[FIRST_PART..]),
        };
        let expected = delta::Block {
            shard: shard(),
            session: session_of(block.session),
            lsn: block.lsn as u64,
        };
        let (crc, mut bytes) = (Crc32c::detect(), bytes.to_vec());
        let atomic = BlockWrite::Atomic;
        let parts = delta::open(
            crc,
            atomic,
            expected,
            expected.session,
            &mut bytes,
            Vec::new(),
        );
        match parts.as_deref() {
            Ok([(head, read)]) => {
                (head.kind, head.seq, head.index, head.count, *read)
                    == (kind, part.seq, part.index, count, body)
            }
            _ => false,
        }
    }

    /// The block that `log` hands a write attempt, handed back through `failed`, once the log prints as it did ahead
    /// of the take.
    fn offered(&self, log: &mut SuffixLog) -> Result<Offered, String> {
        let before = format!("{log:?}");
        let offered = take(log);
        if let Some((lsn, _)) = offered
            && !matches!(self.driver, Driver::FrontKept)
        {
            log.failed(lsn);
        }
        match format!("{log:?}") == before {
            true => Ok(offered),
            false => Err("the read of the front block changed the log".into()),
        }
    }

    /// Compares the block that `log` hands a write attempt with the model's lowest pending block, and each further
    /// pending block with the part sealed under its LSN, whose bytes the log hands out later. Where the model has none
    /// pending, the log hands out a block only behind a split record's append, which queued it at the model's head.
    /// That block is kept, and the unit handed out for its LSN once the model holds the block pending must equal it:
    /// the log encodes the same bytes for every write attempt of a block.
    fn front(&mut self, log: &mut SuffixLog, st: &State) -> Result<(), String> {
        let offered = self.offered(log)?;
        let Some(front) = st.pending.iter().min_by_key(|block| block.lsn) else {
            let early = self.open.as_ref().filter(|open| open.split);
            if offered.as_ref().map(|(lsn, _)| *lsn) != early.map(|_| st.lsn_head) {
                return Err("block ahead of its seal".into());
            }
            self.early = offered;
            if let (Driver::EarlyAltered, Some((_, kept))) = (self.driver, &mut self.early) {
                kept[0] ^= 1;
            }
            return Ok(());
        };
        let (lsn, bytes) = offered.ok_or("front block")?;
        if lsn as i64 != front.lsn || !self.reads(front, &bytes[..]) {
            return Err("front block".into());
        }
        if let Some((early, kept)) = &self.early
            && *early == lsn
            && *kept != bytes
        {
            return Err("early block".into());
        }
        let sealed = |block: &Block| block.session == st.session && self.part(block).is_some();
        match st.pending.iter().all(sealed) {
            true => Ok(()),
            false => Err("pending blocks".into()),
        }
    }

    /// Compares `world` with the model state `st` and names the first component that differs.
    fn agree(&mut self, world: &mut World<'_>, st: &State) -> Result<(), String> {
        // The driver's own count of entries, which shows that a refused append left none.
        if self.entries.len() as u64 + 1 != st.next_id {
            return Err("next id".into());
        }
        let log = &mut *world.log;
        let recorded = log.recorded();
        // The block that a split record's append sealed and queued, which the model counts from the `seal` on.
        let early = u64::from(self.open.as_ref().is_some_and(|open| open.split));
        for (component, actual, model) in [
            ("head", log.head(), st.lsn_head + early),
            ("durable prefix", log.durable(), st.durable),
            ("session", recorded.session, session_of(st.session)),
            ("start", recorded.start, st.start),
            ("certified end", recorded.certified, st.certified),
            ("reserved end", recorded.end, st.reserved),
            ("capacity", log.capacity(), st.capacity),
        ] {
            if actual != model {
                return Err(component.into());
            }
        }
        let (blocks, open_bytes) = log.queued();
        let holds = open_bytes > 0;
        let model_holds = !st.open.is_empty();
        if holds != model_holds || st.open != self.open.as_slice() {
            return Err("open record".into());
        }
        // `queued` counts the open block once it holds a record, which the model keeps apart from its pending ones.
        let landed = self.landed.is_some();
        let uncounted = usize::from(holds) + early as usize + usize::from(landed);
        if blocks != st.pending.len() + uncounted {
            return Err("pending blocks".into());
        }
        if !landed {
            self.front(log, st)?;
        } else if self.offered(log)?.is_some() {
            return Err("outstanding write".into());
        }
        let durable = log.durable();
        let first = world.units() - BLOCKS;
        if st.region.len() as u64 != BLOCKS {
            return Err("region units".into());
        }
        for at in 0..BLOCKS {
            let unit = world.unit(first + at);
            let agrees = match st.region.get(&at.to_string()) {
                Some(block) if block.lsn < 0 => {
                    (block.lsn, block.session, block.recs.is_empty()) == (-1, 0, true)
                        && unit.iter().all(|&byte| byte == UNWRITTEN)
                }
                Some(block) => self.reads(block, unit),
                None => false,
            };
            if !agrees {
                return Err(format!("region unit {at}"));
            }
        }
        let unreleased = self
            .removals
            .iter()
            .filter(|(_, position)| !reusable(0, **position, durable, false));
        let units: BTreeSet<u64> = unreleased.map(|(unit, _)| *unit).collect();
        match units == st.held {
            true => Ok(()),
            false => Err("held units".into()),
        }
    }
}

/// Replays the first `run.driven` steps of `json`, the trace of `run` or an altered copy of it, under `driver`, and
/// returns their actions. It first holds the trace to the steps of `run`, every recorded action to the name its recipe
/// entry calls, and the action behind the driven steps to the stop of `run`, which the replay does not drive.
///
/// # Errors
///
/// `fixture` and what is refused, for a trace whose text, record, uncertified limit or length does not stand; else the
/// first disagreement, behind the index of its state.
fn replay(run: &Run, json: &str, driver: Driver) -> Result<Vec<String>, String> {
    let trace = parsed(json, "suffix", first_module())?;
    let at = |i: usize| move |error: String| format!("state {i}: {error}");
    let uncertified = trace["#meta"]["suffix"]["uncertified"].as_u64();
    let uncertified = uncertified.filter(|&limit| limit > 0);
    let uncertified = uncertified.ok_or("fixture uncertified limit")?;
    let (mut log, mut image) = opened(uncertified);
    let mut world = World {
        log: &mut log,
        image: &mut image,
    };
    if trace["states"].as_array().unwrap().len() != run.steps + 1 {
        return Err("fixture steps".into());
    }
    for i in 1..=run.steps {
        declared(&trace, i).map_err(at(i))?;
    }
    let behind = run.driven + 1;
    let drives = TAKEN.iter().any(|(action, _)| *action == run.stop);
    if drives || trace["states"][behind]["mbt::actionTaken"] != run.stop {
        return Err(at(behind)("stop action".into()));
    }
    if trace["states"][0]["mbt::actionTaken"] != "init" {
        return Err(at(0)("initial action".into()));
    }
    let mut replay = Replay::new(driver, uncertified);
    let mut before = State::read(&trace, 0).map_err(at(0))?;
    if before.ev != "init" {
        return Err(at(0)("event".into()));
    }
    replay.agree(&mut world, &before).map_err(at(0))?;
    let mut taken = Vec::new();
    for i in 1..=run.driven {
        let (action, arguments) = declared(&trace, i).map_err(at(i))?;
        let picks = &trace["states"][i]["mbt::nondetPicks"];
        let step = Step::parse(action, arguments, picks).ok_or_else(|| at(i)("recipe".into()))?;
        let after = State::read(&trace, i).map_err(at(i))?;
        if after.ev != action && !(step.appends() && after.refused()) {
            return Err(at(i)("event".into()));
        }
        replay
            .act(&mut world, step, (&before, &after))
            .map_err(at(i))?;
        replay.agree(&mut world, &after).map_err(at(i))?;
        taken.push(action.into());
        before = after;
    }
    // The world ends here, so the acknowledgment of a landed block is no step of the model.
    if let Some(lsn) = replay.landed {
        world.log.written(lsn as u64);
        replay.front(world.log, &before).map_err(at(run.driven))?;
    }
    Ok(taken)
}

/// The runs, each once: a second row of one run would stand for a trace that no replay reads.
fn runs() -> &'static [Run] {
    let names: BTreeSet<_> = RUNS.iter().map(|run| run.name).collect();
    assert_eq!(names.len(), RUNS.len(), "a run stands twice");
    &RUNS
}

/// Each committed trace agrees with the log and the region at its initial state and after each step the replay
/// drives, as [`TAKEN`] counts them, and the replay stops at the trace's first action of another kind. Two of the
/// appends are refused: the last one of `logFull` at the reserved end and that of `uncertifiedCap` at the uncertified
/// limit.
#[test]
fn committed_suffix_traces_replay() {
    let mut counts = BTreeMap::new();
    for run in runs() {
        let taken = replay(run, run.json, Driver::Faithful)
            .unwrap_or_else(|error| panic!("{}: {error}", run.name));
        for action in taken {
            *counts.entry(action).or_insert(0) += 1;
        }
    }
    let counts: Vec<(&str, usize)> = counts.iter().map(|(a, n)| (a.as_str(), *n)).collect();
    assert_eq!(counts, TAKEN);
}

pub(super) fn run(name: &str) -> &'static Run {
    RUNS.iter().find(|run| run.name == name).unwrap()
}

/// The disagreement of the trace of run `name` with `edit` applied to it.
fn failure(name: &str, edit: impl FnOnce(&mut Value)) -> String {
    let run = run(name);
    replay(run, &altered(run.json, edit), Driver::Faithful).unwrap_err()
}

/// The variable `name` of state `i` in a trace as Quint wrote it.
fn var<'v>(trace: &'v mut Value, i: usize, name: &str) -> &'v mut Value {
    &mut trace["states"][i][format!("suffixCase::suffix::{name}")]
}

/// The block of region unit `at` in state `i`: Quint writes the map as pairs in key order.
fn region(trace: &mut Value, i: usize, at: usize) -> &mut Value {
    &mut var(trace, i, "region")["#map"][at][1]
}

/// Each driver departs from the table of the module doc in one call or in one value of its mapping and disagrees at the
/// first state that shows it: a completed block the log is never told of; an entry under another version; an entry on
/// another unit, on two units, with a second extent on a model unit, under another key and under another id; a removal
/// of another version of its entry; a REPLACE that stands as an INSERT; a second block under another sequence number; a
/// landed block handed back; a front block that a comparison keeps; a split record's early block kept with a byte
/// altered; a log that holds no open record behind a taken append; and a log that refuses for another cause than the
/// model's state gives. A log under an uncertified limit of four blocks takes the REMOVE that the model refuses under
/// its limit of two.
#[test]
fn a_driver_that_departs_from_the_model_and_a_log_under_a_wider_limit_fail_at_their_states() {
    let split = "splitTombFirstDamaged";
    for (name, driver, error) in [
        (
            "tombLost",
            Driver::WrittenDropped,
            "state 3: durable prefix",
        ),
        ("tombLost", Driver::AnotherVersion, "state 2: front block"),
        (
            "tombLost",
            Driver::Entry(|entry| entry.extents[0] = ExtentLocator::new(2, 1).unwrap().bits()),
            "state 2: front block",
        ),
        (
            "tombLost",
            Driver::Entry(|entry| entry.extents[0] = ExtentLocator::new(1, 2).unwrap().bits()),
            "state 2: front block",
        ),
        (
            "tombLost",
            Driver::Entry(|entry| entry.extents.push(ExtentLocator::new(2, 1).unwrap().bits())),
            "state 2: front block",
        ),
        (
            "tombLost",
            Driver::Entry(|entry| entry.key[0] += 1),
            "state 2: front block",
        ),
        (
            "tombLost",
            Driver::Entry(|entry| entry.allocation += 1 << 32),
            "state 2: front block",
        ),
        (
            "sameLevelDamage",
            Driver::Removed(|removed| removed.version += 1),
            "state 5: front block",
        ),
        (split, Driver::InsertForReplace, "state 5: front block"),
        (split, Driver::AnotherSequence, "state 7: region unit 2"),
        ("splitCut", Driver::LandFailed, "state 3: outstanding write"),
        (
            "damagedTombReused",
            Driver::FrontKept,
            "state 2: the read of the front block changed the log",
        ),
        ("splitCut", Driver::EarlyAltered, "state 2: early block"),
        ("logFull", Driver::Closed, "state 10: append Err(Closed)"),
        ("tombLost", Driver::OpenDropped, "state 1: open record"),
    ] {
        let run = run(name);
        assert_eq!(replay(run, run.json, driver).unwrap_err(), error);
    }
    let wider = failure("uncertifiedCap", |trace| {
        trace["#meta"]["suffix"]["uncertified"] = 4.into();
    });
    assert_eq!(wider, "state 7: append Ok(2)");
}

/// Each edit to one compared variable of a recorded state or to one field of a refused removal's pick, made alone,
/// fails its trace at that state on the component the row names, the initial state among them. The last eight stand
/// where the comparison counts a block apart: behind a split record's append, at both its blocks, behind a `land` and
/// at the block of its second part.
#[test]
fn an_altered_suffix_trace_fails_at_the_state_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(&str, &str, Edit); 46] = [
        ("tombLost", "state 0: event", |trace| {
            *var(trace, 0, "ev") = "fill".into();
        }),
        ("tombLost", "state 0: reserved end", |trace| {
            *var(trace, 0, "reserved") = int(4);
        }),
        ("tombLost", "state 1: event", |trace| {
            *var(trace, 1, "ev") = "evict".into();
        }),
        ("tombLost", "state 1: event", |trace| {
            *var(trace, 1, "ev") = "no action".into();
        }),
        ("uncertifiedCap", "state 7: refused record", |trace| {
            trace["states"][7]["mbt::nondetPicks"]["r"]["value"]["key"] = int(2);
        }),
        ("uncertifiedCap", "state 7: refused record", |trace| {
            trace["states"][7]["mbt::nondetPicks"]["r"]["value"]["unit"] = int(2);
        }),
        ("tombLost", "state 2: event", |trace| {
            *var(trace, 2, "ev") = "refusedRange".into();
        }),
        ("tombLost", "state 1: append Ok(0)", |trace| {
            *var(trace, 1, "ev") = "refusedRange".into();
        }),
        ("logFull", "state 10: append Err(Reserved)", |trace| {
            *var(trace, 10, "ev") = "fill".into();
        }),
        ("tombLost", "state 2: cut", |trace| {
            *var(trace, 2, "lsnHead") = int(2);
        }),
        ("tombLost", "state 1: head", |trace| {
            *var(trace, 1, "lsnHead") = int(1);
        }),
        ("tombLost", "state 3: durable prefix", |trace| {
            *var(trace, 3, "durable") = int(0);
        }),
        ("tombLost", "state 1: session", |trace| {
            *var(trace, 1, "session") = int(4);
        }),
        ("tombLost", "state 1: start", |trace| {
            *var(trace, 1, "start") = int(1);
        }),
        ("tombLost", "state 3: certified end", |trace| {
            *var(trace, 3, "certified") = int(1);
        }),
        ("tombLost", "state 1: reserved end", |trace| {
            *var(trace, 1, "reserved") = int(4);
        }),
        ("tombLost", "state 1: capacity", |trace| {
            *var(trace, 1, "capacity") = int(5);
        }),
        ("tombLost", "state 1: next id", |trace| {
            *var(trace, 1, "nextId") = int(3);
        }),
        ("tombLost", "state 1: open record", |trace| {
            *var(trace, 1, "open") = serde_json::json!([]);
        }),
        ("tombLost", "state 1: open record", |trace| {
            var(trace, 1, "open")[0]["unit"] = int(2);
        }),
        ("tombLost", "state 1: open record", |trace| {
            let open = var(trace, 1, "open").as_array_mut().unwrap();
            open.push(open[0].clone());
        }),
        ("splitCut", "state 1: open record", |trace| {
            var(trace, 1, "open")[0]["split"] = false.into();
        }),
        ("tombLost", "state 2: pending blocks", |trace| {
            *var(trace, 2, "pending") = serde_json::json!({ "#set": [] });
        }),
        ("tombLost", "state 2: front block", |trace| {
            var(trace, 2, "pending")["#set"][0]["lsn"] = int(1);
        }),
        ("tombLost", "state 2: front block", |trace| {
            var(trace, 2, "pending")["#set"][0]["session"] = int(4);
        }),
        ("tombLost", "state 2: front block", |trace| {
            var(trace, 2, "pending")["#set"][0]["recs"][0]["key"] = int(2);
        }),
        ("tombLost", "state 3: region unit 0", |trace| {
            region(trace, 3, 0)["lsn"] = int(4);
        }),
        ("tombLost", "state 3: region unit 0", |trace| {
            region(trace, 3, 0)["session"] = int(4);
        }),
        ("tombLost", "state 3: region unit 0", |trace| {
            region(trace, 3, 0)["recs"][0]["unit"] = int(2);
        }),
        ("tombLost", "state 3: region unit 0", |trace| {
            let empty = region(trace, 3, 1).clone();
            *region(trace, 3, 0) = empty;
        }),
        ("tombLost", "state 3: region unit 1", |trace| {
            let landed = region(trace, 3, 0).clone();
            *region(trace, 3, 1) = landed;
        }),
        ("tombLost", "state 3: region unit 1", |trace| {
            region(trace, 3, 1)["lsn"] = int(-2);
        }),
        ("tombLost", "state 3: region unit 1", |trace| {
            region(trace, 3, 1)["session"] = int(2);
        }),
        ("tombLost", "state 3: region unit 1", |trace| {
            let recs = region(trace, 3, 0)["recs"].clone();
            region(trace, 3, 1)["recs"] = recs;
        }),
        ("tombLost", "state 3: region units", |trace| {
            let empty = region(trace, 3, 1).clone();
            let units = var(trace, 3, "region")["#map"].as_array_mut().unwrap();
            units.push(serde_json::json!([int(4), empty]));
        }),
        ("tombLost", "state 3: region unit 3", |trace| {
            var(trace, 3, "region")["#map"][3][0] = int(4);
        }),
        ("sameLevelDamage", "state 5: held units", |trace| {
            *var(trace, 5, "held") = serde_json::json!({ "#set": [] });
        }),
        ("sameLevelDamage", "state 6: held units", |trace| {
            *var(trace, 6, "held") = serde_json::json!({ "#set": [int(1)] });
        }),
        ("splitCut", "state 1: head", |trace| {
            *var(trace, 1, "lsnHead") = int(1);
        }),
        ("splitCut", "state 2: pending blocks", |trace| {
            let blocks = var(trace, 2, "pending")["#set"].as_array_mut().unwrap();
            let second = blocks.iter_mut().find(|block| block["lsn"] == int(1));
            second.unwrap()["session"] = int(4);
        }),
        ("splitCut", "state 2: pending blocks", |trace| {
            let blocks = var(trace, 2, "pending")["#set"].as_array_mut().unwrap();
            let second = blocks.iter_mut().find(|block| block["lsn"] == int(1));
            second.unwrap()["lsn"] = int(2);
        }),
        ("splitCut", "state 3: pending blocks", |trace| {
            *var(trace, 3, "pending") = serde_json::json!({ "#set": [] });
        }),
        ("splitCut", "state 3: front block", |trace| {
            var(trace, 3, "pending")["#set"][0]["lsn"] = int(2);
        }),
        ("splitCut", "state 3: front block", |trace| {
            var(trace, 3, "pending")["#set"][0]["session"] = int(4);
        }),
        ("splitCut", "state 3: front block", |trace| {
            let recs = region(trace, 3, 0)["recs"].clone();
            var(trace, 3, "pending")["#set"][0]["recs"] = recs;
        }),
        ("splitTombFirstDamaged", "state 7: region unit 2", |trace| {
            region(trace, 7, 2)["session"] = int(4);
        }),
    ];
    for (name, error, edit) in rows {
        assert_eq!(failure(name, edit), error, "{name}");
    }
}

/// The trace with its last step taken out of its states, its recipe and its record alike.
fn shortened(trace: &mut Value) {
    trace["states"].as_array_mut().unwrap().pop();
    let record = &mut trace["#meta"]["suffix"];
    record["recipe"].as_array_mut().unwrap().pop();
    record["steps"] = 7.into();
}

/// A trace of another model text, one whose step count is not its recipe's length or whose states are not one more,
/// one of another length than its run's whose record, recipe and states agree, one with no uncertified limit or a limit
/// of no block, one with a set or a map that repeats a member or a tag of another form, and one that records another
/// action than its recipe's, also behind the driven steps, or another first action than `init`, are refused by name. So
/// are a driven entry whose arguments do not read, a `seal` with an argument among them, a `complete` with no pick of
/// its block, and an action behind the driven steps that is not the run's stop or that the replay drives. A recipe entry
/// that names its recorded action with another unit reaches the log and fails at the open record.
#[test]
fn a_suffix_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    type Edit = fn(&mut Value);
    let tomb = run("tombLost");
    let short = altered(tomb.json, shortened);
    assert!(parsed(&short, "suffix", first_module()).is_ok());
    let stops_at_a_driven_action = Run {
        driven: 2,
        stop: "complete",
        ..*tomb
    };
    let stopped = replay(&stops_at_a_driven_action, tomb.json, Driver::Faithful);
    assert_eq!(stopped.unwrap_err(), "state 3: stop action");
    let rows: [(&str, Edit); 20] = [
        ("fixture steps", shortened),
        ("fixture #set", |trace| {
            *var(trace, 0, "ev") = serde_json::json!({ "#set": "init" });
        }),
        ("fixture #tup", |trace| {
            *var(trace, 0, "ev") = serde_json::json!({ "#tup": "init" });
        }),
        ("fixture #set", |trace| {
            let blocks = var(trace, 2, "pending")["#set"].as_array_mut().unwrap();
            blocks.push(blocks[0].clone());
        }),
        ("fixture #map", |trace| {
            let empty = region(trace, 3, 1).clone();
            let units = var(trace, 3, "region")["#map"].as_array_mut().unwrap();
            units.insert(0, serde_json::json!([int(0), empty]));
        }),
        ("fixture #bigint", |trace| {
            *var(trace, 8, "nextId") = serde_json::json!({ "#bigint": "two" });
        }),
        ("state 0: initial action", |trace| {
            trace["states"][0]["mbt::actionTaken"] = "lose".into();
        }),
        ("fixture uncertified limit", |trace| {
            trace["#meta"]["suffix"]["uncertified"] = 0.into();
        }),
        ("state 2: recipe", |trace| {
            trace["#meta"]["suffix"]["recipe"][1] = "seal(1)".into();
        }),
        ("state 3: recipe", |trace| {
            trace["states"][3]["mbt::nondetPicks"]["b"]["tag"] = "None".into();
        }),
        ("state 4: stop action", |trace| {
            trace["states"][4]["mbt::actionTaken"] = "lose".into();
            trace["#meta"]["suffix"]["recipe"][3] = "lose".into();
        }),
        ("fixture model digest", |trace| {
            trace["#meta"]["suffix"]["model_sha256"] = "stale".into();
        }),
        ("fixture steps", |trace| {
            trace["states"].as_array_mut().unwrap().pop();
        }),
        ("fixture steps", |trace| {
            trace["#meta"]["suffix"]["steps"] = 7.into();
        }),
        ("fixture uncertified limit", |trace| {
            trace["#meta"]["suffix"]["uncertified"] = Value::Null;
        }),
        ("state 2: recipe", |trace| {
            trace["#meta"]["suffix"]["recipe"][1] = "certify".into();
        }),
        ("state 3: recipe", |trace| {
            trace["states"][3]["mbt::actionTaken"] = "land".into();
        }),
        ("state 5: recipe", |trace| {
            trace["states"][5]["mbt::actionTaken"] = "land".into();
        }),
        ("state 1: recipe", |trace| {
            trace["#meta"]["suffix"]["recipe"][0] = "fill(1, 1)".into();
        }),
        ("state 1: open record", |trace| {
            trace["#meta"]["suffix"]["recipe"][0] = "fill(1, 2, false)".into();
        }),
    ];
    for (error, edit) in rows {
        assert_eq!(failure("tombLost", edit), error);
    }
}

/// Under an uncertified limit of one block the log refuses a record that spans two as one that never fits, ahead of
/// the ends of the range, and the cause expected of it is that one. A record that reaches no bound has no cause, so its
/// refusal would agree with none.
#[test]
fn a_record_wider_than_the_uncertified_limit_is_refused_as_one_that_never_fits() {
    let trace = parsed(run("tombLost").json, "suffix", first_module()).unwrap();
    let start = State::read(&trace, 0).unwrap();
    let mut refused = start.clone();
    refused.ev = "refusedRange".into();
    let (mut log, mut image) = opened(1);
    let mut world = World {
        log: &mut log,
        image: &mut image,
    };
    let fill = Step::Fill {
        key: 1,
        unit: 1,
        split: true,
    };
    let mut replay = Replay::new(Driver::Faithful, 1);
    assert_eq!(replay.act(&mut world, fill, (&start, &refused)), Ok(()));
    assert_eq!(start.refusal(1, 1), Some(SuffixRefusal::Body));
    assert_eq!(start.refusal(0, 4), None);
}

/// Quint makes each recipe's trace again; the committed fixture must equal it byte for byte, so the workspace replay
/// of the committed fixtures replays the model's traces. The run reports the steps the replay drives.
#[test]
#[ignore = "generated suffix traces; the quint lane runs it with Quint on PATH"]
fn generated_suffix_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    let traces = ReplayScratch::tool("suffix", "suffix_fixtures", &[]);
    let mut steps = 0;
    for run in runs() {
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
