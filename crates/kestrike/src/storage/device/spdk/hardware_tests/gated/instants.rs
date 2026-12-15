//! A crash exercise names the instant of its kill. The gated `start` takes the instant's word, the owner holds at a
//! held instant with device writes outstanding or holds its capture pass at a pass instant, and the owner states
//! what stood at that turn in a record of its own.
//!
//! Invariants:
//!
//! - WORD-ADMITTED: an instant is one of the eight words of [`Instant`]; an empty word is no instant, and another
//!   word is refused ahead of any launch.
//! - UNARMED-FREE: the serving turn calls [`turned`] once, which reads [`WATCH`]. The thread-local holds nothing
//!   unless [`watching`] installed a watch on the owner's thread, and the call then builds no view and reads no
//!   counter. [`watching`] installs the hooks of `passes` only for a watch that a pass instant arms.
//! - RECORD-BEFORE-PARK: a hold parks the owner's thread only behind a published record of its turn. A pass instant
//!   parks no thread of the owner's turn (SERVES-THROUGH of `passes`).
//! - HOLD-OBSERVES: a watch reads the volume's report, the journal's words and the lenses. It submits no command,
//!   completes none and changes no slot.
//! - EARLIER-ARMS-NOTHING: a start behind an earlier accepted open of its cycle arms no hold; its owner states the
//!   reuse of the earlier start's recorded ranges.

use std::cell::RefCell;
use std::collections::HashSet;
use std::io;
use std::ops::Range;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::super::cell::commands::{Var, told};
use super::super::cell::exercise::{opening, record_name};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::ops::Op;
use super::super::cell::owner::{FORM, Opened};
use super::super::cell::pattern::{Fate, Pattern};
use super::super::cell::rules::Opening;
use super::super::cell::state;
use super::ops::Acts;
use super::passes::{Pass, Passing, Removal};
use crate::failover::records::NamedCheckpoint;
use crate::storage::lenses::{HeldExtent, SlotFact};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::suffix::SuffixLog;
use crate::storage::{AllocationId, Storage, VolumeReport};

/// The short names of the gated cases' own variables: the instant, and the stream's rounds and pace.
pub(crate) const INSTANT: &str = "INSTANT";
pub(crate) const ROUNDS: &str = "STREAM_ROUNDS";
pub(crate) const PACE: &str = "STREAM_PACE_MS";
/// A stream sends 20 rounds, with 5 ms between two refills, where its variables are unset.
pub(crate) const DEFAULT_ROUNDS: u64 = 20;
pub(crate) const DEFAULT_PACE_MS: u64 = 5;
/// The owner looks for an ask at the end of a turn, at most once in this many microseconds of the turn clock.
pub(crate) const ASK_PERIOD_US: u64 = 10_000;
/// The word of a record that answers an ask.
pub(crate) const ASKED: &str = "asked";

/// The instant of a cycle's kill. The two held instants park the owner; `Streaming` leaves it serving, and so do the
/// five pass instants, which hold the capture pass or its Publish. A record holds an instant as its word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) enum Instant {
    /// The volume's report reads more payload writes submitted than done and failed.
    PayloadWrite,
    /// The journal's persisted prefix lies below its head, no sealed block waits for its write and the report reads
    /// a metadata command outstanding.
    SuffixWrite,
    /// The fill refills its filled keys behind the pattern's last act until it is ended.
    Streaming,
    /// The pass's walk ended and its encode is not dispatched.
    WalkDone,
    /// A unit of the pass's stage that is not the last is written and read back, and the next is not submitted.
    UnitWritten,
    /// Every unit of the pass's stage read back, and the Publish is not submitted.
    UnitsVerified,
    /// The pass's Publish is handed to the lane, and its store write is not made.
    PublishSubmitted,
    /// The Publish's store write is made, and its completion is not adopted.
    PublishCommitted,
}

impl Instant {
    const ALL: [Self; 8] = [
        Self::PayloadWrite,
        Self::SuffixWrite,
        Self::Streaming,
        Self::WalkDone,
        Self::UnitWritten,
        Self::UnitsVerified,
        Self::PublishSubmitted,
        Self::PublishCommitted,
    ];

    pub(crate) fn parse(word: &str) -> Option<Self> {
        (Self::ALL.into_iter()).find(|instant| instant.word() == word)
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::PayloadWrite => "payload-write-outstanding",
            Self::SuffixWrite => "suffix-write-outstanding",
            Self::Streaming => "streaming",
            Self::WalkDone => "walk-done",
            Self::UnitWritten => "unit-written",
            Self::UnitsVerified => "units-verified",
            Self::PublishSubmitted => "publish-submitted",
            Self::PublishCommitted => "publish-committed",
        }
    }

    /// Whether the instant parks the owner with a device write outstanding.
    pub(crate) fn held(self) -> bool {
        matches!(self, Self::PayloadWrite | Self::SuffixWrite)
    }

    /// Whether the instant holds the capture pass or its Publish while the owner serves.
    pub(crate) fn pass(self) -> bool {
        match self {
            Self::WalkDone
            | Self::UnitWritten
            | Self::UnitsVerified
            | Self::PublishSubmitted
            | Self::PublishCommitted => true,
            Self::PayloadWrite | Self::SuffixWrite | Self::Streaming => false,
        }
    }
}

impl TryFrom<String> for Instant {
    type Error = String;

    fn try_from(word: String) -> Result<Self, String> {
        Self::parse(&word).ok_or_else(|| format!("{word:?} names no instant"))
    }
}

impl From<Instant> for String {
    fn from(instant: Instant) -> Self {
        instant.word().to_owned()
    }
}

/// What a gated command is given of its cycle's crash: the instant, and the stream's rounds and pace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Given {
    pub(crate) instant: Option<Instant>,
    pub(crate) rounds: u64,
    pub(crate) pace_ms: u64,
}

impl Default for Given {
    fn default() -> Self {
        Self {
            instant: None,
            rounds: DEFAULT_ROUNDS,
            pace_ms: DEFAULT_PACE_MS,
        }
    }
}

impl Given {
    /// `read` takes the instant and the stream's two variables. An unset or empty variable takes its default: no
    /// instant, `DEFAULT_ROUNDS` and `DEFAULT_PACE_MS`.
    ///
    /// # Errors
    ///
    /// `read` returns the variable's name for an instant of another word than the eight, for text that is no whole
    /// number and for 0 rounds.
    pub(crate) fn read(var: Var<'_>) -> Result<Self, String> {
        let reader = Reader(var);
        let set = |short: &str| Ok::<_, String>(reader.set(short)?.filter(|text| !text.is_empty()));
        let instant = match set(INSTANT)? {
            None => None,
            Some(word) => Some(Instant::parse(&word).ok_or_else(|| Reader::name(INSTANT))?),
        };
        let number = |short: &str, unset: u64| match set(short)? {
            None => Ok(unset),
            Some(_) => reader.number(short),
        };
        let rounds = number(ROUNDS, DEFAULT_ROUNDS)?;
        let pace_ms = number(PACE, DEFAULT_PACE_MS)?;
        Reader::held(ROUNDS, rounds > 0)?;
        Ok(Self {
            instant,
            rounds,
            pace_ms,
        })
    }

    /// `passed` is what `start` hands its owner's unit: the instant's word, and beside `streaming` the stream's
    /// rounds, which size the tenure, and its pace.
    pub(crate) fn passed(&self) -> Vec<(String, String)> {
        let Some(instant) = self.instant else {
            return Vec::new();
        };
        let mut passed = vec![(Reader::name(INSTANT), instant.word().to_owned())];
        if instant == Instant::Streaming {
            passed.push((Reader::name(ROUNDS), self.rounds.to_string()));
            passed.push((Reader::name(PACE), self.pace_ms.to_string()));
        }
        passed
    }

    /// The full names of the three variables, which a unit unsets where `start` passes none.
    pub(crate) fn names() -> Vec<String> {
        [INSTANT, ROUNDS, PACE].map(Reader::name).to_vec()
    }

    /// The refills a stream of this instant sends behind `acts`: `rounds` for each key that [`refilled`] counts
    /// beside `streaming`, and 0 beside every other instant. `None` where the count passes `u64`.
    pub(crate) fn refills(&self, acts: &Pattern) -> Option<u64> {
        match self.instant {
            Some(Instant::Streaming) => self.rounds.checked_mul(refilled(acts)),
            _ => Some(0),
        }
    }
}

/// `refilled` counts the keys whose last row of the pattern is a fill: one round of a stream refills each once.
pub(crate) fn refilled(acts: &Pattern) -> u64 {
    let filled = |key: &u64| acts.fate(*key) != Fate::Invalidated;
    (0..acts.keys).filter(filled).count() as u64
}

/// `recorded` reads the record `cell-<kind>.<ordinal>` of `base`'s run and cycle. It returns `None` where no entry
/// stands at that name.
///
/// # Errors
///
/// `recorded` returns an error for an entry it cannot read, for text that is no one-line JSON object, for a record
/// of another form, run, cycle or ordinal, and for one that lacks a member of `T` or holds one outside it.
pub(crate) fn recorded<T: DeserializeOwned>(
    dir: &Path,
    kind: &str,
    ordinal: u64,
    base: &Base,
) -> Result<Option<T>, String> {
    let name = record_name(kind, ordinal);
    let read = state::read(dir, &name).map_err(|error| format!("{name}: {:?}", error.kind()))?;
    let Some(text) = read else {
        return Ok(None);
    };
    let value: serde_json::Value = (text.strip_suffix('\n'))
        .and_then(|line| serde_json::from_str(line).ok())
        .ok_or_else(|| format!("{name} is no record"))?;
    let own = value["form"].as_u64() == Some(FORM)
        && value["ordinal"].as_u64() == Some(ordinal)
        && value["run"].as_str() == Some(&base.run)
        && value["cycle"].as_u64() == Some(base.cycle);
    if !own {
        return Err(format!("{name} is of another form, run, cycle or ordinal"));
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|error| format!("{name}: {error}"))
}

/// A record's text: its members in the order of the type, on one line.
pub(crate) fn line(record: &impl Serialize) -> String {
    let mut line = serde_json::to_string(record).unwrap_or_default();
    line.push('\n');
    line
}

/// `earlier` finds the start that `ordinal` stands behind: the latest start below it whose open record reads warm
/// or cold, with that record. Such a start ran a tenure of the cycle, so the start behind it arms no hold.
///
/// # Errors
///
/// `earlier` returns the refusal of an open record below `ordinal` that the cell's reader refuses.
pub(crate) fn earlier(
    dir: &Path,
    base: &Base,
    ordinal: u64,
) -> Result<Option<(u64, Opening)>, String> {
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    for before in (1..ordinal).rev() {
        if let Some((opening, _)) = opening(dir, before, &any_launch)?
            && opening.open != Opened::Refused
        {
            return Ok(Some((before, opening)));
        }
    }
    Ok(None)
}

/// The record `cell-armed.<ordinal>` of a gated start that was given an instant: the word, and beside `streaming`
/// the stream's rounds and pace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Armed {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(crate) instant: Instant,
    pub(crate) rounds: Option<u64>,
    pub(crate) pace_ms: Option<u64>,
}

impl Armed {
    /// The record of a start that was given `instant`.
    pub(crate) fn of((base, ordinal): (&Base, u64), (instant, given): (Instant, &Given)) -> Self {
        let streaming = instant == Instant::Streaming;
        Self {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            instant,
            rounds: streaming.then_some(given.rounds),
            pace_ms: streaming.then_some(given.pace_ms),
        }
    }

    /// `read` returns the armed record of start `ordinal`, as [`recorded`] reads it, and `None` where that start
    /// was given no instant.
    pub(crate) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        recorded(dir, "armed", ordinal, base)
    }

    /// Whether `given` is what the start was armed with: the same instant, and beside `streaming` the same rounds
    /// and pace.
    pub(crate) fn holds(&self, given: &Given) -> bool {
        let stream = (Some(given.rounds), Some(given.pace_ms));
        Some(self.instant) == given.instant
            && (self.instant != Instant::Streaming || (self.rounds, self.pace_ms) == stream)
    }
}

/// What a command asks of the owner: its record, a capture pass, or the end of the hold of the pass let go. An ask
/// of each kind is answered with the owner's record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Want {
    Record,
    Pass,
    Release,
}

/// A command's ask of the owner, `cell-ask.<ordinal>`. The owner's answer states the ask's number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    ask: u64,
    want: Want,
}

/// `ask` publishes an ask for the record of the owner of start `ordinal`, as [`ask_for`] does.
pub(crate) fn ask(dir: &Path, base: &Base, ordinal: u64) -> Result<u64, String> {
    ask_for(dir, base, ordinal, Want::Record)
}

/// `ask_for` publishes an ask of the owner of start `ordinal`, numbered one above the ask that stands, and returns
/// its number. The owner answers an ask whose number is above the last it answered, and every record it writes
/// from then on states that number, so a command reads its answer in any record whose `ask` is its number or a
/// higher one. One command asks at a time: an ask that replaces an unanswered one takes its place, and the
/// owner then does only what the later ask wants.
///
/// The owner answers an ask for a pass once it let one go, which waits for the tenure's first Publish and, behind
/// a released pass, for the idle pass; beside a pass let go and not released it answers at once and lets none go. A
/// tenure that no pass instant armed has no pass to let go and answers with its record.
///
/// # Errors
///
/// `ask_for` returns the refusal of the standing ask and the failure of the publication.
pub(crate) fn ask_for(dir: &Path, base: &Base, ordinal: u64, want: Want) -> Result<u64, String> {
    let name = record_name("ask", ordinal);
    let standing: Option<Ask> = recorded(dir, "ask", ordinal, base)?;
    let ask = Ask {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal,
        ask: standing.map_or(0, |ask| ask.ask) + 1,
        want,
    };
    state::publish(dir, &name, line(&ask).as_bytes())
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    Ok(ask.ask)
}

/// A checkpoint as the store names it: its slot, the capturing session, the capture number and the unit count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Checkpoint {
    pub(crate) slot: u32,
    pub(crate) session: u64,
    pub(crate) capture: u32,
    pub(crate) units: u32,
}

impl From<NamedCheckpoint> for Checkpoint {
    fn from(named: NamedCheckpoint) -> Self {
        Self {
            slot: named.slot,
            session: named.session,
            capture: named.capture,
            units: named.units,
        }
    }
}

/// The record `cell-loaded.<ordinal>` that a gated start writes ahead of its open record: the checkpoint that the
/// warm source of its recovery names, null for an open that loaded none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Loaded {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    pub(crate) checkpoint: Option<Checkpoint>,
}

impl Loaded {
    /// The record of start `ordinal` of `run` and `cycle`, whose warm source named `checkpoint`.
    pub(crate) fn of(
        (run, cycle, ordinal): (&str, u64, u64),
        checkpoint: Option<Checkpoint>,
    ) -> Self {
        Self {
            form: FORM,
            run: run.to_owned(),
            cycle,
            ordinal,
            checkpoint,
        }
    }

    /// `read` returns the loaded record of start `ordinal`, as [`recorded`] reads it, and `None` where that start
    /// wrote none.
    pub(crate) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        recorded(dir, "loaded", ordinal, base)
    }
}

/// The device operations the owner had issued and not yet seen end: payload writes and metadata commands from the
/// volume's report, and the command table's pending and abandoned commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Outstanding {
    pub(crate) payload_writes: u64,
    pub(crate) metadata_commands: u64,
    pub(crate) table_commands: u64,
}

impl Outstanding {
    fn of(report: &VolumeReport, table_commands: u64) -> Self {
        let left = |submitted: u64, done: u64, failed: u64| {
            submitted.saturating_sub(done.saturating_add(failed))
        };
        Self {
            payload_writes: left(
                report.writes_submitted,
                report.writes_done,
                report.writes_failed,
            ),
            metadata_commands: left(
                report.metadata_submitted,
                report.metadata_done,
                report.metadata_failed,
            ),
            table_commands,
        }
    }

    /// The operations outstanding of the kind `instant` holds at; `None` for an instant that parks at none.
    pub(crate) fn of_kind(&self, instant: Instant) -> Option<u64> {
        match instant {
            Instant::PayloadWrite => Some(self.payload_writes),
            Instant::SuffixWrite => Some(self.metadata_commands),
            Instant::Streaming
            | Instant::WalkDone
            | Instant::UnitWritten
            | Instant::UnitsVerified
            | Instant::PublishSubmitted
            | Instant::PublishCommitted => None,
        }
    }
}

/// The journal's words at the record's turn. `persisted` is the LSN below which every block's write reached its
/// written terminal; it is not the certified end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Journal {
    pub(crate) certified: u64,
    pub(crate) persisted: u64,
    pub(crate) head: u64,
}

/// The fill or invalidation in flight at the record's turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Flight {
    pub(crate) op: String,
    pub(crate) key: u64,
    pub(crate) version: u64,
}

/// What a tenure behind an earlier start states of that start's recorded ranges: their count, and the count of
/// those whose every unit lies under a slot that became resident in this tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reuse {
    pub(crate) earlier: u64,
    pub(crate) ranges: u64,
    pub(crate) covered: u64,
}

/// The owner's record `cell-instant.<ordinal>`, written at a hold and when a command asks.
///
/// `owed` counts the acknowledged acts whose sample of the journal's end, taken on the turn of the acknowledgment,
/// lies at or below `journal.persisted`. That end is at or past the end of the act's journal record, so `owed` may
/// leave out an act whose blocks are written and never counts one whose blocks are not. `ranges` holds, for a fill
/// in flight under an armed held instant, the device byte ranges of the held extents whose slot is not resident
/// and whose holder was not held when the fill was taken; `unlisted_rise` is the rise of the held-extent lens's
/// count of unlisted slots over that fill, 0 where the count fell. `pass` and `removal` are null in a tenure that
/// no pass instant armed; under one, `pass` states the capture pass and `removal` the invalidation that stands
/// taken and not acknowledged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    /// The word of the instant held at, or [`ASKED`].
    pub(crate) instant: String,
    /// The number of the last ask the owner answered, which the record answers where `instant` reads [`ASKED`];
    /// null where the owner answered none.
    pub(crate) ask: Option<u64>,
    pub(crate) session: u64,
    pub(crate) outstanding: Outstanding,
    pub(crate) journal: Journal,
    pub(crate) acked: u64,
    pub(crate) owed: u64,
    pub(crate) in_flight: Option<Flight>,
    pub(crate) ranges: Vec<[u64; 2]>,
    pub(crate) unlisted_rise: u64,
    pub(crate) reuse: Option<Reuse>,
    pub(crate) pass: Option<Passing>,
    pub(crate) removal: Option<Removal>,
}

impl Record {
    /// `read` returns the owner's record of start `ordinal`, as [`recorded`] reads it.
    pub(crate) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        recorded(dir, "instant", ordinal, base)
    }
}

/// What one serving turn shows its watch: the turn clock's reading, the wire's acts, the volume's report and the
/// command table's outstanding commands, a read of the checkpoint that the owner's view of the shard record
/// names, the storage whose journal and lenses the watch reads, the tenure's session, and the directory and the
/// publisher of the tenure's records.
pub(super) struct Turn<'t> {
    pub(super) now_us: u64,
    pub(super) acts: Acts,
    pub(super) report: VolumeReport,
    pub(super) table_commands: u64,
    pub(super) named: &'t dyn Fn() -> Option<NamedCheckpoint>,
    pub(super) storage: &'t Storage<TestPlatform>,
    pub(super) session: u64,
    pub(super) dir: &'t Path,
    pub(super) publish: &'t dyn Fn(&str, &[u8]) -> io::Result<()>,
}

thread_local! {
    /// The watch of the tenure that runs on this thread. It holds nothing unless [`watching`] installed one.
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// `Watching` removes its thread's watch and the hooks of its pass instant at its drop, on return and on unwind.
#[must_use = "the thread's watch is removed when this guard drops"]
pub(crate) struct Watching(std::marker::PhantomData<*const ()>);

impl Drop for Watching {
    fn drop(&mut self) {
        WATCH.take();
        super::passes::unhooked();
    }
}

/// `watching` installs `watch` for the tenure that runs next on the calling thread, which holds no other watch.
/// For a watch that a pass instant arms it installs the two hooks of `passes` on that thread as well.
pub(crate) fn watching(watch: Watch) -> Watching {
    if let Some(pass) = &watch.pass {
        pass.install();
    }
    let standing = WATCH.replace(Some(watch));
    debug_assert!(standing.is_none(), "the thread already holds a watch");
    Watching(std::marker::PhantomData)
}

/// `Unhold` tells the thread's watch that its tenure ended when it drops: a lane that a pass instant holds ends
/// its job by unwinding it (LANE-ENDS-UNWOUND of `passes`). The tenure binds one behind its duties and drops it
/// ahead of the join of the lane, so an unwind that drops the duties finds no lane thread waiting in its hook.
/// Where a closure takes the duties as its parameter, the guard drops as that closure's first statement: an
/// unwind drops a closure's parameter ahead of what it captured.
#[must_use = "the tenure's holds end when this guard drops"]
pub(super) struct Unhold;

impl Drop for Unhold {
    fn drop(&mut self) {
        WATCH.with_borrow(|watch| {
            if let Some(pass) = watch.as_ref().and_then(|watch| watch.pass.as_ref()) {
                pass.ended();
            }
        });
    }
}

/// `turned` hands the thread's watch the turn that `turn` builds. With no watch installed it reads [`WATCH`] and
/// returns without calling `turn`.
pub(super) fn turned<'t>(turn: impl FnOnce() -> Turn<'t>) {
    WATCH.with_borrow_mut(|watch| {
        if let Some(watch) = watch {
            watch.turn(&turn());
        }
    });
}

/// `parked` is the hold of an owner that runs as a unit: it returns only with the process's end.
pub(crate) fn parked() -> Box<dyn FnMut()> {
    Box::new(|| {
        loop {
            std::thread::park();
        }
    })
}

/// The earlier start a tenure stands behind, with the device byte ranges that start's record names.
struct Earlier {
    ordinal: u64,
    ranges: Vec<Range<u64>>,
}

/// The watch of one gated tenure. It counts the acts the wire took and the owner acknowledged, answers a
/// command's ask with the owner's record, beside a held instant holds the owner at that instant, and beside a pass
/// instant lets a pass go for an ask and records its hold.
pub(crate) struct Watch {
    base: Base,
    ordinal: u64,
    keys: u64,
    instant: Option<Instant>,
    earlier: Option<Earlier>,
    /// The watch's part of a pass instant, in a tenure that stands behind no earlier start.
    pass: Option<Pass>,
    park: Box<dyn FnMut()>,
    taken: u64,
    /// The journal end sampled on the turn of each acknowledgment, in the acknowledgments' order.
    ends: Vec<u64>,
    /// The holders of the held extents, and the lens's count of unlisted slots, when the act in flight was taken
    /// under an armed held instant.
    before: Option<(HashSet<AllocationId>, u64)>,
    looked_us: u64,
    answered: u64,
    /// The number of the last ask whose want is done; its answer may still be owed.
    done: u64,
    parked: bool,
    /// Whether the watch told a refusal of its own records; it tells the first alone.
    refused: bool,
    extents: Vec<HeldExtent>,
    facts: Vec<SlotFact>,
}

impl Watch {
    /// `of` builds the watch of start `ordinal` over a pattern of `keys` keys. Where [`earlier`] finds a start the
    /// tenure stands behind, the watch arms no hold, of a held instant or of a pass instant, and reads that start's
    /// record for the ranges it names. `park` runs once, behind the record of a hold at a held instant.
    ///
    /// # Errors
    ///
    /// `of` returns [`earlier`]'s error and the refusal of the earlier start's record.
    pub(crate) fn of(
        dir: &Path,
        base: &Base,
        (ordinal, keys): (u64, u64),
        instant: Option<Instant>,
        park: Box<dyn FnMut()>,
    ) -> Result<Self, String> {
        let earlier = match earlier(dir, base, ordinal)? {
            None => None,
            Some((before, _)) => {
                let named = Record::read(dir, base, before)?.map(|record| record.ranges);
                let ranges = named.unwrap_or_default();
                Some(Earlier {
                    ordinal: before,
                    ranges: ranges.iter().map(|[start, end]| *start..*end).collect(),
                })
            }
        };
        Ok(Self {
            base: Base {
                launch: None,
                ..base.clone()
            },
            ordinal,
            keys,
            instant,
            pass: Pass::of(instant).filter(|_| earlier.is_none()),
            earlier,
            park,
            taken: 0,
            ends: Vec::new(),
            before: None,
            looked_us: 0,
            answered: 0,
            done: 0,
            parked: false,
            refused: false,
            extents: Vec::new(),
            facts: Vec::new(),
        })
    }

    /// A held instant is armed once the tenure acknowledged half of the pattern's first fills, in a tenure that
    /// stands behind no earlier start.
    pub(super) fn armed(&self, acked: u64) -> bool {
        self.instant.is_some_and(Instant::held) && self.earlier.is_none() && acked >= self.keys / 2
    }

    fn turn(&mut self, turn: &Turn<'_>) {
        if self.parked {
            return;
        }
        self.taken(turn);
        self.acknowledged(turn);
        if !self.hold(turn) {
            self.passing(turn);
            self.asked(turn);
        }
    }

    /// Under a pass instant, each turn follows an invalidation in flight to the turn its removal's record enters
    /// the journal, and publishes the record of a hold at the instant's stage once. The owner's turn goes on.
    fn passing(&mut self, turn: &Turn<'_>) {
        let Some(pass) = self.pass.as_mut() else {
            return;
        };
        pass.follow(turn.acts, || {
            let read = turn.storage.with_suffix(|log| (log.next_seq(), end(log)));
            read.ok()
        });
        if !pass.turn() {
            return;
        }
        let word = pass.armed().word();
        let Some((journal, _)) = journal(turn.storage) else {
            return;
        };
        if self.published(turn, word, journal, self.last_answered())
            && let Some(pass) = self.pass.as_mut()
        {
            pass.recorded();
        }
    }

    /// The number of the last ask the watch answered; `None` where it answered none.
    fn last_answered(&self) -> Option<u64> {
        (self.answered > 0).then_some(self.answered)
    }

    /// On the turn the wire takes an act, ahead of the act's first frame, an armed watch copies the holder of
    /// every held extent.
    fn taken(&mut self, turn: &Turn<'_>) {
        if turn.acts.taken == self.taken {
            return;
        }
        self.taken = turn.acts.taken;
        self.before = None;
        if !self.armed(turn.acts.acked) {
            return;
        }
        if let Ok(unlisted) = turn.storage.held_extents_into(&mut self.extents) {
            let holders = self.extents.iter().map(|extent| extent.holder).collect();
            self.before = Some((holders, unlisted));
        }
    }

    /// Each acknowledgment takes the journal end of its turn: the head, and one block past it where the open
    /// block holds a record. The act's journal record lies below that end, whether its block is sealed or open.
    /// Where the turn's try of the capture mutex fails, the acknowledgment takes the end of the first later turn
    /// whose try succeeds, which is no earlier an end.
    fn acknowledged(&mut self, turn: &Turn<'_>) {
        let acked = usize::try_from(turn.acts.acked).unwrap_or(usize::MAX);
        if self.ends.len() >= acked {
            return;
        }
        if let Ok(end) = turn.storage.with_suffix(|log| end(log)) {
            self.ends.resize(acked, end);
        }
    }

    /// `hold` publishes the record and parks at the end of the first turn of an armed watch on which the
    /// instant's device operation is outstanding. It takes one try of the capture mutex on such a turn, and none
    /// on a turn whose report reads no operation of the instant's kind outstanding.
    fn hold(&mut self, turn: &Turn<'_>) -> bool {
        let armed = self.armed(turn.acts.acked);
        let Some(instant) = self.instant.filter(|_| armed) else {
            return false;
        };
        let outstanding = Outstanding::of(&turn.report, turn.table_commands);
        if outstanding.of_kind(instant).is_none_or(|count| count == 0) {
            return false;
        }
        let Some((journal, pending)) = journal(turn.storage) else {
            return false;
        };
        let write_outstanding = journal.persisted < journal.head && !pending;
        if instant == Instant::SuffixWrite && !write_outstanding {
            return false;
        }
        if !self.published(turn, instant.word(), journal, self.last_answered()) {
            return false;
        }
        self.parked = true;
        (self.park)();
        true
    }

    /// `refusal` tells the first refusal of one of the watch's own records and keeps silent on each later one.
    fn refusal(&mut self, why: &str) {
        if !std::mem::replace(&mut self.refused, true) {
            told(format_args!("{why}"));
        }
    }

    /// `asked` looks for an ask at most once in `ASK_PERIOD_US`. For one whose number is above the last it
    /// answered it does what the ask wants, once, and then answers it with the record. An ask for a pass that
    /// cannot be let go yet stands unanswered until a later look.
    fn asked(&mut self, turn: &Turn<'_>) {
        if turn.now_us.saturating_sub(self.looked_us) < ASK_PERIOD_US {
            return;
        }
        self.looked_us = turn.now_us;
        let ask: Option<Ask> = match recorded(turn.dir, "ask", self.ordinal, &self.base) {
            Ok(ask) => ask,
            Err(why) => return self.refusal(&why),
        };
        let Some(ask) = ask.filter(|ask| ask.ask > self.answered) else {
            return;
        };
        if ask.ask > self.done {
            let wanted =
                (self.pass.as_mut()).is_none_or(|pass| pass.wanted(ask.want, || named(turn)));
            if !wanted {
                return;
            }
            self.done = ask.ask;
        }
        let Some((journal, _)) = journal(turn.storage) else {
            // The next turn looks again: the ask stands unanswered.
            self.looked_us = 0;
            return;
        };
        if self.published(turn, ASKED, journal, Some(ask.ask)) {
            self.answered = ask.ask;
        }
    }

    fn published(
        &mut self,
        turn: &Turn<'_>,
        word: &str,
        journal: Journal,
        ask: Option<u64>,
    ) -> bool {
        let (ranges, unlisted_rise) = self.unpublished(turn);
        let reuse = self.reuse(turn);
        let pass = self.pass.as_ref();
        let record = Record {
            form: FORM,
            run: self.base.run.clone(),
            cycle: self.base.cycle,
            ordinal: self.ordinal,
            instant: word.to_owned(),
            ask,
            session: turn.session,
            outstanding: Outstanding::of(&turn.report, turn.table_commands),
            journal,
            acked: turn.acts.acked,
            owed: owed(&self.ends, journal.persisted),
            in_flight: turn.acts.flight.map(|request| Flight {
                op: request.op.word().to_owned(),
                key: request.key,
                version: request.version,
            }),
            ranges,
            unlisted_rise,
            reuse,
            pass: pass.map(|pass| pass.passing(named(turn))),
            removal: pass.and_then(|pass| pass.removal(journal.persisted)),
        };
        let name = record_name("instant", self.ordinal);
        match (turn.publish)(&name, line(&record).as_bytes()) {
            Ok(()) => true,
            Err(error) => {
                self.refusal(&format!("{name}: {:?}", error.kind()));
                false
            }
        }
    }

    /// The ranges of the fill in flight that is not yet published, and the rise of the unlisted count over it.
    fn unpublished(&mut self, turn: &Turn<'_>) -> (Vec<[u64; 2]>, u64) {
        let filling = (turn.acts.flight).is_some_and(|request| request.op == Op::Fill);
        let Some((before, unlisted)) = self.before.as_ref().filter(|_| filling) else {
            return (Vec::new(), 0);
        };
        let listed = turn.storage.held_extents_into(&mut self.extents);
        let (Ok(now), Ok(())) = (listed, turn.storage.slot_facts_into(&mut self.facts)) else {
            return (Vec::new(), 0);
        };
        let facts = &self.facts;
        let resident = |holder: &AllocationId| {
            (facts.get(holder.slot_index())).is_some_and(|fact| fact.resident)
        };
        let ranges = (self.extents.iter())
            .filter(|extent| !before.contains(&extent.holder) && !resident(&extent.holder))
            .map(|extent| [extent.bytes.start, extent.bytes.end])
            .collect();
        (ranges, now.saturating_sub(*unlisted))
    }

    /// The earlier start's ranges and those of them covered by the slots that became resident in this tenure.
    fn reuse(&mut self, turn: &Turn<'_>) -> Option<Reuse> {
        let earlier = self.earlier.as_ref()?;
        let mut own: Vec<Range<u64>> = Vec::new();
        if turn.storage.slot_facts_into(&mut self.facts).is_ok() {
            let resident = (self.facts.iter())
                .filter(|fact| fact.resident && fact.session == turn.session)
                .filter_map(SlotFact::media);
            own.extend(resident.map(|bytes| bytes.start as u64..bytes.end as u64));
            own.sort_by_key(|bytes| bytes.start);
        }
        let covered = earlier.ranges.iter().filter(|range| under(range, &own));
        Some(Reuse {
            earlier: earlier.ordinal,
            ranges: earlier.ranges.len() as u64,
            covered: covered.count() as u64,
        })
    }
}

/// The checkpoint of the turn's tenure that the owner's view of the shard record names.
fn named(turn: &Turn<'_>) -> Option<Checkpoint> {
    let own = |named: &NamedCheckpoint| named.session == turn.session;
    (turn.named)().filter(own).map(Checkpoint::from)
}

/// The journal's end: the head, and one block past it where the open block holds a record. Every record the log
/// holds lies below it. Both words are of one borrow of the log.
pub(super) fn end(log: &SuffixLog) -> u64 {
    log.head() + u64::from(log.queued().1 > 0)
}

/// The count of `ends` at or below `persisted`, the LSN below which every block is written: the acts whose
/// journal records are written whole.
pub(super) fn owed(ends: &[u64], persisted: u64) -> u64 {
    ends.iter().filter(|end| **end <= persisted).count() as u64
}

/// `journal` reads the journal's words, and whether a sealed block waits for its write, under one try of the
/// capture mutex. `None` where the try finds the mutex held or the storage closed.
fn journal(storage: &Storage<TestPlatform>) -> Option<(Journal, bool)> {
    let read = storage.with_suffix(|log| {
        let words = Journal {
            certified: log.recorded().certified,
            persisted: log.durable(),
            head: log.head(),
        };
        (words, log.pending())
    });
    read.ok()
}

/// Whether every byte of `range` lies inside one of `sorted`, ranges in the order of their starts.
fn under(range: &Range<u64>, sorted: &[Range<u64>]) -> bool {
    let mut at = range.start;
    for own in sorted {
        if own.start > at || at >= range.end {
            break;
        }
        at = at.max(own.end);
    }
    at >= range.end
}
