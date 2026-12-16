//! A crash exercise names the instant of its kill. The gated `start` takes the instant's word, the owner holds at a
//! held instant with device writes outstanding, and the owner states what stood at that turn in a record of its own.
//!
//! Invariants:
//!
//! - WORD-ADMITTED: an instant is one of the four words of [`Instant`]; an empty word is no instant, and another
//!   word is refused ahead of any launch.
//! - UNARMED-FREE: the serving turn calls [`turned`] once, which reads [`WATCH`]. The thread-local holds nothing
//!   unless [`watching`] installed a watch on the owner's thread, and the call then builds no view and reads no
//!   counter.
//! - RECORD-BEFORE-PARK: a hold parks the owner's thread only behind a published record of its turn.
//! - HOLD-OBSERVES: a watch reads the volume's report, the journal's words and the lenses, and a watch that keeps
//!   the counts of a `late` tenure also reads the read gate of the owner's serving authority once a turn. It
//!   submits no command, completes none and changes no slot.
//! - EARLIER-ARMS-NOTHING: a start behind an earlier accepted open of its cycle arms no hold; its owner states the
//!   reuse of the earlier start's recorded ranges.

use std::cell::{Cell, RefCell};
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
use super::late::{self, Keeping, Late};
use super::ops::Acts;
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

/// The instant of a cycle's kill. The two held instants park the owner; `Streaming` and `Late` leave it serving.
/// A record holds an instant as its word.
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
    /// The cycle's kill stands behind a delay on the volume: the owner counts the commands whose terminal came
    /// later than its I/O timeout, and the tenure holds one round of `reuse` behind the pattern.
    Late,
}

impl Instant {
    pub(crate) fn parse(word: &str) -> Option<Self> {
        [
            Self::PayloadWrite,
            Self::SuffixWrite,
            Self::Streaming,
            Self::Late,
        ]
        .into_iter()
        .find(|instant| instant.word() == word)
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::PayloadWrite => "payload-write-outstanding",
            Self::SuffixWrite => "suffix-write-outstanding",
            Self::Streaming => "streaming",
            Self::Late => "late",
        }
    }

    pub(crate) fn held(self) -> bool {
        matches!(self, Self::PayloadWrite | Self::SuffixWrite)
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

/// What a gated command is given of its cycle's crash: the instant, the stream's rounds and pace, and, for a
/// `start` and its owner, the driver's I/O timeout where the variable of [`late::TIMEOUT`] sets one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Given {
    pub(crate) instant: Option<Instant>,
    pub(crate) rounds: u64,
    pub(crate) pace_ms: u64,
    pub(crate) timeout_us: Option<u64>,
}

impl Default for Given {
    fn default() -> Self {
        Self {
            instant: None,
            rounds: DEFAULT_ROUNDS,
            pace_ms: DEFAULT_PACE_MS,
            timeout_us: None,
        }
    }
}

impl Given {
    /// `read` takes the instant and the stream's two variables, as `fill` reads them; `reuse` and `check` read
    /// the start's armed record in their place. An
    /// unset or empty variable takes its default: no instant, `DEFAULT_ROUNDS` and `DEFAULT_PACE_MS`. It reads
    /// no timeout: a `start` and its owner take theirs through [`Given::launching`].
    ///
    /// # Errors
    ///
    /// `read` returns the variable's name for an instant of another word than the four, for text that is no whole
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
            timeout_us: None,
        })
    }

    /// `launching` is what a `start` and its owner are given: what [`Given::read`] takes, with the timeout of
    /// [`late::TIMEOUT`], held to [`Given::launched`]'s rule. No other command reads the timeout.
    ///
    /// # Errors
    ///
    /// `launching` returns [`Given::read`]'s refusal, [`late::timeout`]'s and [`Given::launched`]'s.
    pub(crate) fn launching(var: Var<'_>) -> Result<Self, String> {
        let given = Self::read(var)?;
        Self {
            timeout_us: late::timeout(var)?,
            ..given
        }
        .launched()
    }

    /// The refusal of a tenure that was given `late` and no timeout: it names the timeout's variable.
    pub(crate) fn untimed() -> String {
        format!(
            "{}: the instant late counts against this timeout",
            late::TIMEOUT
        )
    }

    /// `launched` holds what a `start` and its owner are given to the one rule between the instant and the
    /// timeout, and hands it back: a tenure that was given `late` counts against the timeout of
    /// [`late::TIMEOUT`], so that variable is set.
    ///
    /// # Errors
    ///
    /// `launched` returns [`Given::untimed`] where the instant is `late` and no timeout is given.
    pub(crate) fn launched(self) -> Result<Self, String> {
        match (self.instant, self.timeout_us) {
            (Some(Instant::Late), None) => Err(Self::untimed()),
            _ => Ok(self),
        }
    }

    /// `passed` is what `start` hands its owner's unit: the instant's word, beside `streaming` the stream's
    /// rounds, which size the tenure, and its pace, and the timeout where one is given.
    pub(crate) fn passed(&self) -> Vec<(String, String)> {
        let mut passed = Vec::new();
        if let Some(instant) = self.instant {
            passed.push((Reader::name(INSTANT), instant.word().to_owned()));
        }
        if self.instant == Some(Instant::Streaming) {
            passed.push((Reader::name(ROUNDS), self.rounds.to_string()));
            passed.push((Reader::name(PACE), self.pace_ms.to_string()));
        }
        if let Some(timeout_us) = self.timeout_us {
            passed.push((late::TIMEOUT.to_owned(), timeout_us.to_string()));
        }
        passed
    }

    /// The full names of the four variables, which a unit unsets where `start` passes none.
    pub(crate) fn names() -> Vec<String> {
        let mut names = [INSTANT, ROUNDS, PACE].map(Reader::name).to_vec();
        names.push(late::TIMEOUT.to_owned());
        names
    }

    /// The refills a tenure of this instant holds behind `acts`: `rounds` for each key that [`refilled`] counts
    /// beside `streaming`, one for each such key beside `late`, which is one round of `reuse`, and 0 beside every
    /// other instant. `None` where the count passes `u64`.
    pub(crate) fn refills(&self, acts: &Pattern) -> Option<u64> {
        match self.instant {
            Some(Instant::Streaming) => self.rounds.checked_mul(refilled(acts)),
            Some(Instant::Late) => Some(refilled(acts)),
            _ => Some(0),
        }
    }
}

/// `refilled` counts the keys whose last row of the pattern is a fill: one round of a stream refills each once,
/// and so does the one round of `reuse` that a tenure given `late` holds.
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

/// A command's ask for the owner's record, `cell-ask.<ordinal>`. The owner's answer states the ask's number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    ask: u64,
}

/// `ask` publishes an ask for the owner of start `ordinal`, numbered one above the ask that stands, and returns its
/// number. The owner answers an ask whose number is above the last it answered, so a command that asks behind
/// another's asks is answered too.
///
/// # Errors
///
/// `ask` returns the refusal of the standing ask and the failure of the publication.
pub(crate) fn ask(dir: &Path, base: &Base, ordinal: u64) -> Result<u64, String> {
    let name = record_name("ask", ordinal);
    let standing: Option<Ask> = recorded(dir, "ask", ordinal, base)?;
    let ask = Ask {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal,
        ask: standing.map_or(0, |ask| ask.ask) + 1,
    };
    state::publish(dir, &name, line(&ask).as_bytes())
        .map_err(|error| format!("{name}: {:?}", error.kind()))?;
    Ok(ask.ask)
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

    /// The operations outstanding of the kind `instant` holds at; `None` for `streaming` and `late`, which hold
    /// at none.
    pub(crate) fn of_kind(&self, instant: Instant) -> Option<u64> {
        match instant {
            Instant::PayloadWrite => Some(self.payload_writes),
            Instant::SuffixWrite => Some(self.metadata_commands),
            Instant::Streaming | Instant::Late => None,
        }
    }

    /// The three counts together: 0 where the record names no device operation outstanding.
    pub(crate) fn total(&self) -> u64 {
        (self.payload_writes)
            .saturating_add(self.metadata_commands)
            .saturating_add(self.table_commands)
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
/// count of unlisted slots over that fill, 0 where the count fell. `late` stands in the record of a tenure that
/// was given `late`, and in no other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    /// The held instant's word, or [`ASKED`].
    pub(crate) instant: String,
    /// The number of the ask the record answers; null at a hold.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) late: Option<Late>,
}

impl Record {
    /// `read` returns the owner's record of start `ordinal`, as [`recorded`] reads it.
    pub(crate) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        recorded(dir, "instant", ordinal, base)
    }
}

/// What one serving turn shows its watch: the turn clock's reading, the wire's acts, the volume's report and the
/// command table's outstanding commands, the storage whose journal and lenses the watch reads, the tenure's
/// session, the directory and the publisher of the tenure's records, and `refused`, which reads whether the read
/// gate of the owner's serving authority refuses at a reading of the serving clock it takes. A watch that keeps
/// no counts never calls `refused`.
pub(super) struct Turn<'t> {
    pub(super) now_us: u64,
    pub(super) acts: Acts,
    pub(super) report: VolumeReport,
    pub(super) table_commands: u64,
    pub(super) storage: &'t Storage<TestPlatform>,
    pub(super) session: u64,
    pub(super) dir: &'t Path,
    pub(super) publish: &'t dyn Fn(&str, &[u8]) -> io::Result<()>,
    pub(super) refused: &'t dyn Fn() -> bool,
}

thread_local! {
    /// The watch of the tenure that runs on this thread. It holds nothing unless [`watching`] installed one.
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
    /// Whether the thread's watch is that of a tenure that was given `late`. [`watching`] sets it with the watch
    /// and the drop of [`Watching`] clears it behind the watch it took, so a reader takes no borrow of the watch
    /// and may run inside a turn, and a drop that unwinds with the watch still installed leaves it standing.
    static LATE: Cell<bool> = const { Cell::new(false) };
}

/// `Watching` removes its thread's watch at its drop, on return and on unwind. A drop inside a turn, which
/// borrows the watch, panics ahead of every change: the watch stays installed and [`given_late`] reads as before.
#[must_use = "the thread's watch is removed when this guard drops"]
pub(crate) struct Watching(std::marker::PhantomData<*const ()>);

impl Drop for Watching {
    fn drop(&mut self) {
        WATCH.take();
        LATE.set(false);
    }
}

/// `watching` installs `watch` for the tenure that runs next on the calling thread, which holds no other watch.
pub(crate) fn watching(watch: Watch) -> Watching {
    LATE.set(watch.instant == Some(Instant::Late));
    let standing = WATCH.replace(Some(watch));
    debug_assert!(standing.is_none(), "the thread already holds a watch");
    Watching(std::marker::PhantomData)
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

/// `given_late` reads whether the tenure that runs on the calling thread was given `late`: the thread's watch
/// holds that instant. It reads `false` beside every other instant, beside none and with no watch installed.
/// It takes no borrow of the watch, so a closure that a turn of the watch calls may read it.
pub(super) fn given_late() -> bool {
    LATE.get()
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
/// command's ask with the owner's record, and beside a held instant holds the owner at that instant. Where it
/// keeps the counts of a tenure that was given `late`, it also reads the serving window once a turn and states
/// the counts and the window in each record.
pub(crate) struct Watch {
    base: Base,
    ordinal: u64,
    keys: u64,
    instant: Option<Instant>,
    earlier: Option<Earlier>,
    park: Box<dyn FnMut()>,
    taken: u64,
    /// The journal end sampled on the turn of each acknowledgment, in the acknowledgments' order.
    ends: Vec<u64>,
    /// The holders of the held extents, and the lens's count of unlisted slots, when the act in flight was taken
    /// under an armed held instant.
    before: Option<(HashSet<AllocationId>, u64)>,
    looked_us: u64,
    answered: u64,
    parked: bool,
    /// Whether the watch told a refusal of its own records; it tells the first alone.
    refused: bool,
    /// The counts and the serving window of a tenure that was given `late`.
    late: Option<Keeping>,
    extents: Vec<HeldExtent>,
    facts: Vec<SlotFact>,
}

impl Watch {
    /// `of` builds the watch of start `ordinal` over a pattern of `keys` keys. Where [`earlier`] finds a start the
    /// tenure stands behind, the watch arms no hold and reads that start's record for the ranges it names. `park`
    /// runs once, behind the record of a hold.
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
            earlier,
            park,
            taken: 0,
            ends: Vec::new(),
            before: None,
            looked_us: 0,
            answered: 0,
            parked: false,
            refused: false,
            late: None,
            extents: Vec::new(),
            facts: Vec::new(),
        })
    }

    /// `keeping` has the watch state `kept` in each record it writes, and read the serving window once a turn.
    /// Only the watch of a tenure that was given `late` keeps counts, so the record's member stands beside
    /// that instant alone.
    pub(crate) fn keeping(mut self, kept: Keeping) -> Self {
        debug_assert_eq!(
            self.instant,
            Some(Instant::Late),
            "counts stand beside late"
        );
        self.late = Some(kept);
        self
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
        if let Some(late) = &mut self.late {
            late.sampled((turn.refused)());
        }
        if !self.hold(turn) {
            self.asked(turn);
        }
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
        if !self.published(turn, instant.word(), journal, None) {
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

    /// `asked` looks for an ask at most once in `ASK_PERIOD_US` and answers one whose number is above the last
    /// it answered.
    fn asked(&mut self, turn: &Turn<'_>) {
        if turn.now_us.saturating_sub(self.looked_us) < ASK_PERIOD_US {
            return;
        }
        self.looked_us = turn.now_us;
        let ask: Option<Ask> = match recorded(turn.dir, "ask", self.ordinal, &self.base) {
            Ok(ask) => ask,
            Err(why) => return self.refusal(&why),
        };
        let Some(number) = (ask.map(|ask| ask.ask)).filter(|number| *number > self.answered) else {
            return;
        };
        let Some((journal, _)) = journal(turn.storage) else {
            // The next turn looks again: the ask stands unanswered.
            self.looked_us = 0;
            return;
        };
        if self.published(turn, ASKED, journal, Some(number)) {
            self.answered = number;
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
            late: self.late.as_ref().map(Keeping::stated),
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
