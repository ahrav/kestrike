//! Replays the suffix model's committed traces against a live [`SuffixLog`], the delta region its blocks land in, and
//! the store's record of its suffix and checkpoint.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `fill(k, u, split)` | `SuffixLog::frame` and `record` with the INSERT of a new entry; once taken, `Capture::joined` |
//! | `evict(r)` | the same with the REMOVE of `r`'s identity; once taken, `Capture::removed` with `r`'s entry, then `left` |
//! | `replace(r, u, split)` | the same with the REPLACE of `r`'s identity by a new entry; once taken, `removed`, `left` and `joined` |
//! | `seal` | `seal_cut` |
//! | `land(b)` | `take_within`, and the block copied to the unit the log maps it to |
//! | `complete(b)` | the same, then `written` |
//! | `certify` | `checkpoint::certify` at the log's durable prefix, then `SuffixLog::certified` |
//! | `extend` | `checkpoint::reserve_unbound` for one more block, then `SuffixLog::extend` |
//! | `startPass` | `Capture::start`, which seals the cut |
//! | `publishPass` | `Capture::batch`, `advance`, `take_saved` and `intact`; the entries staged, landed and read back; `checkpoint::publish`; then `SuffixLog::covered` at the settled floor |
//! | `publish` | the calls of `startPass`, then those of `publishPass` |
//!
//! `checkpoint::suffix_step`, the owner's store step, is not the call at an `extend`: where a certification and an
//! extension are both due, one call of it tries one record write that raises both ends and, where that write is refused
//! with no store error, goes on to certify and, on success, to reserve by separate calls, which the model takes as two
//! steps. It would also refuse every bounds over the model's four blocks, which lie below the six of
//! `SuffixBounds::least_region`. `reserve_unbound` is the test build's way to the store's reservation with its own
//! checks; no storage stands ahead of it, so `Storage::admits_layout` is not asked.
//!
//! No storage stands behind the pass either. The driver holds the members, tells the capture of each change as recorded,
//! and picks the members of the cut by the step that `batch` gives, so the owner's walk, its filter, its budget and its
//! schedule are not shown.
//!
//! The log opens where the model starts: session 2 of the model from LSN 0 to the reserved end 3, which it excludes,
//! certified to 0, with a capacity of 4 blocks, over a layout whose delta region holds 4 blocks behind three
//! checkpoint slots. The store double's record holds that suffix as its one ancestry suffix and names an empty checkpoint
//! in slot 0 at cut 0. The region is the last four units of an image of that layout's prefix, and every block and
//! checkpoint unit is packed and read under `BlockWrite::Atomic`. A trace records the model's uncertified limit, and the
//! log runs under it. The model has no queue bound, no flush interval, no stall bound and no recovery I/O share, so the
//! log's stand out of reach: each block is taken through the test's `SuffixLog::take`, which calls `take_within` at tick
//! 0 under a new share that holds the block. The model has no bound of a pass or of a reader either: a pass walks
//! [`SLOTS`] slots, admits as many members and saves as many entries and extent words, the slot reader takes the limits
//! of [`load_limits`] at that count, and no driven step reaches one.
//!
//! The driver borrows the capture that holds the log, the image, the store's client and the tenure's possibly named set,
//! and it calls the log directly, below the owner's admission. A model entry stands for a checkpoint entry whose key is
//! the model key's, whose identity names the model id, and whose first extent is the model unit. Each id takes a slot of
//! its own, since the model has no slots, and is the insertion step that the capture reads for its member. A `split`
//! record's entry names 600 extents, the others in a range that no other entry names, which makes its record span two
//! blocks from an empty one. The owner's publication path would refuse that entry over this layout, whose entry cap is
//! 41 rows, and the log's append does not read the cap. No driven checkpoint holds such an entry.
//!
//! # What is compared
//!
//! - The answer to an append: the block of the position a taken record gets, and for a refused one that the log is
//!   unchanged, that the record names what the model's does, and that the cause is the first bound it reaches by the
//!   model's state and the recorded limit, in the order the log tests them: a span that never fits, the tenure's bound,
//!   the capacity, the reserved end and the uncertified limit.
//! - The head, the durable prefix, the capacity, and the recorded suffix: its session, start, certified end and
//!   reserved end. No driven step moves the capacity, the session or the start, so each stands at its opening value.
//! - Whether the open block holds a record. The model's open record is the one the driver appended, and the log's
//!   bytes of it are read from the `seal` on.
//! - The count of pending blocks, and the front one's LSN, session and record, read as the unit a write attempt
//!   carries and handed back through `failed`, behind which the log prints as before but for the digits of the sent
//!   count where no write is outstanding. A pending block behind the front is held to the part the driver sealed
//!   under its LSN; its bytes are read once it is the front or lands. Where the model has none pending, the log hands
//!   out a block only behind a split record's append. The replay keeps that block, and the unit the log hands out for
//!   its LSN behind the `seal` must hold the same bytes.
//! - Each unit of the region: the block that `delta::open` reads there, by its LSN, session, command and record, or the
//!   bytes the image was made with where the model holds its empty block. No run here holds a damaged block at a
//!   compared state, and a flag set on a landed one fails its unit.
//! - The payload units held for a removal: those whose newest removal's position `reusable` refuses against the
//!   durable prefix, with no right outstanding and admission open. The driver pairs the unit with the position its
//!   append returned; no slot is retired, so no slot's stored position is read. A replay over a storage also enters a
//!   removal that no record names, whose unit is held until that replay takes it out.
//! - The store's record, read back from the double: its cut; whether it names a checkpoint; its last ancestry suffix,
//!   which is the tenure's own, and those ahead of it, which are the model's chain.
//! - The slot that record names, against the tenure's possibly named set, which holds it alone. Both are values of the
//!   code: the model has no slots, so no value of the trace stands behind this comparison.
//! - The floor that a publish hands the log's `covered`, as `settled_floor` reads it from the record that publish
//!   committed: the model's cut, from that publish on. The model raises its capacity from the cut and the tenure's
//!   start, and `covered` from that floor and the start. The start is 0 here, so no driven publish moves the capacity,
//!   and this comparison alone reads the floor.
//! - The entries of the named checkpoint, the empty one of the start among them, as the slot reader loads them from the
//!   image with no suffix behind them and none withheld: they are the driver's entries of the model's `base`, each member
//!   of which is the mutation that brought its id.
//! - The phase: the model's is `serving` at every driven state, and the log's admission is open there.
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
//! block.
//!
//! Behind the last state the replay drives, once that state is compared, the replay reads what it leaves unread in the
//! log: the landed write is acknowledged, each block still pending is read as the front one and acknowledged, and a
//! record still open is sealed and read. None of these calls is a step of the model. No run leaves a split record open
//! at its last driven state, so the seal of such a record behind that state and the read of its second block are shown
//! by one control alone, at state 1 of `splitCut`. No run leaves a pending block and an open record there together, so
//! no run and no control shows that the pending blocks are read ahead of that seal.
//!
//! A trace is held to its own recipe by the names of the recorded actions, and a driven step takes its picks as Quint
//! recorded them. The tools crate holds each committed file to the recipe and the limit registered for its name, and
//! the Quint lane makes the bytes again, the picks among them.
//!
//! Every other variable of the model is compared nowhere, its membership, `payload`, the cut and the snapshot of a pass
//! in flight, and its ghosts among them. A part's sequence number has no counterpart in the model.
//!
//! # What is not reached
//!
//! The driven steps certify from 0 to 2 or 3, extend the reserved end from 3 to 4, and publish at cut 1 or 2, once in a
//! trace. So the model's chain is empty at every compared state and its record names a checkpoint at each, no publish
//! reaches the tenure's reserved end and drops its suffix, none raises the capacity, and none finds an earlier
//! checkpoint with an entry. Each driven publish is the first store write of its trace, so none carries a raised end and
//! none settles the set over an earlier write. No member that joined behind a pass's start leaves while that pass is in
//! flight, so the pass is shown to save the entry of a snapshot member that leaves and never shown to save no other.
//! Each `certify` and `extend` finds no block pending, so nothing here tells
//! the durable prefix from the head there. Every store write is acknowledged. No store step is taken while the open
//! block holds a record. No driven step completes a block behind a
//! `land`, replaces with a record that fits one block, or is refused at a `replace`, as a span that never fits, at the
//! capacity or past both bounds. None writes a split record's first block ahead of the `seal`, though the log hands it
//! out from the append on. No take meets a refused share or a charge kept past a failed write, since each take's share
//! is new. No driven block takes an LSN above 3, so none wraps the region. No step drives `corrupt`, `lose`, `recover`,
//! `fallBack` or an action of the planned exit.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;

use super::IO_UNIT;
use super::capture_replay_tests::{int, parsed};
use super::checkpoint::tests::{
    SESSION, entry, layout, load_limits, prefix, read, tenure, tenure_of, whole_entries,
};
use super::checkpoint::{
    CaptureEpoch, Checkpoint, PossiblyNamed, StagedCheckpoint, certify, encode, publish,
    reserve_unbound, settled_floor,
};
use super::device::BlockWrite;
use super::extent::ExtentLocator;
use super::keyops_replay_tests::altered;
use super::ledger::EngineBudget;
use super::record::Crc32c;
use super::recovery::checkpoint_tests::canonical;
use super::recovery::delta::{self, BlockHole, Cause, PART_HEADER, Record, identity_of, room};
use super::recovery::suffix::{SuffixLimits, SuffixLog, SuffixRefusal};
use super::recovery::suffix_tests::take;
use super::recovery::{
    Capture, CaptureEntry, CaptureError, CutIntact, LSN_SHIFT, LoadLimits, NO_RECORD, SideCap,
    reusable,
};
use super::store::Client;
use super::store::sim::{MemLog, Shared};
use super::store_tests::shard;
use crate::failover::records::{Layout, NamedCheckpoint, ShardRecord, Suffix};
use crate::failover::retire::Target;

#[path = "suffix_manifest_replay_tests.rs"]
mod manifest;
pub(super) use manifest::{DESTINATIONS, activated, loaded};

/// One run of the model, its committed trace and how far the replay drives it.
pub(super) struct Run {
    pub(super) name: &'static str,
    pub(super) json: &'static str,
    /// The steps the trace records.
    steps: usize,
    /// The leading steps the replay drives.
    driven: usize,
    /// The action behind them; [`END`] where it drives every step. The replay does not drive that step: it has no call
    /// for the action, or the action is a `land` of a block behind the front pending one.
    stop: &'static str,
}

/// The stop of a run that the replay drives to its last state.
const END: &str = "the last state";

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

static RUNS: [Run; 38] = runs![
    "tombLost": 6 of 8, "lose";
    "replaceOther": 7 of 9, "lose";
    "replaceWhole": 8 of 10, "lose";
    "removeLostInsertRetained": 11 of 14, "corrupt";
    "splitCut": 3 of 5, "lose";
    "midRegion": 10 of 12, "lose";
    "logFull": 12 of 12, END;
    "chainABC": 3 of 9, "lose";
    "ringReuse": 4 of 14, "lose";
    "wrapRefused": 3 of 9, "lose";
    "sameLevelDamage": 10 of 13, "corrupt";
    "frontierBehindHole": 8 of 11, "land";
    "crossLevelDamage": 8 of 16, "lose";
    "exhaustedSuccessor": 13 of 19, "lose";
    "staleUnit": 6 of 13, "lose";
    "publishAfterRecordedRemoval": 11 of 13, "lose";
    "uncertifiedCap": 9 of 9, END;
    "damagedTombReused": 5 of 22, "lose";
    "splitTombFirstDamaged": 10 of 13, "corrupt";
    "splitTombLastDamaged": 10 of 13, "corrupt";
    "removedAgain": 5 of 14, "lose";
    "coldFallback": 7 of 11, "corrupt";
    "coldFallbackRemovedKey": 11 of 15, "corrupt";
    "coldThenWarm": 7 of 17, "corrupt";
    "coldAgain": 7 of 16, "corrupt";
    "fallBackUnnames": 7 of 10, "corrupt";
    "stopBetweenWrites": 5 of 11, "lose";
    "splitAtClosedEnd": 3 of 10, "lose";
    "damageBelowClosedEnd": 3 of 8, "lose";
    "landBeforeRaise": 5 of 12, "lose";
    "wholeBehindDamage": 6 of 9, "corrupt";
    "damagedTail": 6 of 9, "corrupt";
    "refillTombLanded": 8 of 10, "lose";
    "refillNeitherLanded": 7 of 9, "lose";
    "handoffCutExact": 5 of 15, "stopFills";
    "handoffCutDamageReported": 5 of 16, "stopFills";
    "handoffLostDuringDrain": 3 of 9, "stopFills";
    "handoffResumeAdmitsFill": 0 of 3, "stopFills";
];
/// The steps the replay drives, by the action they take. Later steps of these actions stand behind a trace's stop.
const TAKEN: [(&str, usize); 11] = [
    ("certify", 11),
    ("complete", 64),
    ("evict", 19),
    ("extend", 4),
    ("fill", 61),
    ("land", 4),
    ("publish", 10),
    ("publishPass", 1),
    ("replace", 4),
    ("seal", 78),
    ("startPass", 1),
];
/// The model's `J`.
const BLOCKS: u64 = 4;
/// The model's `RESERVE`, the first tenure's reserved end.
const RESERVE: u64 = 3;
/// The byte that [`prefix`] makes the image of ahead of every write.
const UNWRITTEN: u8 = 0xEE;
/// The slots a capture pass walks, its entry limit and each bound of its side list. The driven steps bring the ids 1 to
/// 3, so the fourth slot stays empty.
const SLOTS: usize = 4;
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
    /// The append at this head hands the log its record under another version than the one the replay holds, which keeps
    /// the record's length and its number.
    AnotherVersion(u64),
    /// The append hands the log its record with the last extent of its new entry on another unit than the one the replay
    /// holds, which keeps the record's length and its number.
    AnotherLastExtent,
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
    /// An `extend` makes no call.
    ExtendDropped,
    /// A `certify` writes the store's record and never tells the log.
    CertifiedDropped,
    /// A `certify` or an `extend` tells the log alone and writes no record.
    RecordDropped,
    /// A `publishPass` ends the pass in flight and publishes one that starts at the head.
    PassAtPublish,
    /// The pass in flight is not handed the entry that a removal takes.
    RemovalUnsaved,
    /// The log is closed behind a `publish`.
    ClosedAtPublish,
    /// An own write that names another slot stands submitted behind a `publish`.
    WriteUnsettled,
    /// The tenure's set is made anew behind a `publish`, over another slot than the record names.
    AnotherSlot,
    /// The tenure's set is made anew ahead of a stage, over no slot.
    SetForgotten,
    /// A stage names another capture than its pass.
    AnotherCapture,
    /// A stage holds one entry more, of a session that the slot reader does not admit.
    EntryWithheld,
    /// A `publish` hands the log a floor one block past the one its record settles.
    FloorAhead,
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

impl Mutation {
    /// The INSERT of `id` for `key` on `unit`, in one block.
    pub(super) fn insert(key: u8, unit: u64, id: u64) -> Self {
        Self {
            kind: Kind::Ins,
            key,
            unit,
            id,
            old: 0,
            old_unit: 0,
            split: false,
        }
    }

    /// The REMOVE of `old`, which `key` holds on `unit`, in one block.
    pub(super) fn removal(key: u8, unit: u64, old: u64) -> Self {
        Self {
            kind: Kind::Rem,
            key,
            unit,
            id: 0,
            old,
            old_unit: unit,
            split: false,
        }
    }
}

/// The model's `Suffix`: an earlier tenure's as the record keeps it.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
struct Earlier {
    session: u64,
    start: u64,
    certified: u64,
    end: u64,
}

/// The model's `Block`, whose LSN is -1 where no block landed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(super) struct Block {
    pub(super) lsn: i64,
    pub(super) session: u64,
    recs: Vec<Mutation>,
    pub(super) damaged: bool,
    pub(super) command: i64,
}

/// The variables of a model state that the replay reads.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct State {
    session: u64,
    pub(super) next_id: u64,
    pub(super) lsn_head: u64,
    open: Vec<Mutation>,
    reserved: u64,
    capacity: u64,
    start: u64,
    region: BTreeMap<String, Block>,
    pending: Vec<Block>,
    pub(super) durable: u64,
    pub(super) certified: u64,
    chain: Vec<Earlier>,
    pub(super) cut: u64,
    pub(super) base: Vec<Mutation>,
    named: bool,
    pub(super) held: BTreeSet<u64>,
    pub(super) phase: String,
    pub(super) ev: String,
}

/// State `i` of `trace`, or the variable that is missing or outside its type.
pub(super) fn state<T: serde::de::DeserializeOwned>(trace: &Value, i: usize) -> Result<T, String> {
    state_under(trace, i, "suffixCase::suffix::")
}

/// [`state`] of a trace that holds the model's variables under `prefix`.
pub(super) fn state_under<T: serde::de::DeserializeOwned>(
    trace: &Value,
    i: usize,
    prefix: &str,
) -> Result<T, String> {
    let state = trace["states"][i].as_object().ok_or("model state")?;
    let own = |(name, value): (&String, &Value)| {
        let name = name.strip_prefix(prefix)?;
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

    /// The suffixes that the stored record holds at this state: those of the model's chain, then the tenure's own.
    pub(super) fn suffixes(&self) -> (Vec<Suffix>, Suffix) {
        let recorded = |suffix: &Earlier| Suffix {
            session: session_of(suffix.session),
            start: suffix.start,
            certified: suffix.certified,
            end: suffix.end,
        };
        let own = Earlier {
            session: self.session,
            start: self.start,
            certified: self.certified,
            end: self.reserved,
        };
        (self.chain.iter().map(recorded).collect(), recorded(&own))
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
pub(super) enum Step {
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
    Certify,
    Extend,
    Publish,
    StartPass,
    PublishPass,
}

impl Step {
    /// Whether the step appends a record, which the model may refuse.
    fn appends(&self) -> bool {
        matches!(
            self,
            Self::Fill { .. } | Self::Evict(_) | Self::Replace { .. }
        )
    }

    /// The step of `action` with its arguments, a pick of the model's by its name in `picks`; `None` for an action
    /// the replay does not drive and for arguments that do not read.
    fn parse(action: &str, arguments: &str, picks: &Value) -> Option<Self> {
        let arguments: Vec<&str> = arguments.split(", ").collect();
        let pick = |name: &str| (picks[name]["tag"] == "Some").then(|| &picks[name]["value"]);
        let member = || Mutation::deserialize(pick("r")?).ok();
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
            ("certify", [""]) => Self::Certify,
            ("extend", [""]) => Self::Extend,
            ("publish", [""]) => Self::Publish,
            ("startPass", [""]) => Self::StartPass,
            ("publishPass", [""]) => Self::PublishPass,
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

/// The session that model session `session` stands for: the first tenure's is [`SESSION`]. One past the range of the
/// sessions stands for the last of them, which no record holds.
fn session_of(session: u64) -> u64 {
    (SESSION - 2).saturating_add(session)
}

/// Opens `bytes` with [`delta::open`] as a block of the LSN and session of the model's `block`.
fn open_as<'a>(block: &Block, bytes: &'a mut [u8]) -> Result<delta::Decoded<'a>, BlockHole> {
    let expected = delta::Block {
        shard: shard(),
        session: session_of(block.session),
        lsn: block.lsn as u64,
    };
    let (crc, atomic) = (Crc32c::detect(), BlockWrite::Atomic);
    delta::open(crc, atomic, expected, expected.session, bytes, Vec::new())
}

pub(super) fn replay_layout() -> Layout {
    let slots = layout(2);
    Layout {
        units: slots.units + BLOCKS,
        ..slots
    }
}

pub(super) fn replay_limits(uncertified: u64) -> SuffixLimits {
    SuffixLimits {
        flush_ns: u32::MAX - 1,
        queue_blocks: usize::MAX,
        oldest_ns: u64::MAX,
        uncertified,
        rest_ns: 50_000_000,
    }
}

/// The parts of the world at the model's start, which the driver's caller owns.
struct Start {
    capture: Capture,
    image: Vec<u8>,
    client: Client<Shared, MemLog>,
    possible: PossiblyNamed,
    own: Target,
}

impl Start {
    fn world(&mut self) -> World<'_> {
        World {
            capture: &mut self.capture,
            image: &mut self.image,
            client: &mut self.client,
            possible: &mut self.possible,
            own: self.own,
        }
    }
}

pub(super) fn empty_image(layout: &Layout, named: NamedCheckpoint) -> Vec<u8> {
    let empty = Checkpoint {
        shard: shard(),
        session: named.session,
        capture: named.capture,
    };
    let units = encode(Crc32c::detect(), empty, &[], layout.slot_units).unwrap();
    prefix(layout, named.slot, &units)
}

/// The model's start: a store whose record names an empty checkpoint at cut 0 and holds the tenure's own suffix, the
/// log opened at that suffix under the uncertified limit `uncertified`, and an image of the layout's prefix that holds
/// the empty checkpoint alone.
fn opened(uncertified: u64) -> Start {
    let layout = replay_layout();
    let limits = replay_limits(uncertified);
    let suffix = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: RESERVE,
    };
    let (_, mut client, own) = tenure(1, &[suffix]);
    let named = read(&mut client).value().checkpoint;
    let named = named.expect("the seeded record names a checkpoint");
    let possible = PossiblyNamed::new((shard(), SESSION), layout, Some(named));
    let mut capture = Capture::default();
    let log = &mut capture.suffix;
    let opened = log.open((Crc32c::detect(), shard()), (limits, &layout), suffix, 0);
    assert!(opened, "the log opens at the model's start");
    Start {
        capture,
        image: empty_image(&layout, named),
        client,
        possible,
        own,
    }
}

/// What the driver drives, all of it the caller's: the capture whose log is under replay, the image of the prefix of
/// the layout that log opened over, whose last [`BLOCKS`] units are the delta region, and the store's client with the
/// tenure's possibly named set over that layout and the tenure's target.
pub(super) struct World<'a> {
    pub(super) capture: &'a mut Capture,
    pub(super) image: &'a mut [u8],
    pub(super) client: &'a mut Client<Shared, MemLog>,
    pub(super) possible: &'a mut PossiblyNamed,
    pub(super) own: Target,
}

impl World<'_> {
    pub(super) fn log(&mut self) -> &mut SuffixLog {
        &mut self.capture.suffix
    }

    /// The units of the prefix.
    fn units(&self) -> u64 {
        (self.image.len() / IO_UNIT) as u64
    }

    /// The bytes of prefix unit `unit`.
    fn unit(&mut self, unit: u64) -> &mut [u8] {
        let start = unit as usize * IO_UNIT;
        &mut self.image[start..start + IO_UNIT]
    }

    /// Makes the tenure's possibly named set anew over the slot of `named`, as a control asks.
    fn set_over(&mut self, named: Option<NamedCheckpoint>) {
        let (tenure, layout) = (tenure_of(self.possible), *self.possible.layout());
        *self.possible = PossiblyNamed::new(tenure, layout, named);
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
pub(super) struct Replay {
    driver: Driver,
    /// The uncertified limit the log runs under.
    uncertified: u64,
    /// The limits that a load of the named checkpoint is held to.
    limits: LoadLimits,
    /// The extents that stand for each model unit where a storage makes the entries; `None` where the driver makes them.
    units: Option<BTreeMap<u64, Vec<u64>>>,
    /// The entry each model id's fill or replacement appended. An id joins it with its append and leaves it where the
    /// log refuses that append for the model's cause.
    entries: BTreeMap<u64, CaptureEntry>,
    /// The mutation that brought each model id, from the append the log took.
    brought: BTreeMap<u64, Mutation>,
    /// The counter of the capture pass in flight, as its start returned it.
    pub(super) counter: Option<u32>,
    /// The floor that the last publish handed the log.
    pub(super) floor: Option<u64>,
    /// The prefix model's driver makes each Publish and compares the tenure's set, which can hold a second slot.
    pub(super) shared: bool,
    /// The appends the log took, whose records it numbers from 0.
    appended: u64,
    /// The ids live at this state, which are the capture's members. The driver takes an id as its member's insertion
    /// step and the id less one as its slot, since each taken insertion brings the next id.
    members: BTreeSet<u64>,
    /// The record of the open block, from its append to the `seal`.
    open: Option<Mutation>,
    /// The part each sealed block carries, by the block's LSN.
    sealed: BTreeMap<i64, Part>,
    /// The block that a `land` left as the log's outstanding write.
    pub(super) landed: Option<i64>,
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
            limits: load_limits(SLOTS),
            units: None,
            entries: BTreeMap::new(),
            brought: BTreeMap::new(),
            counter: None,
            floor: None,
            shared: false,
            appended: 0,
            members: BTreeSet::new(),
            open: None,
            sealed: BTreeMap::new(),
            landed: None,
            early: None,
            removals: BTreeMap::new(),
        }
    }

    /// The driver of a world whose entries a storage makes, each of which [`name`](Self::name) gives the driver. `limits`
    /// are the storage's own for a load.
    pub(super) fn over(uncertified: u64, limits: LoadLimits) -> Self {
        Self {
            limits,
            units: Some(BTreeMap::new()),
            ..Self::new(Driver::Faithful, uncertified)
        }
    }

    /// Takes `entry`, which a storage made, for model id `id` on model unit `unit`, ahead of the id's INSERT.
    pub(super) fn name(&mut self, (id, unit): (u64, u64), entry: CaptureEntry) {
        let units = self.units.get_or_insert_default();
        units.insert(unit, entry.extents.clone());
        self.entries.insert(id, entry);
    }

    /// The entries that stand for the model's `members`, each of which must be the mutation that brought its id.
    pub(super) fn standing(&self, members: &[Mutation]) -> Option<Vec<CaptureEntry>> {
        let entry = |m: &Mutation| {
            let brought = self.brought.get(&m.id) == Some(m);
            brought.then(|| self.entries[&m.id].clone())
        };
        members.iter().map(entry).collect()
    }

    /// The entry that the driver holds for model id `id`.
    pub(super) fn entry(&self, id: u64) -> Option<&CaptureEntry> {
        self.entries.get(&id)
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
    /// it must name the entry that its id appended, and that entry the key, the id and the unit. Where a storage makes
    /// the entries, the one it made for the id stands for the id, and the extents of the unit for the unit.
    fn names(&self, record: &Record, m: &Mutation) -> bool {
        let stands = |entry: &CaptureEntry, id: u64, unit: u64| {
            if let Some(units) = &self.units {
                let own = self.entries.get(&id) == Some(entry);
                return own
                    && entry.key == crate::storage::publish_tests::key(m.key)
                    && units.get(&unit) == Some(&entry.extents);
            }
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
    pub(super) fn act(
        &mut self,
        world: &mut World<'_>,
        step: Step,
        (before, after): (&State, &State),
    ) -> Result<(), String> {
        match step {
            Step::Fill { key, unit, split } => {
                let fill = Mutation {
                    split,
                    ..Mutation::insert(key, unit, before.next_id)
                };
                self.append(world, fill, (before, after))
            }
            Step::Evict(member) => {
                let removal = Mutation::removal(member.key, member.unit, member.id);
                self.append(world, removal, (before, after))
            }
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
                    ..Mutation::removal(member.key, member.unit, member.id)
                };
                self.append(world, replacement, (before, after))
            }
            Step::Seal => {
                let m = self.open.take().ok_or("seal of an empty block")?;
                let head = before.lsn_head as i64;
                if world.log().next_seq() != self.appended {
                    return Err("record sequence".into());
                }
                let seq = self.appended - 1;
                let part = |record: Mutation, index| Part { record, index, seq };
                if m.split {
                    self.sealed.insert(head + 1, part(m.clone(), 1));
                }
                self.sealed.insert(head, part(m, 0));
                match world.log().seal_cut() == after.lsn_head {
                    true => Ok(()),
                    false => Err("cut".into()),
                }
            }
            Step::Land(lsn) => {
                self.landed = Some(lsn);
                self.land(world, lsn)?;
                if matches!(self.driver, Driver::LandFailed) {
                    world.log().failed(lsn as u64);
                }
                Ok(())
            }
            Step::Complete(lsn) => {
                self.land(world, lsn)?;
                if !matches!(self.driver, Driver::WrittenDropped) {
                    world.log().written(lsn as u64);
                }
                Ok(())
            }
            Step::Certify => {
                let durable = world.log().durable();
                if !matches!(self.driver, Driver::RecordDropped) {
                    let record = read(world.client);
                    let tenure = (&record, world.own);
                    certify(world.client, world.possible, tenure, durable)
                        .map_err(|refused| format!("certify {refused:?}"))?;
                }
                if !matches!(self.driver, Driver::CertifiedDropped) {
                    world.log().certified(durable);
                }
                Ok(())
            }
            Step::Extend => {
                if matches!(self.driver, Driver::ExtendDropped) {
                    return Ok(());
                }
                let recorded = world.log().recorded();
                let end = recorded.end + 1;
                if !matches!(self.driver, Driver::RecordDropped) {
                    let record = read(world.client);
                    let tenure = (&record, world.own);
                    let extended = Suffix { end, ..recorded };
                    reserve_unbound(world.client, world.possible, tenure, extended)
                        .map_err(|refused| format!("extend {refused:?}"))?;
                }
                world.log().extend(end);
                Ok(())
            }
            Step::Publish => {
                self.start(world)?;
                self.publish(world)?;
                match self.driver {
                    Driver::ClosedAtPublish => world.log().close(),
                    Driver::WriteUnsettled => drop(world.possible.submit(Some(0))),
                    Driver::AnotherSlot => {
                        let named = read(world.client).value().checkpoint;
                        world.set_over(named.map(|named| NamedCheckpoint { slot: 0, ..named }));
                    }
                    _ => {}
                }
                Ok(())
            }
            Step::StartPass => self.start(world),
            Step::PublishPass => {
                if matches!(self.driver, Driver::PassAtPublish) {
                    world.capture.finish();
                    self.start(world)?;
                }
                self.publish(world)
            }
        }
    }

    /// Starts a capture pass over the members, which seals the log's cut at the head.
    fn start(&mut self, world: &mut World<'_>) -> Result<(), String> {
        let snapshot = (self.entries.len() as u64, CaptureEpoch::default());
        let free = world.possible.free_slot().is_some();
        let cap = SideCap {
            entries: SLOTS,
            words: SLOTS,
        };
        let members = self.members.len();
        let started = (world.capture).start(snapshot, SLOTS, members, SLOTS, free, cap);
        self.counter = Some(started.map_err(|refused| format!("start {refused:?}"))?);
        Ok(())
    }

    /// The proof of the pass in flight and the entries of its cut: the members up to the step the pass started at, one
    /// slot each, then what the pass saved of the members removed since. The pass gives the step, the slots and the
    /// side list; the driver looks the members up and applies the step to them, as the owner's walk,
    /// `Storage::capture_visit_marked`, does over a storage's tables. The pass ends. The proofs that the capture's own
    /// tests make are of a capture of theirs, with no member.
    fn walked(
        &self,
        world: &mut World<'_>,
    ) -> Result<(CutIntact, Vec<CaptureEntry>), CaptureError> {
        let tenure = tenure_of(world.possible);
        let capture = &mut *world.capture;
        let (started, slots) = capture.batch(SLOTS)?;
        let end = slots.end;
        let ids = slots.map(|slot| slot as u64 + 1);
        let cut = ids.filter(|id| *id <= started && self.members.contains(id));
        let mut entries: Vec<_> = cut.map(|id| self.entries[&id].clone()).collect();
        capture.advance(end)?;
        entries.extend(capture.take_saved()?);
        let proof = capture.intact(tenure, CaptureEpoch::default())?;
        capture.finish();
        Ok((proof, entries))
    }

    /// Publishes the pass in flight, whose members the driver holds.
    fn publish(&mut self, world: &mut World<'_>) -> Result<(), String> {
        let walked = self.walked(world);
        let (proof, entries) = walked.map_err(|refused| format!("pass {refused:?}"))?;
        self.publish_cut(world, (proof, CaptureEpoch::default()), entries)
            .map(|_| ())
    }

    /// Publishes the cut of a finished pass, `entries` under `proof`, which it takes at the capture epoch `epoch`: stages
    /// the entries in a free slot under the counter the pass's start returned, lands and
    /// reads back every unit, names the checkpoint in the store's record and hands the log the floor that record
    /// settles. The record must name the stage that was written, and that name is returned. `published_over` of
    /// `checkpoint_tests.rs` stages, lands and publishes as well, but it lands in an image
    /// of its own, where the slot reader here loads the entries from the world's.
    pub(super) fn publish_cut(
        &mut self,
        world: &mut World<'_>,
        (proof, epoch): (CutIntact, CaptureEpoch),
        mut entries: Vec<CaptureEntry>,
    ) -> Result<NamedCheckpoint, String> {
        let mut capture = self.counter.take().ok_or("publish of no pass")?;
        match self.driver {
            Driver::SetForgotten => world.set_over(None),
            Driver::AnotherCapture => capture += 1,
            Driver::EntryWithheld => entries.push(CaptureEntry {
                session: session_of(4),
                ..entry(SLOTS - 1, 1, SLOTS as u64)
            }),
            _ => {}
        }
        let checkpoint = Checkpoint {
            shard: shard(),
            session: proof.tenure().1,
            capture,
        };
        let mut stage = StagedCheckpoint::new(
            (Crc32c::detect(), BlockWrite::Atomic),
            world.possible,
            (checkpoint, &entries),
            &EngineBudget::unlimited(),
        )
        .map_err(|refused| format!("stage {refused:?}"))?;
        let written = NamedCheckpoint {
            slot: stage.slot(),
            session: checkpoint.session,
            capture,
            units: stage.units().len() as u32,
        };
        for at in 0..stage.units().len() as u32 {
            let unit = world.possible.layout().prefix_unit(stage.slot(), at);
            let landed = world.unit(unit.ok_or("a stage past its slot")?);
            landed.copy_from_slice(&stage.units()[at as usize][..]);
            stage.wrote(at);
            stage.read_back((stage.slot(), at), (&*landed).try_into().unwrap());
        }
        let record = read(world.client);
        let known = record.value().checkpoint;
        let known = known.filter(|named| world.possible.contains(named.slot));
        let tenure = (world.own, known);
        let pass = (&proof, epoch);
        let committed = publish(
            world.client,
            world.possible,
            &record,
            tenure,
            pass,
            &mut stage,
        )
        .map_err(|refused| format!("publish {refused:?}"))?;
        if committed.value().checkpoint != Some(written) {
            return Err("the record names another checkpoint than the stage".into());
        }
        self.settled(world, committed.value())?;
        Ok(written)
    }

    /// Hands the log the floor that `committed` settles, the record that an acknowledged Publish left.
    pub(super) fn settled(
        &mut self,
        world: &mut World<'_>,
        committed: &ShardRecord,
    ) -> Result<(), String> {
        let floor = settled_floor(world.possible, committed).ok_or("unsettled floor")?;
        let floor = floor + u64::from(matches!(self.driver, Driver::FloorAhead));
        world.log().covered(floor);
        self.floor = Some(floor);
        Ok(())
    }

    /// Appends the record of `m` and compares the log's answer with the model's. Behind an append the log takes, the
    /// capture is told of the member removed, its entry first, and then of the one that joined, each as recorded. The
    /// driver makes the entry of an id that [`name`](Self::name) gave none.
    pub(super) fn append(
        &mut self,
        world: &mut World<'_>,
        m: Mutation,
        (before, after): (&State, &State),
    ) -> Result<(), String> {
        if m.kind != Kind::Rem && !self.entries.contains_key(&m.id) {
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
        if matches!(self.driver, Driver::AnotherVersion(head) if head == before.lsn_head) {
            match &mut record {
                Record::Insert(new) | Record::Replace { new, .. } => new.version += 1,
                Record::Remove { identity, .. } => identity.version += 1,
                Record::Move(moved) => moved.identity.version += 1,
                Record::Short { .. } => unreachable!("the owner writes no short removal"),
            }
        }
        if let (Driver::AnotherLastExtent, Record::Insert(new) | Record::Replace { new, .. }) =
            (self.driver, &mut record)
        {
            let past_its_range = ExtentLocator::new((m.id + 1) * SPLIT_UNITS, 1).unwrap();
            *new.extents.last_mut().unwrap() = past_its_range.bits();
        }
        if matches!(self.driver, Driver::Closed) && after.refused() {
            world.log().close();
        }
        let unchanged = format!("{:?}", world.log());
        let answer = world.log().append(0, &record);
        let span = u64::from(m.split);
        let last = before.lsn_head + span;
        match answer {
            Ok(position) if !after.refused() && position >> LSN_SHIFT == last => {
                if m.kind != Kind::Ins {
                    if self.members.contains(&m.old)
                        && !matches!(self.driver, Driver::RemovalUnsaved)
                    {
                        let removed = self.entries[&m.old].clone();
                        world.capture.removed(m.old, removed, None);
                    }
                    world.capture.left(m.old, true);
                }
                if m.kind != Kind::Rem {
                    world.capture.joined(true);
                }
                self.observe(m, Some(position));
                if matches!(self.driver, Driver::OpenDropped) {
                    world.log().close();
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
                match format!("{:?}", world.log()) == unchanged {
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

    /// Takes the record of `m`, which the log holds, into the driver's account and makes no call. `append` ends in it, and
    /// so does a change whose storage appended the record itself. `position` is the one that the payload unit of a removed
    /// entry waits for.
    ///
    /// # Panics
    ///
    /// Where a record that removes an entry comes with no position.
    pub(super) fn observe(&mut self, m: Mutation, position: Option<u64>) {
        if m.kind != Kind::Ins {
            let position = position.expect("the position of a removal");
            self.removals.insert(m.old_unit, position);
            self.members.remove(&m.old);
        }
        if m.kind != Kind::Rem {
            self.members.insert(m.id);
            self.brought.insert(m.id, m.clone());
        }
        self.appended += 1;
        self.open = Some(m);
    }

    /// Takes the entry of model id `id` out of the members, as the drain of a close does: no record names the removal, so
    /// the entry's unit `unit` is held until [`freed`](Self::freed) takes it out.
    pub(super) fn unrecorded(&mut self, id: u64, unit: u64) {
        self.removals.insert(unit, NO_RECORD);
        self.members.remove(&id);
    }

    /// Takes `unit` out of the held ones, once a closed admission let the storage return it at whatever position.
    pub(super) fn freed(&mut self, unit: u64) {
        self.removals.remove(&unit);
    }

    /// Lands the block the log hands its writer, which must be block `lsn`, on the unit the log maps it to.
    fn land(&self, world: &mut World<'_>, lsn: i64) -> Result<(), String> {
        let (taken, mut bytes) = take(world.log()).ok_or("no block waits for its write")?;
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
        let unit = world.log().unit(taken).filter(|&unit| unit < units);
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
        match open_as(block, &mut bytes.to_vec()).as_deref() {
            Ok([(head, read)]) => {
                (head.kind, head.seq, head.index, head.count, *read)
                    == (kind, part.seq, part.index, count, body)
            }
            _ => false,
        }
    }

    /// The block that `log` hands a write attempt, handed back through `failed`, once the log prints as it did ahead
    /// of the take. When `outstanding` is `None`, the comparison allows `sent` to change because `failed` preserves
    /// the send count.
    fn offered(&self, log: &mut SuffixLog) -> Result<Offered, String> {
        let printed = |log: &SuffixLog| {
            let print = format!("{log:?}");
            match print.split_once("outstanding: None, sent: ") {
                Some((ahead, behind)) => {
                    let behind = behind.trim_start_matches(|digit: char| digit.is_ascii_digit());
                    format!("{ahead}{behind}")
                }
                None => print,
            }
        };
        let before = printed(log);
        let offered = take(log);
        if let Some((lsn, _)) = offered
            && !matches!(self.driver, Driver::FrontKept)
        {
            log.failed(lsn);
        }
        match printed(log) == before {
            true => Ok(offered),
            false => Err("the read of the front block changed the log".into()),
        }
    }

    /// Compares the block that `log` hands a write attempt with the model's lowest pending block, and each further
    /// pending block with the part sealed under its LSN. The bytes of such a block are read once it is the front, at a
    /// later state or behind the last one the replay drives, where [`drained`](Self::drained) reads each block still
    /// pending and then a record still open, in no step of the model. Where the model has none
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
        self.parts_stand(st)
    }

    /// Holds each pending block of the model state `st` to the part that the driver sealed under its LSN.
    fn parts_stand(&self, st: &State) -> Result<(), String> {
        let sealed = |block: &Block| block.session == st.session && self.part(block).is_some();
        match st.pending.iter().all(sealed) {
            true => Ok(()),
            false => Err("pending blocks".into()),
        }
    }

    /// Compares `world` with the model state `st` and names the first component that differs. The tenure serves: its log is
    /// open, and the model's phase is `serving`.
    pub(super) fn agree(&mut self, world: &mut World<'_>, st: &State) -> Result<(), String> {
        self.logged(world, st)?;
        self.stored(world, st)?;
        let serves = world.log().is_open() && st.phase == "serving";
        serves.then_some(()).ok_or_else(|| "phase".into())
    }

    fn logged(&mut self, world: &mut World<'_>, st: &State) -> Result<(), String> {
        // The driver's own count of entries, which shows that a refused append left none.
        if self.entries.len() as u64 + 1 != st.next_id {
            return Err("next id".into());
        }
        let log = world.log();
        let recorded = log.recorded();
        // The block that a split record's append sealed and queued, which the model counts from the `seal` on.
        let early = u64::from(self.open.as_ref().is_some_and(|open| open.split));
        for (component, actual, model) in [
            ("head", log.head(), st.lsn_head.saturating_add(early)),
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
        if landed {
            if self.offered(log)?.is_some() {
                return Err("outstanding write".into());
            }
        } else if self.units.is_some() {
            // The storage's volume writes this log. A block taken here and handed back as failed would make the volume's
            // first write of it a resend. The block's LSN is compared here, and its bytes are read on the medium once it
            // lands, or by `drained`.
            let mut pending: Vec<i64> = st.pending.iter().map(|block| block.lsn).collect();
            pending.sort_unstable();
            if !pending
                .into_iter()
                .eq((log.durable()..log.head()).map(|lsn| lsn as i64))
            {
                return Err("pending blocks".into());
            }
            self.parts_stand(st)?;
        } else {
            self.front(log, st)?;
        }
        let durable = log.durable();
        self.landed_units(world, st)?;
        // No prefix covers a removal that no record names.
        let unreleased = self.removals.iter().filter(|(_, position)| {
            **position == NO_RECORD || !reusable(0, **position, durable, false)
        });
        let units: BTreeSet<u64> = unreleased.map(|(unit, _)| *unit).collect();
        if units != st.held {
            return Err("held units".into());
        }
        Ok(())
    }

    /// Compares each unit of the region with the block that the model state `st` holds there. The unit of a block that
    /// the model marks damaged fails its payload checksum behind a header of the block's own LSN and session.
    pub(super) fn landed_units(&self, world: &mut World<'_>, st: &State) -> Result<(), String> {
        let first = world.units() - BLOCKS;
        if st.region.len() as u64 != BLOCKS {
            return Err("region units".into());
        }
        for at in 0..BLOCKS {
            let unit = world.unit(first + at);
            let agrees = match st.region.get(&at.to_string()) {
                Some(block) if block.lsn < 0 => {
                    let sentinel = (block.lsn, block.session, block.damaged, block.command);
                    sentinel == (-1, 0, false, -1)
                        && block.recs.is_empty()
                        && unit.iter().all(|&byte| byte == UNWRITTEN)
                }
                Some(block) if block.damaged => {
                    let hole = open_as(block, &mut unit.to_vec()).err();
                    self.part(block).is_some() && hole == Some(BlockHole::Chunk)
                }
                Some(block) => {
                    let command = delta::command(block.lsn as u64, unit);
                    self.reads(block, unit) && command as i64 == block.command
                }
                None => false,
            };
            if !agrees {
                return Err(format!("region unit {at}"));
            }
        }
        Ok(())
    }

    /// Compares the store's record, the checkpoint it names with its entries, and the floor a publish handed the log with
    /// the model state `st`. The caller compares the phase, since it knows whether a tenure serves.
    pub(super) fn stored(&self, world: &mut World<'_>, st: &State) -> Result<(), String> {
        let record = *read(world.client).value();
        let (chain, own) = st.suffixes();
        let suffixes = record.ancestry.as_slice().split_last();
        let named = self.named_checkpoint(world, st)?;
        let base = self.standing(&st.base);
        let loaded = || whole_entries(world.possible.layout(), named, self.limits, world.image);
        if base.is_none() || base.map(canonical) != loaded() {
            return Err("checkpoint entries".into());
        }
        for (component, agrees) in [
            (
                "stored suffix",
                suffixes.map(|(last, _)| *last) == Some(own),
            ),
            (
                "stored chain",
                suffixes.map(|(_, kept)| kept) == Some(&chain),
            ),
        ] {
            if !agrees {
                return Err(component.into());
            }
        }
        Ok(())
    }

    /// Compares the cut of the store's record, whether it names a checkpoint, the slot of that name and the floor a publish
    /// handed the log with the model state `st`, and returns the name. It opens no slot.
    pub(super) fn named_checkpoint(
        &self,
        world: &mut World<'_>,
        st: &State,
    ) -> Result<NamedCheckpoint, String> {
        let record = *read(world.client).value();
        if record.cut != st.cut {
            return Err("stored cut".into());
        }
        if record.checkpoint.is_some() != st.named {
            return Err("stored name".into());
        }
        // The record names a checkpoint at every driven state, and what follows reads its slot.
        let named = record.checkpoint.ok_or("unnamed record")?;
        if !self.shared && world.possible.slots() != [named.slot] {
            return Err("possibly named slots".into());
        }
        // The model raises its capacity from the cut it publishes, as `covered` does from the floor it is handed.
        if self.floor.is_some_and(|floor| floor != st.cut) {
            return Err("settled floor".into());
        }
        Ok(named)
    }

    /// Reads what the last driven state `st` leaves unread in the log: each block still pending, then the open record
    /// in the block that a seal gives it, each compared as [`front`](Self::front) does. The world ends here, so no
    /// acknowledgment and no seal among these calls is a step of the model.
    pub(super) fn drained(&mut self, world: &mut World<'_>, mut st: State) -> Result<(), String> {
        if let Some(lsn) = self.landed.take() {
            world.log().written(lsn as u64);
        }
        self.unread(world, &mut st)?;
        let before = st.clone();
        if let [open] = before.open.as_slice() {
            let head = before.lsn_head as i64;
            let block = |lsn, recs| Block {
                lsn,
                session: before.session,
                recs,
                damaged: false,
                command: -1,
            };
            st.pending.push(block(head, std::mem::take(&mut st.open)));
            if open.split {
                st.pending.push(block(head + 1, Vec::new()));
            }
            st.lsn_head += 1 + u64::from(open.split);
            self.act(world, Step::Seal, (&before, &st))?;
            self.unread(world, &mut st)?;
        }
        Ok(())
    }

    /// Reads each block that `st` holds pending as the front one, in the order the log hands them out, and
    /// acknowledges it.
    fn unread(&mut self, world: &mut World<'_>, st: &mut State) -> Result<(), String> {
        while let Some(lsn) = st.pending.iter().map(|block| block.lsn).min() {
            self.front(world.log(), st)
                .map_err(|error| format!("block {lsn} left unread: {error}"))?;
            take(world.log()).ok_or("no block waits for its write")?;
            world.log().written(lsn as u64);
            st.pending.retain(|block| block.lsn != lsn);
        }
        Ok(())
    }
}

/// Whether step `i` of `trace`, a `land` that the state `before` leads to, picks a pending block with another ahead of
/// it. The log hands its writer the front block alone, so the replay has no call for that step.
///
/// # Errors
///
/// `stop pick`, for a pick that is absent, does not read or is no pending block.
fn lands_behind_the_front(trace: &Value, i: usize, before: &State) -> Result<bool, String> {
    let pick = &trace["states"][i]["mbt::nondetPicks"]["b"];
    let block = (pick["tag"] == "Some").then(|| Block::deserialize(&pick["value"]).ok());
    let block = block.flatten();
    let block = block.filter(|block| before.pending.contains(block));
    let block = block.ok_or("stop pick")?;
    Ok(before.pending.iter().any(|front| front.lsn < block.lsn))
}

/// Replays the first `run.driven` steps of `json`, the trace of `run` or an altered copy of it, under `driver`, and
/// returns their actions. It first holds the trace to the steps of `run`, every recorded action to the name its recipe
/// entry calls, and the action behind the driven steps to the stop of `run`. A stop at a `land` is held to its pick once
/// the state ahead of it is compared.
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
    let mut start = opened(uncertified);
    let mut world = start.world();
    if trace["states"].as_array().unwrap().len() != run.steps + 1 {
        return Err("fixture steps".into());
    }
    for i in 1..=run.steps {
        declared(&trace, i).map_err(at(i))?;
    }
    let behind = run.driven + 1;
    let called = TAKEN.iter().any(|(action, _)| *action == run.stop);
    let stops = match run.stop {
        END => run.driven == run.steps,
        stop => (!called || stop == "land") && trace["states"][behind]["mbt::actionTaken"] == stop,
    };
    if !stops {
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
    replay
        .drained(&mut world, before.clone())
        .map_err(at(run.driven))?;
    if run.stop == "land" && !lands_behind_the_front(&trace, behind, &before).map_err(at(behind))? {
        return Err(at(behind)("stop action".into()));
    }
    Ok(taken)
}

/// The runs, each once: a second row of one run would stand for a trace that no replay reads.
fn runs() -> &'static [Run] {
    let names: BTreeSet<_> = RUNS.iter().map(|run| run.name).collect();
    assert_eq!(names.len(), RUNS.len(), "a run stands twice");
    &RUNS
}

/// Each committed trace agrees with the log, the region and the store's record at its initial state and after each step
/// the replay drives, as [`TAKEN`] counts them, and the replay stops at the trace's first step it has no call for, or
/// drives the trace to its last state. Two of the appends are refused: the third fill of `logFull` at the reserved end
/// and the first REMOVE of `uncertifiedCap` at the uncertified limit. The steps behind each clear the bound, and the
/// log takes the append.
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
/// first state that shows it: a completed block the log is never told of; a record under another version, also in a block
/// that stays pending behind the last driven step and in one that stays open there; a split record whose entry's last
/// extent stands on another unit, read at its second block behind state 1 of `splitCut`, where no later step is driven;
/// an entry on another unit, on two
/// units, with a second extent on a model unit, under another key and under another id; a removal of another version of
/// its entry; a REPLACE that stands as an INSERT; a second block under another sequence number; a landed block handed
/// back; a front block that a comparison keeps; a split record's early block kept with a byte altered; a log that holds
/// no open record behind a taken append; and a log that refuses for another cause than the model's state gives. Of the
/// store steps: an extension that makes no call; a certified end the log is never told of; a
/// certification and an extension that reach the log and no record; a pass that starts at its publish, whose cut is the
/// head; a pass that is not handed the entry a removal takes; a stage under another capture than its pass, and one with
/// an entry that the slot reader withholds; a set that forgets the named slot ahead of a publish; a publish that hands
/// the log a floor one block past the one its record settles; and behind a publish, a log
/// that is closed, a set with one slot more and a set over another slot. A log under an uncertified limit of four blocks
/// takes the REMOVE that the model refuses under its limit of two, and one under a limit of three refuses the last fill
/// of `logFull`, which the model takes behind the extension.
#[test]
fn a_driver_that_departs_from_the_model_and_a_log_under_a_wider_limit_fail_at_their_states() {
    let split = "splitTombFirstDamaged";
    for (name, driver, error) in [
        (
            "tombLost",
            Driver::WrittenDropped,
            "state 3: durable prefix",
        ),
        (
            "tombLost",
            Driver::AnotherVersion(0),
            "state 2: front block",
        ),
        (
            split,
            Driver::AnotherVersion(3),
            "state 10: block 3 left unread: front block",
        ),
        (
            "frontierBehindHole",
            Driver::AnotherVersion(2),
            "state 8: block 2 left unread: front block",
        ),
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
        ("logFull", Driver::ExtendDropped, "state 11: reserved end"),
        (
            "uncertifiedCap",
            Driver::CertifiedDropped,
            "state 8: certified end",
        ),
        (
            "uncertifiedCap",
            Driver::RecordDropped,
            "state 8: stored suffix",
        ),
        ("logFull", Driver::RecordDropped, "state 11: stored suffix"),
        (
            "publishAfterRecordedRemoval",
            Driver::PassAtPublish,
            "state 11: stored cut",
        ),
        (
            "publishAfterRecordedRemoval",
            Driver::RemovalUnsaved,
            "state 11: checkpoint entries",
        ),
        ("tombLost", Driver::ClosedAtPublish, "state 4: phase"),
        (
            "tombLost",
            Driver::WriteUnsettled,
            "state 4: possibly named slots",
        ),
        (
            "tombLost",
            Driver::AnotherSlot,
            "state 4: possibly named slots",
        ),
        ("tombLost", Driver::SetForgotten, "state 4: publish Known"),
        (
            "tombLost",
            Driver::AnotherCapture,
            "state 4: publish OtherPass",
        ),
        (
            "tombLost",
            Driver::EntryWithheld,
            "state 4: checkpoint entries",
        ),
        ("tombLost", Driver::FloorAhead, "state 4: settled floor"),
    ] {
        let run = run(name);
        assert_eq!(replay(run, run.json, driver).unwrap_err(), error);
    }
    // The last driven step of `ringReuse` is a publish. A log that it closes fails also where the trace says `lost`.
    let ends = run("ringReuse");
    let lost = altered(ends.json, |trace| *var(trace, 4, "phase") = "lost".into());
    let closed = replay(ends, &lost, Driver::ClosedAtPublish);
    assert_eq!(closed.unwrap_err(), "state 4: phase");
    let under = |name, limit: u64| {
        failure(name, |trace| {
            trace["#meta"]["suffix"]["uncertified"] = limit.into();
        })
    };
    assert_eq!(under("uncertifiedCap", 4), "state 7: append Ok(2)");
    assert_eq!(under("logFull", 3), "state 12: append Err(Uncertified)");
    let trace = parsed(run("splitCut").json, "suffix", first_module()).unwrap();
    let limit = trace["#meta"]["suffix"]["uncertified"].as_u64().unwrap();
    let start = State::read(&trace, 0).unwrap();
    let open = State::read(&trace, 1).unwrap();
    let drained_at_its_open_record = |driver| -> Result<(), String> {
        let (action, arguments) = declared(&trace, 1)?;
        let picks = &trace["states"][1]["mbt::nondetPicks"];
        let fill = Step::parse(action, arguments, picks).ok_or("recipe")?;
        let mut owned = opened(limit);
        let mut world = owned.world();
        let mut replay = Replay::new(driver, limit);
        replay.agree(&mut world, &start)?;
        replay.act(&mut world, fill, (&start, &open))?;
        replay.agree(&mut world, &open)?;
        replay.drained(&mut world, open.clone())
    };
    assert_eq!(drained_at_its_open_record(Driver::Faithful), Ok(()));
    let unread = drained_at_its_open_record(Driver::AnotherLastExtent);
    assert_eq!(unread, Err("block 1 left unread: front block".into()));
}

/// Each edit to one compared variable of a recorded state or to one field of a refused removal's pick, made alone,
/// fails its trace at that state on the component the row names, the initial state among them. Eight rows stand where
/// the comparison counts a block apart: behind a split record's append, at both its blocks, behind a `land` and at the
/// block of its second part. The rows behind them change what the store's record, its checkpoint, the phase or an end
/// that a store step moved is compared with.
#[test]
fn an_altered_suffix_trace_fails_at_the_state_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(&str, &str, Edit); 65] = [
        ("tombLost", "state 3: region unit 0", |trace| {
            region(trace, 3, 0)["damaged"] = true.into();
        }),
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
        ("sameLevelDamage", "state 5: held units", |trace| {
            *var(trace, 5, "held") = serde_json::json!({ "#set": [int(2)] });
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
        (
            "splitCut",
            "state 3: block 2 left unread: front block",
            |trace| {
                var(trace, 3, "pending")["#set"][0]["lsn"] = int(2);
            },
        ),
        (
            "splitCut",
            "state 3: block 1 left unread: front block",
            |trace| {
                var(trace, 3, "pending")["#set"][0]["session"] = int(4);
            },
        ),
        (
            "splitCut",
            "state 3: block 1 left unread: front block",
            |trace| {
                let recs = region(trace, 3, 0)["recs"].clone();
                var(trace, 3, "pending")["#set"][0]["recs"] = recs;
            },
        ),
        ("splitTombFirstDamaged", "state 7: region unit 2", |trace| {
            region(trace, 7, 2)["session"] = int(4);
        }),
        ("tombLost", "state 0: stored cut", |trace| {
            *var(trace, 0, "cut") = int(1);
        }),
        ("tombLost", "state 0: checkpoint entries", |trace| {
            *var(trace, 0, "base") = var(trace, 4, "base").clone();
        }),
        ("tombLost", "state 3: checkpoint entries", |trace| {
            *var(trace, 3, "base") = var(trace, 4, "base").clone();
        }),
        ("tombLost", "state 4: stored cut", |trace| {
            *var(trace, 4, "cut") = int(0);
        }),
        ("tombLost", "state 4: stored name", |trace| {
            *var(trace, 4, "named") = false.into();
        }),
        ("tombLost", "state 4: stored chain", |trace| {
            let earlier = serde_json::json!({
                "session": int(0), "start": int(0), "certified": int(0), "end": int(3)
            });
            *var(trace, 4, "chain") = serde_json::json!([earlier]);
        }),
        ("tombLost", "state 4: checkpoint entries", |trace| {
            *var(trace, 4, "base") = serde_json::json!({ "#set": [] });
        }),
        ("tombLost", "state 4: checkpoint entries", |trace| {
            var(trace, 4, "base")["#set"][0]["unit"] = u64::MAX.into();
        }),
        ("tombLost", "state 4: checkpoint entries", |trace| {
            var(trace, 4, "base")["#set"][0]["key"] = int(2);
        }),
        ("tombLost", "state 4: checkpoint entries", |trace| {
            var(trace, 4, "base")["#set"][0]["split"] = true.into();
        }),
        ("tombLost", "state 4: checkpoint entries", |trace| {
            var(trace, 4, "base")["#set"][0]["kind"] = "rep".into();
        }),
        ("midRegion", "state 7: checkpoint entries", |trace| {
            let members = var(trace, 7, "base")["#set"].as_array_mut();
            members.unwrap().pop();
        }),
        (
            "publishAfterRecordedRemoval",
            "state 11: checkpoint entries",
            |trace| {
                *var(trace, 11, "base") = var(trace, 11, "live").clone();
            },
        ),
        ("tombLost", "state 6: checkpoint entries", |trace| {
            *var(trace, 6, "base") = serde_json::json!({ "#set": [] });
        }),
        ("tombLost", "state 4: phase", |trace| {
            *var(trace, 4, "phase") = "published".into();
        }),
        ("uncertifiedCap", "state 8: certified end", |trace| {
            *var(trace, 8, "certified") = int(0);
        }),
        ("logFull", "state 11: reserved end", |trace| {
            *var(trace, 11, "reserved") = int(3);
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
/// its block, and an action behind the driven steps that is not the run's stop or that the replay drives, as it does a
/// `land` of the front pending block. A stop at a `land` whose pick is no pending block is refused as `stop pick`, and
/// driven past its stop, `frontierBehindHole` fails at the block that the log hands its writer. A recipe entry that
/// names its recorded action with another unit reaches the log and fails at the open record.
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
    let stops_ahead_of_its_end = Run { stop: END, ..*tomb };
    let stopped = replay(&stops_ahead_of_its_end, tomb.json, Driver::Faithful);
    assert_eq!(stopped.unwrap_err(), "state 7: stop action");
    // Blocks 0 and 1 are pending ahead of this land, and it is of block 0.
    let stops_at_a_front_land = Run {
        driven: 2,
        stop: "land",
        ..*run("splitCut")
    };
    let stopped = replay(
        &stops_at_a_front_land,
        stops_at_a_front_land.json,
        Driver::Faithful,
    );
    assert_eq!(stopped.unwrap_err(), "state 3: stop action");
    // The land behind the driven steps of this run is of block 2 while block 1 is pending.
    let hole = run("frontierBehindHole");
    let picks: [(&str, Edit); 3] = [
        ("state 9: stop pick", |trace| {
            trace["states"][9]["mbt::nondetPicks"]["b"]["value"]["lsn"] = int(0);
        }),
        ("state 9: stop pick", |trace| {
            trace["states"][9]["mbt::nondetPicks"]["b"]["tag"] = "None".into();
        }),
        ("state 8: pending blocks", |trace| {
            let blocks = var(trace, 8, "pending")["#set"].as_array_mut().unwrap();
            blocks.retain(|block| block["lsn"] != int(1));
        }),
    ];
    for (error, edit) in picks {
        assert_eq!(failure(hole.name, edit), error);
    }
    let lands_behind_the_front = Run {
        driven: 9,
        stop: "lose",
        ..*hole
    };
    let landed = replay(&lands_behind_the_front, hole.json, Driver::Faithful);
    assert_eq!(landed.unwrap_err(), "state 9: the writer gives block 1");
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
        ("state 7: stop action", |trace| {
            trace["states"][7]["mbt::actionTaken"] = "corrupt".into();
            trace["#meta"]["suffix"]["recipe"][6] = "corrupt(0)".into();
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
        ("state 8: recipe", |trace| {
            trace["states"][8]["mbt::actionTaken"] = "land".into();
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
    let mut owned = opened(1);
    let mut world = owned.world();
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
    for (name, committed, count) in manifest::TRACES {
        let generated = traces.trace(name);
        assert_eq!(
            generated, committed,
            "{name}: the committed trace differs from the model's"
        );
        steps += manifest::replay((name, &generated, count))
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    println!(
        "core replay: traces={} actions={steps} agreement=all",
        RUNS.len() + manifest::TRACES.len()
    );
}
