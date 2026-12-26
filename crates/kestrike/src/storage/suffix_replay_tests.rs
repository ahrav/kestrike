//! Replays the suffix model's committed traces against a live [`SuffixLog`] and the delta region its blocks land in.
//!
//! Each trace under `suffix_replay_fixtures` is one run of the suffix family, its recipe as the unchanged
//! `quint/suffix.qnt` takes it: thirty traces of 369 steps. The replay drives each trace from its initial state up
//! to its first step of a kind the table below leaves out, 130 steps in twenty-nine traces, and compares the log and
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
//!   unchanged and that the cause is the first that the model's state gives in the order the log tests them, the
//!   tenure's bound, the capacity, the reserved end and the uncertified limit.
//! - The head, the durable prefix, the capacity, and the recorded suffix: its session, start, certified end and
//!   reserved end. No driven step moves the capacity or the recorded suffix, so each stands at its opening value.
//! - The model's event `ev`: the name of the step's action, or `refusedRange` behind an append.
//! - The next entry's id, which is one past the entries that the taken appends brought.
//! - Whether the open block holds a record. The model's open record is the one the driver appended, and the log's
//!   bytes of it are read from the `seal` on.
//! - The count of pending blocks, and the front one's LSN, session and record, read as the unit a write attempt
//!   carries and handed back through `failed`.
//! - Each unit of the region: the block that `delta::open` reads there, by its LSN, session and record, or the bytes
//!   the image was made with where the model holds its empty block.
//! - The payload units held for a removal: those whose newest removal's position `reusable` refuses against the
//!   durable prefix, with no right outstanding and admission open. The driver pairs the unit with the position its
//!   append returned; no slot is retired, so no slot's stored position is read.
//!
//! Each block the replay reads is compared with its part of the record's bytes as the codec writes them. Those bytes
//! must decode to the record, the record's own fields must name the model's kind, key, ids and units, and the two parts
//! of a split record must carry the one sequence number the log gave it.
//!
//! One mapping stands between the two at a split record. The model's `seal` gives both its blocks their LSNs, where
//! `record` queues the first block at the append and raises the head past it. At the state behind such an append, the
//! log's head and its queued blocks are the model's and that one block. Behind a `land` the log still holds the landed
//! block as its outstanding write, which the model no longer counts as pending, so its queued blocks are the model's
//! and that one, and the log hands out no block. The front one is read there once the run's last state is compared and
//! the landed write acknowledged, which is no step of the model.
//!
//! A trace is held to its own recipe by the names of the recorded actions, and a driven step takes its picks as Quint
//! recorded them. The tools crate holds each committed file to the recipe registered for its name, and the Quint lane
//! makes the bytes again, the picks among them.
//!
//! Every other variable of the model is compared nowhere, its membership, `payload`, pass and ghosts among them. A
//! part's sequence number has no counterpart in the model.
//!
//! # What is not reached
//!
//! No trace is driven to its last state. No driven step appends while a block is pending, completes a block behind a
//! `land`, replaces with a record that fits one block, or is refused at a `replace`, at the capacity or past both
//! bounds. No take meets a refused share. No block takes an LSN above 2, so none wraps the region. No step drives
//! `certify`, `extend`, `publish`, `startPass`, `publishPass`, `corrupt`, `lose`, `recover`, `fallBack` or an action
//! of the planned exit.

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
struct Run {
    name: &'static str,
    json: &'static str,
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

static RUNS: [Run; 30] = runs![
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
    "damagedTombReused": 2 of 20, "publish";
    "splitTombFirstDamaged": 7 of 13, "certify";
    "splitTombLastDamaged": 7 of 13, "certify";
    "removedAgain": 6 of 15, "certify";
    "coldFallback": 6 of 11, "certify";
    "coldFallbackRemovedKey": 3 of 15, "publish";
    "coldThenWarm": 6 of 17, "certify";
    "coldAgain": 6 of 16, "certify";
    "fallBackUnnames": 6 of 10, "certify";
    "handoffCutExact": 5 of 15, "stopFills";
    "handoffCutDamageReported": 5 of 16, "stopFills";
    "handoffLostDuringDrain": 3 of 9, "stopFills";
    "handoffResumeAdmitsFill": 0 of 3, "stopFills";
];
/// The steps the replay drives, by the action they take. Later steps of these actions stand behind a trace's stop.
const TAKEN: [(&str, usize); 6] = [
    ("complete", 41),
    ("evict", 4),
    ("fill", 39),
    ("land", 1),
    ("replace", 2),
    ("seal", 43),
];
const MODEL: &[u8] = include_bytes!("../../../../quint/suffix.qnt");
/// The model's `J`.
const BLOCKS: u64 = 4;
/// The model's `RESERVE`, the first tenure's reserved end.
const RESERVE: u64 = 3;
/// The byte the image is made of ahead of every write.
const UNWRITTEN: u8 = 0xEE;
/// The extents of a split record's entry: with either body, more than one block's part holds and less than two.
const SPLIT_EXTENTS: u64 = 600;
/// The bytes of a block's payload ahead of its first part's header: the block's first sequence number and its count of
/// parts.
const FIRST_HEADER: usize = 10;
/// The body bytes of the first part of a record that spans blocks.
const FIRST_PART: usize = room() - FIRST_HEADER - PART_HEADER;

/// How the replay drives the log: as the table of the module doc says, or with the one departure a control makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// A `complete` step lands its block and makes no call of `written`.
    WrittenDropped,
    /// A `fill` hands the log its entry under another version than the one the replay holds.
    AnotherVersion,
    /// An entry stands for its model id over the unit behind the model's.
    AnotherUnit,
    /// A `replace` stands for the INSERT of its new entry alone.
    InsertForReplace,
    /// The second block of a split record lands under the sequence number behind its record's.
    AnotherSequence,
    /// A `land` hands its block back through `failed` behind the copy.
    LandFailed,
    /// The log is closed ahead of an append that the model refuses.
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Ins,
    Rem,
    Rep,
}

/// The model's `Mutation`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Mutation {
    kind: Kind,
    key: u8,
    unit: u64,
    id: u64,
    old: u64,
    old_unit: u64,
    split: bool,
}

/// The model's `Block`, whose LSN is -1 where no block landed.
#[derive(Debug, Clone, serde::Deserialize)]
struct Block {
    lsn: i64,
    session: u64,
    recs: Vec<Mutation>,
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

impl State {
    /// State `i` of `trace`, or the variable that is missing or outside its type.
    fn read(trace: &Value, i: usize) -> Result<Self, String> {
        let state = trace["states"][i].as_object().ok_or("model state")?;
        let own = |(name, value): (&String, &Value)| {
            let name = name.strip_prefix("suffixCase::suffix::")?;
            Some((name.to_owned(), value.clone()))
        };
        let variables: serde_json::Map<_, _> = state.iter().filter_map(own).collect();
        serde_json::from_value(variables.into()).map_err(|error| format!("model state: {error}"))
    }

    /// Whether the model refused the append this state follows.
    fn refused(&self) -> bool {
        self.ev == "refusedRange"
    }

    /// The cause for which the log refuses, at this state, a record whose last block is `last`: the first bound that
    /// `last` reaches in the order `SuffixLog::record` documents.
    fn refusal(&self, last: u64) -> SuffixRefusal {
        let ends = [
            (self.start + BLOCKS, SuffixRefusal::Exhausted),
            (self.capacity, SuffixRefusal::Capacity),
            (self.reserved, SuffixRefusal::Reserved),
        ];
        let reached = ends.into_iter().find(|&(end, _)| last >= end);
        reached.map_or(SuffixRefusal::Uncertified, |(_, cause)| cause)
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
fn declared(trace: &Value, i: usize) -> Result<(&str, &str), String> {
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

/// The log at the model's start under the uncertified limit `uncertified`, its layout, and an unwritten image of that
/// layout's prefix.
fn opened(uncertified: u64) -> (SuffixLog, Layout, Vec<u8>) {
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
    (log, layout, image)
}

/// The log under replay and the image of its layout's prefix, whose last [`BLOCKS`] units are the delta region. Both
/// belong to the caller.
struct World<'a> {
    log: &'a mut SuffixLog,
    layout: Layout,
    image: &'a mut [u8],
}

impl World<'_> {
    /// The bytes of prefix unit `unit`.
    fn unit(&mut self, unit: u64) -> &mut [u8] {
        let start = unit as usize * IO_UNIT;
        &mut self.image[start..start + IO_UNIT]
    }
}

/// What the driver holds of a world it drives: the entries that stand for the model's ids, and what each step left
/// for the comparison.
struct Replay {
    driver: Driver,
    /// The entry each model id's fill or replacement appended. An id joins it with its append and leaves it where the
    /// log refuses that append.
    entries: BTreeMap<u64, CaptureEntry>,
    /// The record of the open block, from its append to the `seal`.
    open: Option<Mutation>,
    /// The record each sealed block carries a part of, by the block's LSN, with that part's index and the record's
    /// sequence number.
    sealed: BTreeMap<i64, (Mutation, u16, u64)>,
    /// The block that a `land` left as the log's outstanding write.
    landed: Option<i64>,
    /// The position of the newest removal of each model unit's entry.
    removals: BTreeMap<u64, u64>,
}

impl Replay {
    fn new(driver: Driver) -> Self {
        Self {
            driver,
            entries: BTreeMap::new(),
            open: None,
            sealed: BTreeMap::new(),
            landed: None,
            removals: BTreeMap::new(),
        }
    }

    /// The record that the model's mutation `m` stands for; `None` where `m` names an id no append gave an entry.
    fn record(&self, m: &Mutation) -> Option<Record> {
        let old = || self.entries.get(&m.old).map(identity_of);
        let new = || self.entries.get(&m.id).cloned();
        let cause = Cause::Evict;
        Some(match m.kind {
            Kind::Ins => Record::Insert(new()?),
            Kind::Rep if self.driver == Driver::InsertForReplace => Record::Insert(new()?),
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

    /// Whether `record` names what the model's mutation `m` names, read from the record's own fields: its kind, and the
    /// key, the model id and the first unit of the entry it brings and of the one it removes. A removal carries no
    /// unit, so the removed entry's is read from the entry its id appended.
    fn names(&self, record: &Record, m: &Mutation) -> bool {
        let first = |entry: &CaptureEntry| delta::span(entry.extents[0]).0;
        let model = |key: [u8; 32], allocation: u64| (key, (allocation >> 32) + 1);
        let brought = |entry: &CaptureEntry| {
            model(entry.key, entry.allocation) == ([m.key; 32], m.id) && first(entry) == m.unit
        };
        let removed = |identity: &delta::Identity| {
            model(identity.key, identity.allocation) == ([m.key; 32], m.old)
                && self.entries.get(&m.old).map(first) == Some(m.old_unit)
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
                let seq = world.log.next_seq() - 1;
                if m.split {
                    self.sealed.insert(head + 1, (m.clone(), 1, seq));
                }
                self.sealed.insert(head, (m, 0, seq));
                match world.log.seal_cut() == after.lsn_head {
                    true => Ok(()),
                    false => Err("cut".into()),
                }
            }
            Step::Land(lsn) => {
                self.landed = Some(lsn);
                self.land(world, lsn)?;
                if self.driver == Driver::LandFailed {
                    world.log.failed(lsn as u64);
                }
                Ok(())
            }
            Step::Complete(lsn) => {
                self.land(world, lsn)?;
                if self.driver != Driver::WrittenDropped {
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
            let unit = m.unit + u64::from(self.driver == Driver::AnotherUnit);
            let mut new = entry(m.id as usize - 1, 1, unit);
            (new.key, new.session) = ([m.key; 32], session_of(before.session));
            if m.split {
                let own = (1..SPLIT_EXTENTS).map(|at| ExtentLocator::new((m.id << 10) + at, 1));
                new.extents.extend(own.map(|extent| extent.unwrap().bits()));
            }
            self.entries.insert(m.id, new);
        }
        let mut record = self.record(&m).ok_or("append of no known entry")?;
        if self.driver == Driver::AnotherVersion
            && let Record::Insert(new) = &mut record
        {
            new.version += 1;
        }
        if self.driver == Driver::Closed && after.refused() {
            world.log.close();
        }
        let unchanged = format!("{:?}", world.log);
        let answer = world.log.append(0, &record);
        let last = before.lsn_head + u64::from(m.split);
        match answer {
            Ok(position) if !after.refused() && position >> LSN_SHIFT == last => {
                if m.kind != Kind::Ins {
                    self.removals.insert(m.old_unit, position);
                }
                self.open = Some(m);
                Ok(())
            }
            Err(cause) if after.refused() && cause == before.refusal(last) => {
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
        let second = self.sealed.get(&lsn).is_some_and(|sealed| sealed.1 == 1);
        if self.driver == Driver::AnotherSequence && second {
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
        }
        let unit = world.log.unit(taken).ok_or("the log maps no unit")?;
        world.unit(unit).copy_from_slice(&bytes[..]);
        Ok(())
    }

    /// Whether `bytes` read as the model's `block`: its LSN and session, and one part of the record sealed under that
    /// LSN, which the model's block names where the part is the record's first and leaves out where it is the second.
    fn reads(&self, block: &Block, bytes: &[u8]) -> bool {
        let Some((m, index, seq)) = self.sealed.get(&block.lsn) else {
            return false;
        };
        let named = match index {
            0 => block.recs == [m.clone()],
            _ => block.recs.is_empty(),
        };
        let Some(record) = self.record(m).filter(|_| named) else {
            return false;
        };
        let (kind, body) = record.body().unwrap();
        if !self.names(&record, m) || Record::decode(kind, &body) != Some(record) {
            return false;
        }
        let (count, body) = match (m.split, index) {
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
            Ok([(head, part)]) => {
                (head.kind, head.seq, head.index, head.count, *part)
                    == (kind, *seq, *index, count, body)
            }
            _ => false,
        }
    }

    /// Compares the block that `log` hands a write attempt with the model's lowest pending block, where `st` holds one,
    /// and hands it back.
    fn front(&self, log: &mut SuffixLog, st: &State) -> Result<(), String> {
        let Some(front) = st.pending.iter().min_by_key(|block| block.lsn) else {
            return Ok(());
        };
        let (lsn, bytes) = take(log).ok_or("front block")?;
        log.failed(lsn);
        match lsn as i64 == front.lsn && self.reads(front, &bytes[..]) {
            true => Ok(()),
            false => Err("front block".into()),
        }
    }

    /// Compares `world` with the model state `st` and names the first component that differs.
    fn agree(&self, world: &mut World<'_>, st: &State) -> Result<(), String> {
        let log = &mut *world.log;
        let recorded = log.recorded();
        // The block that a split record's append queued, which the model counts from the `seal` on.
        let queued = u64::from(self.open.as_ref().is_some_and(|open| open.split));
        for (component, actual, model) in [
            ("head", log.head(), st.lsn_head + queued),
            ("durable prefix", log.durable(), st.durable),
            ("session", recorded.session, session_of(st.session)),
            ("start", recorded.start, st.start),
            ("certified end", recorded.certified, st.certified),
            ("reserved end", recorded.end, st.reserved),
            ("capacity", log.capacity(), st.capacity),
            ("next id", self.entries.len() as u64 + 1, st.next_id),
        ] {
            if actual != model {
                return Err(component.into());
            }
        }
        let (blocks, open_bytes) = log.queued();
        let holds = open_bytes > 0;
        if holds == st.open.is_empty() || st.open != self.open.as_slice() {
            return Err("open record".into());
        }
        // `queued` counts the open block once it holds a record, which the model keeps apart from its pending ones.
        let landed = self.landed.is_some();
        let uncounted = usize::from(holds) + queued as usize + usize::from(landed);
        if blocks != st.pending.len() + uncounted {
            return Err("pending blocks".into());
        }
        if !landed {
            self.front(log, st)?;
        } else if take(log).is_some() {
            return Err("outstanding write".into());
        }
        let durable = log.durable();
        let first = world.layout.units - BLOCKS;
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
/// returns their actions, or the first disagreement with the index of its state. It first holds the trace to the steps
/// of `run`, every recorded action to the name its recipe entry calls, and the action behind the driven steps to the
/// stop of `run`.
fn replay(run: &Run, json: &str, driver: Driver) -> Result<Vec<String>, String> {
    let trace = parsed(json, "suffix", MODEL)?;
    let at = |i: usize| move |error: String| format!("state {i}: {error}");
    let uncertified = trace["#meta"]["suffix"]["uncertified"].as_u64();
    let uncertified = uncertified.filter(|&limit| limit > 0);
    let (mut log, layout, mut image) = opened(uncertified.ok_or("fixture uncertified limit")?);
    let mut world = World {
        log: &mut log,
        layout,
        image: &mut image,
    };
    if trace["states"].as_array().unwrap().len() != run.steps + 1 {
        return Err("fixture steps".into());
    }
    for i in 1..=run.steps {
        declared(&trace, i).map_err(at(i))?;
    }
    let behind = run.driven + 1;
    if trace["states"][behind]["mbt::actionTaken"] != run.stop {
        return Err(at(behind)("stop action".into()));
    }
    let mut replay = Replay::new(driver);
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
        let append = !matches!(step, Step::Seal | Step::Land(_) | Step::Complete(_));
        if after.ev != action && !(append && after.refused()) {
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

/// The first of `names` that an earlier one equals.
fn repeated(names: impl IntoIterator<Item = &'static str>) -> Option<&'static str> {
    let mut seen = BTreeSet::new();
    names.into_iter().find(|name| !seen.insert(*name))
}

/// Each committed trace agrees with the log and the region at its initial state and after each step the replay
/// drives, as [`TAKEN`] counts them, and the replay stops at the trace's first action of another kind. Two of the
/// appends are refused: the last one of `logFull` at the reserved end and that of `uncertifiedCap` at the uncertified
/// limit. No run stands twice in [`RUNS`]; `chainABC` in the place of `wrapRefused`, whose driven steps and stop are
/// the same, is found.
#[test]
fn committed_suffix_traces_replay() {
    let names = || RUNS.iter().map(|run| run.name);
    assert_eq!(repeated(names()), None);
    let twice = names().map(|name| match name {
        "wrapRefused" => "chainABC",
        _ => name,
    });
    assert_eq!(repeated(twice), Some("chainABC"));
    let mut counts = BTreeMap::new();
    for run in &RUNS {
        let taken = replay(run, run.json, Driver::Faithful)
            .unwrap_or_else(|error| panic!("{}: {error}", run.name));
        for action in taken {
            *counts.entry(action).or_insert(0) += 1;
        }
        let another = TAKEN.iter().all(|(action, _)| *action != run.stop);
        assert!(another, "{} stops at an action it drives", run.name);
    }
    let counts: Vec<(&str, usize)> = counts.iter().map(|(a, n)| (a.as_str(), *n)).collect();
    assert_eq!(counts, TAKEN);
}

fn run(name: &str) -> &'static Run {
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
/// first state that shows it: a completed block the log is never told of, an entry under another version or over
/// another unit, a REPLACE that stands as an INSERT, a second block under another sequence number, a landed block handed
/// back, and a log that refuses for another cause than the model's state gives. A log under an uncertified limit of four
/// blocks takes the REMOVE that the model refuses under its limit of two.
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
        ("tombLost", Driver::AnotherUnit, "state 2: front block"),
        (split, Driver::InsertForReplace, "state 5: front block"),
        (split, Driver::AnotherSequence, "state 7: region unit 2"),
        ("splitCut", Driver::LandFailed, "state 3: outstanding write"),
        ("logFull", Driver::Closed, "state 10: append Err(Closed)"),
    ] {
        let run = run(name);
        assert_eq!(replay(run, run.json, driver).unwrap_err(), error);
    }
    let wider = failure("uncertifiedCap", |trace| {
        trace["#meta"]["suffix"]["uncertified"] = 4.into();
    });
    assert_eq!(wider, "state 7: append Ok(2)");
}

/// Each edit to one compared variable of a recorded state, made alone, fails its trace at that state on the component
/// the row names. The last six stand where the comparison counts a block apart: behind a split record's append, behind
/// a `land` and at the block of a split record's second part.
#[test]
fn an_altered_suffix_trace_fails_at_the_state_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(&str, &str, Edit); 39] = [
        ("tombLost", "state 0: event", |trace| {
            *var(trace, 0, "ev") = "fill".into();
        }),
        ("tombLost", "state 1: event", |trace| {
            *var(trace, 1, "ev") = "evict".into();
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
            region(trace, 3, 0)["lsn"] = int(-1);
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
        ("sameLevelDamage", "state 5: held units", |trace| {
            *var(trace, 5, "held") = serde_json::json!({ "#set": [] });
        }),
        ("sameLevelDamage", "state 6: held units", |trace| {
            *var(trace, 6, "held") = serde_json::json!({ "#set": [int(1)] });
        }),
        ("splitCut", "state 1: head", |trace| {
            *var(trace, 1, "lsnHead") = int(1);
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

/// A trace of another model text, one whose step count is not its recipe's length or whose states are not one more,
/// one of another length than its run's whose record, recipe and states agree, one with no uncertified limit or a limit
/// of no block, and one that records another action than its recipe's, also behind the driven steps, are refused by
/// name. So are a driven entry whose arguments do not read, a `seal` with an argument among them, a driven step with no
/// pick, and an action behind the driven steps that is not the run's stop. A recipe entry that names its recorded
/// action with another unit reaches the log and fails at the open record.
#[test]
fn a_suffix_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    type Edit = fn(&mut Value);
    let rows: [(&str, Edit); 14] = [
        ("fixture steps", |trace| {
            trace["states"].as_array_mut().unwrap().pop();
            let record = &mut trace["#meta"]["suffix"];
            record["recipe"].as_array_mut().unwrap().pop();
            record["steps"] = 7.into();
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

/// Quint makes each recipe's trace again; the committed fixture must equal it byte for byte, so the workspace replay
/// of the committed fixtures replays the model's traces. The run reports the steps the replay drives.
#[test]
#[ignore = "generated suffix traces; the quint lane runs it with Quint on PATH"]
fn generated_suffix_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    assert_eq!(repeated(RUNS.iter().map(|run| run.name)), None);
    let traces = ReplayScratch::tool("suffix", "suffix_fixtures", &[]);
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
