//! A crash exercise names the instant of its kill. The gated `start` takes the instant's word, the owner holds at a
//! held instant with device writes outstanding, and the owner states what stood at that turn in a record of its own.
//! A start that is given `loss` arms no hold: its owner records the device loss it reports, and its end.
//!
//! Invariants:
//!
//! - WORD-ADMITTED: an instant is one of the four words of [`Instant`]; an empty word is no instant, and another
//!   word is refused ahead of any launch.
//! - UNARMED-FREE: the serving turn calls [`turned`] once, which reads [`WATCH`]. The thread-local holds nothing
//!   unless [`watching`] installed a watch on the owner's thread, and the call then builds no view and reads no
//!   counter. An installed watch is handed a [`Turn`] every turn, armed or not: the wire's counts, a copy of the
//!   volume's report and the command table's count. The tenure calls [`exited`] once behind the serving loop's
//!   return and [`stopped`] once at its end; both read the same thread-local and do nothing more where it holds
//!   nothing.
//! - RECORD-BEFORE-PARK: a hold parks the owner's thread behind its attempt to publish the record of its turn,
//!   whether or not the publication succeeded, so no serving turn follows a record of a hold that a reader can
//!   see. A hold parks on no turn of a tenure that is stopping.
//! - HOLD-OBSERVES: a watch reads the volume's report, the journal's words, the lenses and, where it was given
//!   `loss`, the owner's own reading of its device's loss. It submits no command, completes none and changes no
//!   slot. The reading of a loss is `Owner::lost`, whose first true answer withdraws the storage's readiness
//!   attempt; on the turn of the loss the watch's call can be that first answer, ahead of the serving loop's own
//!   reading on the same turn.
//! - EARLIER-ARMS-NOTHING: a start behind an earlier accepted open of its cycle arms no hold; its owner states the
//!   reuse of the earlier start's recorded ranges.
//! - LOSS-ONCE: a watch that was given `loss` samples one turn, the first on which the owner reads its device as
//!   lost. The teardown stops the driver the serving loop returned, or keeps an owner that refused to shut down
//!   and ends with the stop unproven. The tenure publishes [`Lost`] once, behind the serving loop's return and
//!   that teardown, only where that sample and the loop's exit stand. It does so in every tenure that was given
//!   the word, the one behind an earlier start among them, each under its own ordinal. A watch that was given
//!   another word, or none, never calls [`Turn::lost`].

use std::cell::RefCell;
use std::collections::HashSet;
use std::io;
use std::ops::Range;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::super::cell::commands::{Var, told};
use super::super::cell::exercise::{last_start, opening, ordinals, record_name};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::measure::Stopped;
use super::super::cell::ops::Op;
use super::super::cell::owner::{FORM, Opened};
use super::super::cell::pattern::{Fate, Pattern};
use super::super::cell::rules::Opening;
use super::super::cell::state;
use super::ops::Counts;
use crate::storage::lenses::{HeldExtent, SlotFact};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::suffix::SuffixLog;
use crate::storage::{AllocationId, Storage, VolumeReport};

/// The short names of the gated cases' own variables: the instant, the stream's rounds and pace, and the limit of
/// `loss`.
pub(crate) const INSTANT: &str = "INSTANT";
pub(crate) const ROUNDS: &str = "STREAM_ROUNDS";
pub(crate) const PACE: &str = "STREAM_PACE_MS";
pub(crate) const LOSS_LIMIT: &str = "LOSS_LIMIT_S";
/// A stream sends 20 rounds, with 5 ms between two refills, where its variables are unset.
pub(crate) const DEFAULT_ROUNDS: u64 = 20;
pub(crate) const DEFAULT_PACE_MS: u64 = 5;
/// `loss` watches 60 s for the owner's loss record where its variable is unset, and a week at most, the bound of
/// the cell's own limit.
pub(crate) const DEFAULT_LOSS_LIMIT_S: u64 = 60;
pub(crate) const MAX_LOSS_LIMIT_S: u64 = 604_800;
/// The longest pace of a stream, in milliseconds: a fill sleeps one pace behind each refill, and that sleep is the
/// longest a kill waits on the fill's hold of the ledger.
pub(crate) const MAX_PACE_MS: u64 = 60_000;
/// The owner looks for an ask at the end of a turn, at most once in this many microseconds of the turn clock.
pub(crate) const ASK_PERIOD_US: u64 = 10_000;
/// The word of a record that answers an ask.
pub(crate) const ASKED: &str = "asked";

/// The instant of a cycle's kill, or `Loss` for a cycle whose device is lost while its owner serves. The two held
/// instants park the owner; `Streaming` and `Loss` leave it serving. A record holds an instant as its word.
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
    /// The owner records the device loss it reports: what stood at the turn of the loss, the serving loop's exit
    /// and the outcome of the tenure's stop.
    Loss,
}

impl Instant {
    const ALL: [Self; 4] = [
        Self::PayloadWrite,
        Self::SuffixWrite,
        Self::Streaming,
        Self::Loss,
    ];

    pub(crate) fn parse(word: &str) -> Option<Self> {
        (Self::ALL.into_iter()).find(|instant| instant.word() == word)
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::PayloadWrite => "payload-write-outstanding",
            Self::SuffixWrite => "suffix-write-outstanding",
            Self::Streaming => "streaming",
            Self::Loss => "loss",
        }
    }

    pub(crate) fn held(self) -> bool {
        matches!(self, Self::PayloadWrite | Self::SuffixWrite)
    }

    /// Whether a fill relays the owner's record of this instant: at a held instant and beside `streaming`. A fill
    /// that is given `loss` relays nothing and ends as a fill with no instant does.
    pub(crate) fn relayed(self) -> bool {
        match self {
            Self::PayloadWrite | Self::SuffixWrite | Self::Streaming => true,
            Self::Loss => false,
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

/// The refusal of a variable of the gated cases: its name, and the values it admits.
fn admits(short: &str, values: &str) -> String {
    format!("{}: it admits {values}", Reader::name(short))
}

impl Given {
    /// `read` takes the instant, and beside `streaming` the stream's two variables. An unset or empty variable takes
    /// its default: no instant, `DEFAULT_ROUNDS` and `DEFAULT_PACE_MS`. Beside a held instant or none the stream's
    /// variables are not read, and the stream holds its defaults.
    ///
    /// # Errors
    ///
    /// `read` returns the variable's name with the values it admits: for an instant of another word than the
    /// four, and beside `streaming` for text that is no whole number, for 0 rounds and for a pace above
    /// `MAX_PACE_MS`. A value that is not UTF-8 returns the name alone.
    pub(crate) fn read(var: Var<'_>) -> Result<Self, String> {
        let reader = Reader(var);
        let instant = match set(&reader, INSTANT)? {
            None => None,
            Some(word) => Some(Instant::parse(&word).ok_or_else(|| {
                let words = Instant::ALL.map(Instant::word).join(", ");
                admits(INSTANT, &format!("one of {words}"))
            })?),
        };
        if instant != Some(Instant::Streaming) {
            return Ok(Self {
                instant,
                ..Self::default()
            });
        }
        let rounds = number_or(&reader, ROUNDS, DEFAULT_ROUNDS, "a whole number above 0")?;
        let paces = format!("a whole number of at most {MAX_PACE_MS}");
        let pace_ms = number_or(&reader, PACE, DEFAULT_PACE_MS, &paces)?;
        if rounds == 0 {
            return Err(admits(ROUNDS, "a whole number above 0"));
        }
        if pace_ms > MAX_PACE_MS {
            return Err(admits(PACE, &paces));
        }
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

    /// The rounds of the stream that sizes the tenure: `rounds` beside `streaming`, and 0 beside every other
    /// instant.
    pub(crate) fn streamed(&self) -> u64 {
        match self.instant {
            Some(Instant::Streaming) => self.rounds,
            _ => 0,
        }
    }

    /// The refills a stream of this instant sends behind `acts`: `rounds` for each key that [`refilled`] counts
    /// beside `streaming`, and 0 beside every other instant. `None` where the count passes `u64`.
    pub(crate) fn refills(&self, acts: &Pattern) -> Option<u64> {
        self.streamed().checked_mul(refilled(acts))
    }
}

/// `refilled` counts the keys whose last row of the pattern is a fill: one round of a stream refills each once.
pub(crate) fn refilled(acts: &Pattern) -> u64 {
    let filled = |key: &u64| acts.fate(*key) != Fate::Invalidated;
    (0..acts.keys).filter(filled).count() as u64
}

/// The text of the variable `short`, and `None` where the variable is unset or empty.
fn set(reader: &Reader<'_>, short: &str) -> Result<Option<String>, String> {
    Ok(reader.set(short)?.filter(|text| !text.is_empty()))
}

/// The whole number of the variable `short`, and `unset` where the variable is unset or empty.
///
/// # Errors
///
/// `number_or` returns the variable's name with `values`, the values it admits, for text that is no whole number.
fn number_or(reader: &Reader<'_>, short: &str, unset: u64, values: &str) -> Result<u64, String> {
    match set(reader, short)? {
        None => Ok(unset),
        Some(_) => reader.number(short).map_err(|_| admits(short, values)),
    }
}

/// `loss_limit_s` reads how many seconds `loss` watches for the owner's loss record: `DEFAULT_LOSS_LIMIT_S` where
/// its variable is unset or empty.
///
/// # Errors
///
/// `loss_limit_s` returns the variable's name with the values it admits for text that is no whole number, for 0
/// and for a number above `MAX_LOSS_LIMIT_S`.
pub(crate) fn loss_limit_s(var: Var<'_>) -> Result<u64, String> {
    let limits = format!("a whole number from 1 to {MAX_LOSS_LIMIT_S}");
    let limit_s = number_or(&Reader(var), LOSS_LIMIT, DEFAULT_LOSS_LIMIT_S, &limits)?;
    match (1..=MAX_LOSS_LIMIT_S).contains(&limit_s) {
        true => Ok(limit_s),
        false => Err(admits(LOSS_LIMIT, &limits)),
    }
}

/// `recorded` reads the record `cell-<kind>.<ordinal>` of `base`'s run and cycle. It returns `None` where no entry
/// stands at that name. A record's text is the one line that [`line`] renders of it, as the cell's reader of a
/// gated start's record holds a record to its own rendering.
///
/// # Errors
///
/// `recorded` returns an error that names the record and none of its text: for an entry it cannot read, for text
/// that is no JSON object, for a record of another form, run, cycle or ordinal, for one that lacks a member of `T`
/// or holds one outside it, and for text that is another than `line`'s rendering of the record read (padded or
/// on several lines, a member twice, members in another order, an absent member that reads as none).
pub(crate) fn recorded<T: DeserializeOwned + Serialize>(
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
    let unformed = || format!("{name} is no record");
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|_| unformed())?;
    let own = value["form"].as_u64() == Some(FORM)
        && value["ordinal"].as_u64() == Some(ordinal)
        && value["run"].as_str() == Some(&base.run)
        && value["cycle"].as_u64() == Some(base.cycle);
    if !own {
        return Err(format!("{name} is of another form, run, cycle or ordinal"));
    }
    let record: T = serde_json::from_value(value)
        .map_err(|_| format!("{name} holds other members than its kind's"))?;
    if line(&record) != text {
        return Err(unformed());
    }
    Ok(Some(record))
}

/// A record's text: its members in the order of the type, on one line.
pub(crate) fn line(record: &impl Serialize) -> String {
    let mut line = serde_json::to_string(record).unwrap_or_default();
    line.push('\n');
    line
}

/// `earlier` finds the start that `ordinal` stands behind: the latest start below it whose open record reads warm
/// or cold, with that record. Such a start ran a tenure of the cycle, so the start behind it arms no hold. It reads
/// the open records the directory lists, so its cost follows the directory's bounded entries and not the ordinal.
///
/// # Errors
///
/// `earlier` returns the failure of the directory's scan and the refusal of an open record below `ordinal` that
/// the cell's reader refuses.
pub(crate) fn earlier(
    dir: &Path,
    base: &Base,
    ordinal: u64,
) -> Result<Option<(u64, Opening)>, String> {
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let mut opens =
        ordinals(dir, "open").map_err(|error| format!("the open records: {:?}", error.kind()))?;
    opens.retain(|before| *before < ordinal);
    opens.sort_unstable();
    for before in opens.into_iter().rev() {
        if let Some((opening, _)) = opening(dir, before, &any_launch)?
            && opening.open != Opened::Refused
        {
            return Ok(Some((before, opening)));
        }
    }
    Ok(None)
}

/// `same_stream` holds the start that comes next in `dir` to the stream of the start it stands behind. It accepts
/// `given` where [`earlier`] finds no such start, and where `given` streams the rounds that start's armed record
/// states: none where that start holds no armed record or the record of a held instant. It compares the rounds
/// alone: they size a tenure, and a held word and a pace size none.
///
/// # Errors
///
/// `same_stream` returns the failure of the start history's scan, [`earlier`]'s error, [`Armed::read`]'s refusal
/// of the earlier start's record, and for another stream a refusal that names the instant's and the rounds'
/// variables, the earlier start and both streams.
pub(crate) fn same_stream(dir: &Path, base: &Base, given: &Given) -> Result<(), String> {
    let last = last_start(dir).map_err(|error| format!("the start history: {:?}", error.kind()))?;
    let Some((before, _)) = earlier(dir, base, last.saturating_add(1))? else {
        return Ok(());
    };
    let armed = Armed::read(dir, base, before)?.and_then(|armed| armed.rounds);
    let (armed, given) = (armed.unwrap_or(0), given.streamed());
    if armed == given {
        return Ok(());
    }
    let worded = |rounds: u64| match rounds {
        0 => "no stream".to_owned(),
        _ => format!("stream rounds {rounds}"),
    };
    Err(format!(
        "{}, {}: start {before} of the cycle was armed with {}, and a start behind it takes the same: it is \
         given {}",
        Reader::name(INSTANT),
        Reader::name(ROUNDS),
        worded(armed),
        worded(given)
    ))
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
    /// The record of start `ordinal` that was given `given`; `None` for a start that was given no instant.
    pub(crate) fn of((base, ordinal): (&Base, u64), given: &Given) -> Option<Self> {
        let instant = given.instant?;
        let streaming = instant == Instant::Streaming;
        Some(Self {
            form: FORM,
            run: base.run.clone(),
            cycle: base.cycle,
            ordinal,
            instant,
            rounds: streaming.then_some(given.rounds),
            pace_ms: streaming.then_some(given.pace_ms),
        })
    }

    /// `read` returns the armed record of start `ordinal`, as [`recorded`] reads it, and `None` where no armed
    /// record stands: the start was given no instant, its launch returned another status than 0, or the start
    /// could not publish the record.
    ///
    /// # Errors
    ///
    /// `read` returns [`recorded`]'s error, and an error for a record that [`Armed::of`] cannot have written:
    /// `streaming` with no rounds, 0 rounds or no pace, and a held instant with either.
    pub(crate) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        let armed: Option<Self> = recorded(dir, "armed", ordinal, base)?;
        let whole = |armed: &Self| match armed.instant {
            Instant::Streaming => {
                armed.rounds.is_some_and(|rounds| rounds > 0) && armed.pace_ms.is_some()
            }
            _ => armed.rounds.is_none() && armed.pace_ms.is_none(),
        };
        match armed {
            Some(armed) if !whole(&armed) => Err(format!(
                "{} states a stream that its instant does not hold",
                record_name("armed", ordinal)
            )),
            armed => Ok(armed),
        }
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

/// `ask` publishes an ask for the owner of start `ordinal` and returns its number: one above the higher of the ask
/// that stands and the ask that the owner's record answers. The owner answers an ask whose number is above the
/// last it answered, so a command that asks behind another's asks is answered too, and a number that a record
/// already answers is not given again where the ask's entry is gone.
///
/// One command asks a start at a time. `ask` takes no lock between its read and its publication: two commands
/// that ask one start together can publish one number, and the later ask replaces the earlier.
///
/// # Errors
///
/// `ask` returns the refusal of the standing ask and of the owner's record, an error where the number cannot
/// rise, which leaves the standing ask as it is, and the failure of the publication.
pub(crate) fn ask(dir: &Path, base: &Base, ordinal: u64) -> Result<u64, String> {
    let name = record_name("ask", ordinal);
    let standing: Option<Ask> = recorded(dir, "ask", ordinal, base)?;
    let answered = Record::read(dir, base, ordinal)?.and_then(|record| record.ask);
    let last = standing.map_or(0, |ask| ask.ask).max(answered.unwrap_or(0));
    let number =
        (last.checked_add(1)).ok_or_else(|| format!("{name}: no ask is numbered above {last}"))?;
    let ask = Ask {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal,
        ask: number,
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

    /// The operations outstanding of the kind `instant` holds at; `None` for `streaming` and `loss`, which hold at
    /// none.
    pub(crate) fn of_kind(&self, instant: Instant) -> Option<u64> {
        match instant {
            Instant::PayloadWrite => Some(self.payload_writes),
            Instant::SuffixWrite => Some(self.metadata_commands),
            Instant::Streaming | Instant::Loss => None,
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
    /// The ordinal of the earlier start whose record named the ranges.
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
/// count of unlisted slots over that fill, 0 where the count fell.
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
    /// The count of acts the owner acknowledged in this tenure. It is a count of the owner's wire: of the
    /// acknowledgments the owner sent, in the order it sent them, whatever a client read of them.
    pub(crate) acked: u64,
    /// The count of those acts that are owed, as the record's text defines it. It is a count of the owner's wire
    /// too: of acknowledgments the owner sent, and of no row a client wrote.
    pub(crate) owed: u64,
    pub(crate) in_flight: Option<Flight>,
    /// Each pair is a range `[start, end)` in bytes from the device's first byte, the volume's metadata region
    /// included.
    pub(crate) ranges: Vec<[u64; 2]>,
    pub(crate) unlisted_rise: u64,
    pub(crate) reuse: Option<Reuse>,
}

impl Record {
    /// `read` returns the owner's record of start `ordinal`, as [`recorded`] reads it.
    ///
    /// # Errors
    ///
    /// `read` returns [`recorded`]'s error, and an error for a record whose word and ask do not pair: an answer
    /// states [`ASKED`] with its ask's number, and a hold states a held instant's word with no number.
    pub(crate) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        let record: Option<Self> = recorded(dir, "instant", ordinal, base)?;
        let paired = |record: &Self| match record.ask {
            Some(_) => record.instant == ASKED,
            None => Instant::parse(&record.instant).is_some_and(Instant::held),
        };
        match record {
            Some(record) if !paired(&record) => Err(format!(
                "{} states a word that its ask's number does not pair with",
                record_name("instant", ordinal)
            )),
            record => Ok(record),
        }
    }
}

/// The outcome of a tenure's stop, in the tenure's own words. `cut` reads null behind a clean stop and else holds
/// the cut's words, the serving loop's cut ahead of the teardown's where both stand; the teardown's cut is the
/// driver's, or the word of an owner that the teardown kept and stopped no driver for. `unproven` tells that the
/// stop is not proven, so the owner parts with its stop mark standing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stop {
    pub(crate) cut: Option<String>,
    pub(crate) unproven: bool,
}

impl Stop {
    pub(crate) fn of(stopped: &Stopped) -> Self {
        let (cut, unproven) = match stopped {
            Stopped::Clean => (None, false),
            Stopped::Unfinished(what) => (Some(what.clone()), false),
            Stopped::Unproven(what) => (Some(what.clone()), true),
        };
        Self { cut, unproven }
    }
}

/// The owner's record `cell-loss.<ordinal>` of a tenure that was given `loss` and read its device as lost.
///
/// `outstanding`, `journal`, `acked` and `owed` are of one turn: the first on which the owner's `lost()` read true,
/// which is the turn the serving loop ends on. If the sample cannot acquire the capture mutex or finds the
/// storage closed, both `journal` and `owed` are null. The turn tries the journal separately for an
/// acknowledgment's end and an ask's answer; either attempt can succeed. The sample counts `owed` as in
/// [`Record`], against that turn's persisted prefix. `exit` is the serving loop's exit in the owner's words, and
/// `stop` the outcome of the tenure's stop behind it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lost {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    /// The word `loss`.
    pub(crate) instant: Instant,
    pub(crate) session: u64,
    pub(crate) outstanding: Outstanding,
    pub(crate) journal: Option<Journal>,
    pub(crate) acked: u64,
    pub(crate) owed: Option<u64>,
    pub(crate) exit: String,
    pub(crate) stop: Stop,
}

impl Lost {
    /// `read` returns the loss record of start `ordinal`, as [`recorded`] reads it.
    ///
    /// # Errors
    ///
    /// `read` returns [`recorded`]'s error, an error for a record whose word is another than `loss`, an error
    /// for one that states one of `journal` and `owed` and not the other, and an error for a record no watch
    /// writes: more owed acts than acknowledged ones, or an unproven stop with no cut.
    pub(crate) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        let record: Option<Self> = recorded(dir, "loss", ordinal, base)?;
        let name = || record_name("loss", ordinal);
        match record {
            Some(record) if record.instant != Instant::Loss => Err(format!(
                "{} names {} and no loss",
                name(),
                record.instant.word()
            )),
            Some(record) if record.journal.is_some() != record.owed.is_some() => Err(format!(
                "{} states one of its journal and its owed acts alone",
                name()
            )),
            Some(record) if record.owed.is_some_and(|owed| owed > record.acked) => Err(format!(
                "{} states more owed acts than acknowledged ones",
                name()
            )),
            Some(record) if record.stop.unproven && record.stop.cut.is_none() => {
                Err(format!("{} states an unproven stop with no cut", name()))
            }
            record => Ok(record),
        }
    }
}

/// What a watch that was given `loss` holds of its tenure's loss: what it read on the turn of the loss and,
/// once the serving loop has returned, that loop's exit in the owner's words.
struct Loss {
    session: u64,
    outstanding: Outstanding,
    /// The journal's words with the count of owed acts; `None` if the sample's own journal read failed.
    journal: Option<(Journal, u64)>,
    acked: u64,
    exit: Option<String>,
}

/// Why the owner writes its record: it holds at a held instant, or it answers the ask of this number.
#[derive(Clone, Copy)]
enum Cause {
    Held(Instant),
    Asked(u64),
}

/// What one serving turn shows its watch: the turn clock's reading, the wire's acts, the volume's report and the
/// command table's outstanding commands, the storage whose journal and lenses the watch reads, the tenure's
/// session, whether the tenure is stopping (the duties' turn chose an exit, the drain is latched, or a stop is
/// requested or raised), whether the turn's serving turn failed, the directory and the publisher of the tenure's
/// records, and `lost`, the owner's reading of whether its device is lost, which a watch calls only where it was
/// given `loss`. The first true answer of that reading withdraws the storage's readiness, as HOLD-OBSERVES
/// states, and the watch's call can be that answer. A serving turn that fails ends the serving loop with the
/// first exit that stands: the owner's own (`host::ended`, the controller event where the device is lost), then
/// the duties', then the fault. On such a turn a watch takes its counts and a loss's sample and neither holds nor
/// answers an ask.
pub(super) struct Turn<'t> {
    pub(super) now_us: u64,
    pub(super) acts: Counts,
    pub(super) report: VolumeReport,
    pub(super) table_commands: u64,
    pub(super) storage: &'t Storage<TestPlatform>,
    pub(super) session: u64,
    pub(super) stopping: bool,
    pub(super) faulted: bool,
    pub(super) dir: &'t Path,
    pub(super) publish: &'t dyn Fn(&str, &[u8]) -> io::Result<()>,
    pub(super) lost: &'t dyn Fn() -> bool,
}

thread_local! {
    /// The watch of the tenure that runs on this thread. It holds nothing unless [`watching`] installed one.
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// `Watching` removes its thread's watch at its drop, on return and on unwind.
#[must_use = "the thread's watch is removed when this guard drops"]
pub(crate) struct Watching(std::marker::PhantomData<*const ()>);

impl Drop for Watching {
    fn drop(&mut self) {
        WATCH.take();
    }
}

/// `watching` installs `watch` for the tenure that runs next on the calling thread, which holds no other watch.
pub(crate) fn watching(watch: Watch) -> Watching {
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

/// `exited` hands the thread's watch the serving loop's exit, in the words `exit` builds, behind that loop's
/// return. It calls `exit` only for a watch that sampled a loss; with no watch installed it reads [`WATCH`] and
/// returns.
pub(super) fn exited(exit: impl FnOnce() -> String) {
    WATCH.with_borrow_mut(|watch| {
        if let Some(loss) = watch.as_mut().and_then(|watch| watch.loss.as_mut()) {
            loss.exit = Some(exit());
        }
    });
}

/// `stopped` tells the thread's watch the outcome of the tenure's stop, behind the tenure's teardown, which stops
/// the driver or keeps an owner that refused to shut down, and a watch that holds a loss's sample and the serving
/// loop's exit then hands `publish` its loss record. With no watch installed it reads [`WATCH`] and returns.
pub(super) fn stopped(stopped: &Stopped, publish: &dyn Fn(&str, &[u8]) -> io::Result<()>) {
    WATCH.with_borrow_mut(|watch| {
        if let Some(watch) = watch {
            watch.stopped(stopped, publish);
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
/// command's ask with the owner's record, beside a held instant holds the owner at that instant, and beside
/// `loss` keeps what stood on the turn of the device's loss for the tenure's loss record.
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
    /// What the watch holds of its tenure's loss, from the turn of the loss until the record's publication.
    loss: Option<Loss>,
    /// Whether a publication of the record found another writer's entry at the record's name or at its staging
    /// name. The watch then publishes nothing more, so that entry stays as it stands.
    foreign: bool,
    extents: Vec<HeldExtent>,
    facts: Vec<SlotFact>,
}

impl Watch {
    /// `of` builds the watch of start `ordinal` over a pattern of `keys` keys. Where [`earlier`] finds a start the
    /// tenure stands behind, the watch arms no hold and takes the ranges that start's record of a hold names; an
    /// answer to an ask names ranges of a fill that its tenure went on to publish, so the watch takes none from
    /// one. `park` runs once, behind the record of a hold.
    ///
    /// # Errors
    ///
    /// `of` returns [`earlier`]'s error, the refusal of the earlier start's record, and an error for such a record
    /// that states another session than that start's open record or names a range that is empty or reversed.
    pub(crate) fn of(
        dir: &Path,
        base: &Base,
        (ordinal, keys): (u64, u64),
        instant: Option<Instant>,
        park: Box<dyn FnMut()>,
    ) -> Result<Self, String> {
        let earlier = match earlier(dir, base, ordinal)? {
            None => None,
            Some((before, opening)) => {
                let name = record_name("instant", before);
                let record = Record::read(dir, base, before)?;
                if (record.as_ref()).is_some_and(|record| Some(record.session) != opening.session) {
                    return Err(format!(
                        "{name} states another session than the open record of start {before}"
                    ));
                }
                let held = record.filter(|record| record.ask.is_none());
                let ranges = held.map(|record| record.ranges).unwrap_or_default();
                if ranges.iter().any(|[start, end]| start >= end) {
                    return Err(format!("{name} names a range that is empty or reversed"));
                }
                Some(Earlier {
                    ordinal: before,
                    ranges: ranges.iter().map(|[start, end]| *start..*end).collect(),
                })
            }
        };
        Ok(Self {
            base: base.clone(),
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
            loss: None,
            foreign: false,
            extents: Vec::new(),
            facts: Vec::new(),
        })
    }

    /// A held instant is armed once the tenure acknowledged half of the pattern's first fills, in a tenure that
    /// stands behind no earlier start. The cell's `fill` sends each key's first fill ahead of every other act, so
    /// the count of acknowledged acts is the count of acknowledged first fills up to the key count.
    pub(super) fn armed(&self, acked: u64) -> bool {
        self.instant.is_some_and(Instant::held) && self.earlier.is_none() && acked >= self.keys / 2
    }

    fn turn(&mut self, turn: &Turn<'_>) {
        if self.parked {
            return;
        }
        self.taken(turn);
        self.acknowledged(turn);
        self.lost(turn);
        if !turn.faulted && !self.hold(turn) {
            self.asked(turn);
        }
    }

    /// Whether the watch asks the owner on this turn whether its device is lost: it was given `loss` and holds no
    /// sample yet, whatever start its tenure stands behind.
    pub(super) fn asks(&self) -> bool {
        self.instant == Some(Instant::Loss) && self.loss.is_none()
    }

    /// A watch that [`asks`](Self::asks) samples the first turn on which the owner reads its device as lost. The
    /// serving loop ends on that turn, so the sample takes one try of the capture mutex and no later turn takes
    /// another. Under that one try it reads the journal's words and gives each acknowledgment that has no end
    /// yet the journal's end, as [`Watch::acknowledged`] does on a turn whose own try succeeds, so the count of
    /// owed acts is over every act the turn counts as acknowledged.
    fn lost(&mut self, turn: &Turn<'_>) {
        if !self.asks() || !(turn.lost)() {
            return;
        }
        let read = turn.storage.with_suffix(|log| (words(log), end(log)));
        let journal = read.ok().map(|(journal, end)| {
            let acked = usize::try_from(turn.acts.acked).unwrap_or(usize::MAX);
            if self.ends.len() < acked {
                self.ends.resize(acked, end);
            }
            (journal, owed(&self.ends, journal.persisted))
        });
        self.loss = Some(Loss {
            session: turn.session,
            outstanding: Outstanding::of(&turn.report, turn.table_commands),
            journal,
            acked: turn.acts.acked,
            exit: None,
        });
    }

    /// `stopped` publishes the loss record once, for a loss whose serving loop has returned: the sample of the
    /// turn of the loss, the loop's exit and the outcome of the tenure's stop. A refusal of `publish` is told, and
    /// the watch hands the record over no second time.
    fn stopped(&mut self, stopped: &Stopped, publish: &dyn Fn(&str, &[u8]) -> io::Result<()>) {
        let taken = self.loss.take();
        let Some(Loss {
            session,
            outstanding,
            journal,
            acked,
            exit: Some(exit),
        }) = taken
        else {
            return;
        };
        let record = Lost {
            form: FORM,
            run: self.base.run.clone(),
            cycle: self.base.cycle,
            ordinal: self.ordinal,
            instant: Instant::Loss,
            session,
            outstanding,
            journal: journal.map(|(journal, _)| journal),
            acked,
            owed: journal.map(|(_, owed)| owed),
            exit,
            stop: Stop::of(stopped),
        };
        let name = record_name("loss", self.ordinal);
        if let Err(error) = publish(&name, line(&record).as_bytes()) {
            told(format_args!("{name}: {:?}", error.kind()));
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
    /// instant's device operation is outstanding and the journal's words are read. It takes one try of the
    /// capture mutex on such a turn, and none on a turn whose report reads no operation of the instant's kind
    /// outstanding; where the try finds the mutex held, the hold waits for the next such turn whose try succeeds,
    /// which can be the turn of a later write. It holds on no turn of a tenure that is stopping, so a write
    /// submitted under a drain parks no owner that a stop would end.
    ///
    /// The owner parks behind a publication that failed too. A publication can fail behind its rename, with the
    /// record at its name, and an owner that served on would end the write its record names outstanding. Where
    /// no record stands, the command that waits for it ends at its limit.
    fn hold(&mut self, turn: &Turn<'_>) -> bool {
        let armed = self.armed(turn.acts.acked) && !turn.stopping;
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
        // A refused publication is told by `published`; the park follows it either way.
        self.published(turn, Cause::Held(instant), journal);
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
    /// it answered. Where the try of the capture mutex fails, the ask stands for the next look. An answer is
    /// written and synced on the owner's thread, inside the turn, so a tenure that is asked pays one publication
    /// of its record a look.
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
            return;
        };
        if self.published(turn, Cause::Asked(number), journal) {
            self.answered = number;
        }
    }

    /// `published` writes the record of this turn and returns whether the publication succeeded; it tells a
    /// failure. Behind a failure that found another writer's entry at the record's name or at its staging name,
    /// the watch publishes nothing from then on: a further publication would begin by unlinking that entry.
    fn published(&mut self, turn: &Turn<'_>, cause: Cause, journal: Journal) -> bool {
        if self.foreign {
            return false;
        }
        let (word, ask) = match cause {
            Cause::Held(instant) => (instant.word(), None),
            Cause::Asked(number) => (ASKED, Some(number)),
        };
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
        };
        let name = record_name("instant", self.ordinal);
        let Err(error) = (turn.publish)(&name, line(&record).as_bytes()) else {
            return true;
        };
        self.foreign = state::foreign_staging(&error) || state::replaced(&error);
        self.refusal(&format!("{name}: {:?}", error.kind()));
        false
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

/// The journal's words, of one borrow of the log.
fn words(log: &SuffixLog) -> Journal {
    Journal {
        certified: log.recorded().certified,
        persisted: log.durable(),
        head: log.head(),
    }
}

/// `journal` reads the journal's words, and whether a sealed block waits for its write, under one try of the
/// capture mutex. `None` where the try finds the mutex held or the storage closed.
fn journal(storage: &Storage<TestPlatform>) -> Option<(Journal, bool)> {
    let read = storage.with_suffix(|log| (words(log), log.pending()));
    read.ok()
}

/// Whether every byte of `range` lies inside one of `sorted`, ranges in the order of their starts.
pub(super) fn under(range: &Range<u64>, sorted: &[Range<u64>]) -> bool {
    let mut at = range.start;
    for own in sorted {
        if own.start > at || at >= range.end {
            break;
        }
        at = at.max(own.end);
    }
    at >= range.end
}
