//! A crash exercise names the instant of its kill. The gated `start` takes the instant's word, the owner holds at a
//! held instant with device writes outstanding, and the owner states what stood at that turn in a record of its own.
//! A start that is given `loss`, the word of a cycle whose device is lost while its owner serves, arms no hold: its
//! owner records the device loss it reports, and its end.
//!
//! Invariants:
//!
//! - WORD-ADMITTED: an instant is one of the words that [`Instant`] names; an empty word is no instant, and another
//!   word is refused ahead of any launch.
//! - UNARMED-FREE: the serving turn calls [`turned`] once, which reads [`WATCH`]. The thread-local holds nothing
//!   unless [`watching`] installed a watch on the owner's thread, and the call then builds no view and reads no
//!   counter. An installed watch is handed a [`Turn`] every turn, armed or not: the wire's counts, a copy of the
//!   volume's report, the command table's count, the owner's count of held INVALIDATEs and the capture mutex's lost
//!   tries from the owner's report. On the turn of an acknowledgment it takes one try of the capture mutex for the
//!   journal's end, and at an instant of the pass one a turn from an INVALIDATE's start until the owner took it, and
//!   one read of the ask beside a hold's record. At most once in [`ASK_PERIOD_US`] it reads the state directory for an
//!   ask, and for an ask it answers it takes one try of the capture mutex, copies the slot facts where its tenure
//!   stands behind an earlier start, and writes and syncs the record on the owner's thread, inside the turn. A
//!   watch that was given `loss` asks the owner once a turn whether its device is lost, until the first turn
//!   that reads a loss, and takes one further try of the capture mutex on that turn. The tenure calls
//!   [`exited`] once behind the serving loop's return and [`stopped`] once at its end; both read the same
//!   thread-local and do nothing more where it holds nothing.
//! - RECORD-BEFORE-PARK: a hold parks the owner's thread behind its attempt to publish the record of its turn,
//!   whether or not the publication succeeded, so no serving turn follows a record of a hold that a reader can
//!   see. The park's hook does not return while the tenure serves: the unit's returns only with the process's
//!   end, and a case's raises the tenure's stop before it returns. Behind a publication that failed, the watch
//!   tries no further publication of the owner's record in the tenure: a hold parks with none tried again, and an
//!   ask gets no answer, so its asker ends at its limit unless the failed publication left its answer at the
//!   record's name; a refused read of the record ends the asker's wait ahead of its limit. A hold parks no owner
//!   whose stop the hold's own read has seen: it reads the
//!   tenure's stop and the host loop's exit predicate as its last step ahead of its record. A stop behind that
//!   read meets a parked owner. This is the hold of a write instant. A hold at an instant of the pass
//!   ([`super::pass`]) parks no thread of the owner and counts no device operation, and its record is published on
//!   the first turn from that instant on whose try of the capture mutex succeeds, while the owner serves on.
//! - HOLD-OBSERVES: a watch reads the volume's report, the journal's words and the lenses, for a record the
//!   counts of failed tries in the pool's telemetry record and in the shards' reports, each with no lock, and a
//!   hold reads, at
//!   its decision, the tenure's stop and the host loop's exit predicate. A watch that keeps the counts of a `late`
//!   tenure also reads the read gate of the owner's serving authority once a turn. A watch submits no command,
//!   completes none and changes no slot. The predicate's read of a lost volume withdraws the storage's readiness,
//!   as the host loop's own read at the end of that turn does. A watch of an instant of the pass takes a command's
//!   order besides, which lets one pass start or lets the held one go on. A watch that was given `loss` also
//!   takes the owner's own reading of its device's loss, once a turn; that reading withdraws the readiness in the
//!   same way on the turn of the loss.
//! - EARLIER-ARMS-NOTHING: a start behind an earlier accepted open of its cycle arms no hold; its owner states the
//!   reuse of the earlier start's recorded ranges.
//! - LOSS-ONCE: a watch that was given `loss` samples one turn, the first on which the owner reads its device as
//!   lost, which is the turn the serving loop ends on. The teardown stops the driver the serving loop returned,
//!   or keeps an owner that refused to shut down and ends with the stop unproven. The tenure publishes [`Lost`]
//!   once, behind the serving loop's return and that teardown, only where that sample and the loop's exit
//!   stand. It tries that publication whatever earlier publication of the watch failed, since the loss record
//!   has a name and a staging name of its own, and once. It does so in every tenure that was given
//!   the word, the one behind an earlier start among them, each under its own ordinal. A watch that was given
//!   another word, or none, never calls [`Turn::lost`] and takes no turn whose serving turn failed.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::io;
use std::ops::Range;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::super::cell::commands::{Var, told};
use super::super::cell::exercise::{DISK, last_start, opening, ordinals, record_name};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::measure::Stopped;
use super::super::cell::ops::Op;
use super::super::cell::owner::{FORM, Opened};
use super::super::cell::pattern::{Fate, Pattern};
use super::super::cell::rules::Opening;
use super::super::cell::said;
use super::super::cell::state;
use super::instant::Instant as State;
use super::late_completion::{self, Keeping, Late};
use super::ops::Counts;
use super::pass::{Order, Pass, Passing, Stage};
use super::takeover::{Form, TAKEOVER};
use crate::storage::checkpoint::LostTries;
use crate::storage::lenses::{HeldExtent, SlotFact};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::suffix::SuffixLog;
use crate::storage::{AllocationId, Storage, VolumeReport};

/// The short names of the gated cases' own variables: the instant, the stream's rounds and pace, and the limit
/// of the watch for a loss record.
pub(crate) const INSTANT: &str = "INSTANT";
pub(crate) const POINT: &str = "POINT";
pub(crate) const ROUNDS: &str = "STREAM_ROUNDS";
pub(crate) const PACE: &str = "STREAM_PACE_MS";
pub(crate) const LOSS_LIMIT: &str = "LOSS_LIMIT_S";
/// The short name of the variable that arms the record of the owner's endings, and the one word it admits.
pub(crate) const ENDINGS: &str = "ENDINGS";
pub(crate) const RECORD: &str = "record";
/// The short name of the variable that has a `fill` leave the pattern's end unsent, and the one word it admits.
pub(crate) const LEAVE: &str = "LEAVE";
pub(crate) const MUTATION: &str = "mutation";
/// A stream sends 20 rounds, with 5 ms between two refills, where its variables are unset.
pub(crate) const DEFAULT_ROUNDS: u64 = 20;
pub(crate) const DEFAULT_PACE_MS: u64 = 5;
/// The watch for the owner's loss record lasts 60 s where its variable is unset, and a week at most, the bound
/// of the cell's own limit.
pub(crate) const DEFAULT_LOSS_LIMIT_S: u64 = 60;
pub(crate) const MAX_LOSS_LIMIT_S: u64 = 604_800;
/// The longest pace of a stream, in milliseconds. The pace is one sleep between two refills of the stream, which
/// the crash exercise's `fill` sends; that `fill` is a command the exercise's cases add, and no command of this
/// module paces a stream. Through each such sleep the streaming fill holds the ledger: it can hold the ledger for
/// one pace behind its owner's end, and a command that opens the ledger inside that time is refused it. The
/// exercise's `kill`, which those cases add too, does not wait for the fill.
pub(crate) const MAX_PACE_MS: u64 = 60_000;
/// The owner looks for an ask at the end of a turn, at most once in this many microseconds of the turn clock.
pub(crate) const ASK_PERIOD_US: u64 = 10_000;
/// The word of a record that answers an ask.
pub(crate) const ASKED: &str = "asked";

/// The instant of a cycle's kill, or `Loss` for a cycle whose device is lost while its owner serves. The two held
/// instants of a write park the owner, and a point parks it at the hold of the writes record; the five of a pass
/// hold the pass or its Publish and leave the owner serving; `Streaming`, `Late` and `Loss` hold nothing and leave
/// it serving. A record holds an instant as its word. Where a text of this module says *held instant* and names no
/// pass, it means one of a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) enum Instant {
    /// The volume's report reads more payload writes submitted than done and failed.
    PayloadWrite,
    /// The journal's persisted prefix lies below its head, the log reads no block as pending (a sealed block that
    /// waits for its write while no block's write is outstanding) and the report reads a metadata command
    /// outstanding.
    SuffixWrite,
    /// The fill refills its filled keys behind the pattern's last act until it is ended.
    Streaming,
    /// The tenure's one ordered pass stands at this stage, which is one of [`Stage::HELD`].
    Pass(Stage),
    Point(State),
    /// The cycle's kill stands behind a delay on the volume: the owner counts the commands whose terminal came
    /// later than its I/O timeout, and the tenure holds one round of `reuse` behind the pattern.
    Late,
    /// The owner's device is lost while it serves. The owner holds at nothing, and a fill relays no record.
    Loss,
}

impl Instant {
    const ALL: [Self; 10] = [
        Self::PayloadWrite,
        Self::SuffixWrite,
        Self::Streaming,
        Self::Pass(Stage::WalkDone),
        Self::Pass(Stage::UnitWritten),
        Self::Pass(Stage::UnitsVerified),
        Self::Pass(Stage::PublishSubmitted),
        Self::Pass(Stage::PublishCommitted),
        Self::Late,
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
            Self::Pass(stage) => stage.word(),
            Self::Point(state) => state.name(),
            Self::Late => "late",
            Self::Loss => "loss",
        }
    }

    /// Whether this is the instant of a hold: each but `streaming`, `late` and `loss`. The hold of a write parks
    /// the owner, and the owner's record states it at this instant's word. The hold of the pass parks no thread of
    /// the owner, and the same record states it. A point's hold is stated by the trip record of the writes and not
    /// by the owner's.
    pub(crate) fn held(self) -> bool {
        !matches!(self, Self::Streaming | Self::Late | Self::Loss)
    }

    /// Whether a fill relays a record of this instant: the owner's at a held instant of a write and beside
    /// `streaming`, and the trip record of the writes at a point. A fill that is given an instant of the pass,
    /// `late` or `loss` relays nothing and ends as a fill with no instant does.
    pub(crate) fn relayed(self) -> bool {
        match self {
            Self::PayloadWrite | Self::SuffixWrite | Self::Streaming | Self::Point(_) => true,
            Self::Pass(_) | Self::Late | Self::Loss => false,
        }
    }

    /// The stage at which an instant of the pass holds it; `None` for every other instant.
    pub(crate) fn pass(self) -> Option<Stage> {
        match self {
            Self::Pass(stage) => Some(stage),
            Self::PayloadWrite
            | Self::SuffixWrite
            | Self::Streaming
            | Self::Point(_)
            | Self::Late
            | Self::Loss => None,
        }
    }

    pub(crate) fn point(self) -> Option<State> {
        match self {
            Self::Point(state) => Some(state),
            Self::PayloadWrite
            | Self::SuffixWrite
            | Self::Streaming
            | Self::Pass(_)
            | Self::Late
            | Self::Loss => None,
        }
    }
}

impl TryFrom<String> for Instant {
    type Error = String;

    fn try_from(word: String) -> Result<Self, String> {
        let point = || State::parse(&word).filter(|state| State::POINTS.contains(state));
        (Self::parse(&word).or_else(|| point().map(Self::Point)))
            .ok_or_else(|| format!("{word:?} names no instant"))
    }
}

impl From<Instant> for String {
    fn from(instant: Instant) -> Self {
        instant.word().to_owned()
    }
}

/// What a gated command is given of its cycle's crash: the instant, the stream's rounds and pace, and, for a
/// `start` and its owner, the driver's I/O timeout where the variable of [`late_completion::TIMEOUT`] sets one.
/// Beside them it holds whether the start's words arm the record of the owner's endings, whether a `fill` leaves the
/// pattern's end to a later command, the time ceiling of the product's plan, in nanoseconds of the turn clock, where
/// the start's words name it ([`super::ceiling`]), and the form of a takeover's cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Given {
    pub(crate) instant: Option<Instant>,
    pub(crate) rounds: u64,
    pub(crate) pace_ms: u64,
    pub(crate) endings: bool,
    pub(crate) leaves: bool,
    pub(crate) ceiling_ns: Option<u64>,
    pub(crate) takeover: Option<Form>,
    pub(crate) timeout_us: Option<u64>,
}

impl Default for Given {
    fn default() -> Self {
        Self {
            instant: None,
            rounds: DEFAULT_ROUNDS,
            pace_ms: DEFAULT_PACE_MS,
            endings: false,
            leaves: false,
            ceiling_ns: None,
            takeover: None,
            timeout_us: None,
        }
    }
}

/// The refusal of a variable of the gated cases: its name, and the values it admits.
pub(super) fn admits(short: &str, values: &str) -> String {
    format!("{}: it admits {values}", Reader::name(short))
}

/// `stream_admitted` holds a stream to its domain, for the reader of the variables, the writer of the armed record
/// and its reader alike: rounds above 0 and a pace of at most `MAX_PACE_MS`.
///
/// # Errors
///
/// `stream_admitted` returns the refusal of the variable outside the domain: its name with the values it admits.
fn stream_admitted(rounds: u64, pace_ms: u64) -> Result<(), String> {
    if rounds == 0 {
        return Err(admits(ROUNDS, "a whole number above 0"));
    }
    if pace_ms > MAX_PACE_MS {
        let paces = format!("a whole number of at most {MAX_PACE_MS}");
        return Err(admits(PACE, &paces));
    }
    Ok(())
}

/// `pointed` returns `Ok(None)` when `POINT` is unset or empty.
///
/// # Errors
///
/// For an unrecognized nonempty word, the error names `POINT` and lists the words from `State::POINTS`.
pub(crate) fn pointed(var: Var<'_>) -> Result<Option<State>, String> {
    let Some(word) = Reader(var).set(POINT)?.filter(|word| !word.is_empty()) else {
        return Ok(None);
    };
    let point = State::parse(&word).filter(|state| State::POINTS.contains(state));
    point.map(Some).ok_or_else(|| {
        let words = State::POINTS.map(State::name).join(", ");
        admits(POINT, &format!("one of {words}"))
    })
}

pub(crate) fn pointing<'v>(
    var: Var<'v>,
    given: &Given,
) -> impl Fn(&str) -> Option<std::ffi::OsString> + 'v {
    let point = given.instant.and_then(Instant::point);
    move |asked| match asked == Reader::name(POINT) {
        true => point.map(|point| point.name().into()),
        false => var(asked),
    }
}

impl Given {
    /// `read` takes the instant, and beside `streaming` the stream's two variables. An unset or empty variable takes
    /// its default: no instant, `DEFAULT_ROUNDS` and `DEFAULT_PACE_MS`. Beside a held instant, `late`, `loss` or none
    /// the stream's variables are not read, and the stream holds its defaults. `read` reads neither the endings
    /// record's word nor the capture ceiling's, and returns both off: [`Given::recording`] reads the two. It reads
    /// no timeout: a `start` and its owner take theirs through [`Given::launching`].
    ///
    /// # Errors
    ///
    /// `read` returns the variable's name with the values it admits: for a word that is none of the words of
    /// [`Instant`], and beside `streaming` for text that is no whole number, for 0 rounds and for a pace above
    /// `MAX_PACE_MS`.
    pub(crate) fn read(var: Var<'_>) -> Result<Self, String> {
        let reader = Reader(var);
        let instant = match set(&reader, INSTANT)? {
            None => None,
            Some(word) => Some(Instant::parse(&word).ok_or_else(|| {
                let words = Instant::ALL.map(Instant::word).join(", ");
                admits(INSTANT, &format!("one of {words}"))
            })?),
        };
        let instant = match (instant, pointed(var)?) {
            (Some(_), Some(_)) => {
                let beside = format!("no word beside a word of {}", Reader::name(INSTANT));
                return Err(admits(POINT, &beside));
            }
            (instant, point) => instant.or(point.map(Instant::Point)),
        };
        if instant != Some(Instant::Streaming) {
            return Ok(Self {
                instant,
                ..Self::default()
            });
        }
        let rounds = number(&reader, ROUNDS, DEFAULT_ROUNDS, "a whole number above 0")?;
        let paces = format!("a whole number of at most {MAX_PACE_MS}");
        let pace_ms = number(&reader, PACE, DEFAULT_PACE_MS, &paces)?;
        stream_admitted(rounds, pace_ms)?;
        Ok(Self {
            instant,
            rounds,
            pace_ms,
            ..Self::default()
        })
    }

    /// `recording` is `self` with the record of the owner's endings and the tenure's capture ceiling as `var` words
    /// them: `record` arms the record, and an unset or empty variable leaves it off; the ceiling's word reads as
    /// [`super::ceiling::named`] states. A gated start and a gated owner read the two words here, apart from the
    /// crash's variables.
    ///
    /// # Errors
    ///
    /// For a nonempty UTF-8 value other than `record`, `recording` returns an error containing the variable's name and `record`.
    /// It returns [`super::ceiling::named`]'s errors for the ceiling's word.
    pub(crate) fn recording(self, var: Var<'_>) -> Result<Self, String> {
        let endings = match Reader(var).set(ENDINGS)?.as_deref() {
            None | Some("") => false,
            Some(RECORD) => true,
            Some(_) => return Err(admits(ENDINGS, RECORD)),
        };
        Ok(Self {
            endings,
            ceiling_ns: super::ceiling::named(var)?,
            ..self
        })
    }

    /// `leaving` is `self` with what `var` says of the pattern's end: `mutation` has the crash exercise's `fill`
    /// leave it unsent, and an unset or empty variable has it send the whole pattern.
    ///
    /// # Errors
    ///
    /// For another nonempty word `leaving` returns the variable's name with the word it admits. For `mutation`
    /// beside `streaming`, `late` or `loss` it returns one line that names the three: a stream follows the
    /// pattern's last act, and behind `late` and behind `loss` no exercise rules a cycle whose fill stops short of
    /// the pattern's end, where the rule on a ledger short of what a loss owed reads a fill that ended whole.
    pub(crate) fn leaving(self, var: Var<'_>) -> Result<Self, String> {
        let whole = [Instant::Streaming, Instant::Late, Instant::Loss];
        let leaves = match Reader(var).set(LEAVE)?.as_deref() {
            None | Some("") => false,
            Some(MUTATION) if self.instant.is_some_and(|instant| whole.contains(&instant)) => {
                let [streaming, late, loss] = whole.map(Instant::word);
                let beside = format!("no word beside {streaming}, {late} or {loss}");
                return Err(admits(LEAVE, &beside));
            }
            Some(MUTATION) => true,
            Some(_) => return Err(admits(LEAVE, MUTATION)),
        };
        Ok(Self { leaves, ..self })
    }

    /// `taking` is `self` with the form of the takeover that `var` names. A gated start and a gated owner read the
    /// word here.
    ///
    /// # Errors
    ///
    /// As [`Form::read`]. For a form beside `loss` it returns the takeover's variable with the form's word and the
    /// rule that a start given `loss` takes no form: no rule of `check` covers a loss on a takeover's recording
    /// disk, and under the arm `control` such a cycle would be judged by the loss rules alone.
    pub(crate) fn taking(self, var: Var<'_>) -> Result<Self, String> {
        let takeover = Form::read(var)?;
        match (self.instant, takeover) {
            (Some(Instant::Loss), Some(form)) => {
                let rule = "a start given loss takes no form of a takeover";
                Err(Reader::refused(TAKEOVER, form.word(), rule))
            }
            _ => Ok(Self { takeover, ..self }),
        }
    }

    /// `launching` is what a `start` and its owner are given: what [`Given::read`] takes, with the timeout of
    /// [`late_completion::TIMEOUT`], held to [`Given::launched`]'s rule. No other command reads the timeout.
    ///
    /// # Errors
    ///
    /// `launching` returns [`Given::read`]'s refusal, [`late_completion::timeout`]'s and [`Given::launched`]'s.
    pub(crate) fn launching(var: Var<'_>) -> Result<Self, String> {
        let given = Self::read(var)?;
        Self {
            timeout_us: late_completion::timeout(var)?,
            ..given
        }
        .launched()
    }

    /// The refusal of a tenure that was given `late` and no timeout: it names the timeout's variable.
    pub(crate) fn untimed() -> String {
        format!(
            "{}: the instant late counts against this timeout",
            late_completion::TIMEOUT
        )
    }

    /// `launched` holds what a `start` and its owner are given to the one rule between the instant and the
    /// timeout, and hands it back: a tenure that was given `late` counts against the timeout of
    /// [`late_completion::TIMEOUT`], so that variable is set.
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

    /// `passed` is what `start` hands its owner's unit: the point's word, or the instant's word and beside
    /// `streaming` the stream's rounds, which size the tenure, and its pace; the words of the endings record and of
    /// the capture ceiling, each where the start's words set it; the word of a takeover's form where the start
    /// was given one; and the timeout where one is given.
    pub(crate) fn passed(&self) -> Vec<(String, String)> {
        let mut passed = Vec::new();
        match self.instant {
            Some(instant) if instant.point().is_some() => {
                passed.push((Reader::name(POINT), instant.word().to_owned()));
            }
            Some(instant) => {
                passed.push((Reader::name(INSTANT), instant.word().to_owned()));
                if instant == Instant::Streaming {
                    passed.push((Reader::name(ROUNDS), self.rounds.to_string()));
                    passed.push((Reader::name(PACE), self.pace_ms.to_string()));
                }
            }
            None => {}
        }
        if self.endings {
            passed.push((Reader::name(ENDINGS), RECORD.to_owned()));
        }
        if self.ceiling_ns.is_some() {
            let word = super::ceiling::PLAN.to_owned();
            passed.push((Reader::name(super::ceiling::CEILING), word));
        }
        if let Some(form) = self.takeover {
            passed.push((Reader::name(TAKEOVER), form.word().to_owned()));
        }
        if let Some(timeout_us) = self.timeout_us {
            passed.push((late_completion::TIMEOUT.to_owned(), timeout_us.to_string()));
        }
        passed
    }

    /// The full names of the crash's five variables, which a unit unsets where `start` passes none.
    pub(crate) fn names() -> Vec<String> {
        let mut names = [INSTANT, ROUNDS, PACE, POINT].map(Reader::name).to_vec();
        names.push(late_completion::TIMEOUT.to_owned());
        names
    }

    /// The rounds of the stream that sizes the tenure: `rounds` beside `streaming`, and 0 beside every other
    /// instant.
    pub(crate) fn streamed(&self) -> u64 {
        match self.instant {
            Some(Instant::Streaming) => self.rounds,
            _ => 0,
        }
    }

    /// `streams` holds the stream of a `streaming` start to its domain, as [`stream_admitted`] does; a held
    /// instant, `loss` and none hold no stream.
    ///
    /// # Errors
    ///
    /// `streams` returns [`stream_admitted`]'s refusal.
    pub(crate) fn streams(&self) -> Result<(), String> {
        match self.instant {
            Some(Instant::Streaming) => stream_admitted(self.rounds, self.pace_ms),
            _ => Ok(()),
        }
    }

    /// The refills a tenure of this instant holds behind `acts`: `rounds` for each key that [`refilled`] counts
    /// beside `streaming`, one for each such key beside `late`, which is one round of `reuse`, and 0 beside every
    /// other instant. `None` where the count passes `u64`.
    pub(crate) fn refills(&self, acts: &Pattern) -> Option<u64> {
        match self.instant {
            Some(Instant::Late) => Some(refilled(acts)),
            _ => self.streamed().checked_mul(refilled(acts)),
        }
    }
}

/// `refilled` counts the keys whose last row of the pattern is a fill: one round of a stream refills each once,
/// and so does the one round of `reuse` that a tenure given `late` holds.
pub(crate) fn refilled(acts: &Pattern) -> u64 {
    let filled = |key: &u64| acts.fate(*key) != Fate::Invalidated;
    (0..acts.keys).filter(filled).count() as u64
}

/// The text of the variable `short`, read once, and `None` where the variable is unset or empty.
fn set(reader: &Reader<'_>, short: &str) -> Result<Option<String>, String> {
    Ok(reader.set(short)?.filter(|text| !text.is_empty()))
}

/// The whole number of the variable `short`, and `unset` where the variable is unset or empty.
///
/// # Errors
///
/// `number` returns the variable's name with `values`, the values it admits, for text that is no whole number.
fn number(reader: &Reader<'_>, short: &str, unset: u64, values: &str) -> Result<u64, String> {
    match set(reader, short)? {
        None => Ok(unset),
        // The number's reader takes the text this read returned, so each variable is read once.
        Some(text) => (Reader(&|_| Some(text.clone().into())).number(short))
            .map_err(|_| admits(short, values)),
    }
}

/// `loss_limit_s` reads how many seconds a command watches for the owner's loss record:
/// `DEFAULT_LOSS_LIMIT_S` where its variable is unset or empty. It reads the variable once.
///
/// # Errors
///
/// `loss_limit_s` returns the variable's name with the values it admits for text that is no whole number, for 0
/// and for a number above `MAX_LOSS_LIMIT_S`.
pub(crate) fn loss_limit_s(var: Var<'_>) -> Result<u64, String> {
    let limits = format!("a whole number from 1 to {MAX_LOSS_LIMIT_S}");
    let limit_s = number(&Reader(var), LOSS_LIMIT, DEFAULT_LOSS_LIMIT_S, &limits)?;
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

/// A case's hook of a reader of the open records, which takes the reader's name.
type Listed = Box<dyn FnMut(&str)>;

thread_local! {
    /// `LISTED` runs in a reader of the open records between its listing of them and its read of the first, with
    /// the reader's name: `earlier` in [`earlier`], and `interruptions` in the crash commands' list of a cycle's
    /// interrupted starts. The armed check of a takeover runs it between its listing of the records of one kind and its
    /// read of the first, with the kind's name. It holds nothing unless a case installed a hook on the reading thread.
    pub(super) static LISTED: RefCell<Option<Listed>> = const { RefCell::new(None) };

    /// `BETWEEN` runs in [`earlier`] between its listings of the records it counts and its listing of the open
    /// records, with the reader's name, `earlier`. It holds nothing unless a case installed a hook on the reading
    /// thread.
    pub(super) static BETWEEN: RefCell<Option<Listed>> = const { RefCell::new(None) };
}

/// `listed` runs the calling thread's [`LISTED`] hook for the reader `reader`, where one is installed.
pub(super) fn listed(reader: &str) {
    hooked(&LISTED, reader);
}

/// `hooked` runs the calling thread's hook `at` for the reader `reader`, where one is installed.
fn hooked(at: &'static std::thread::LocalKey<RefCell<Option<Listed>>>, reader: &str) {
    at.with(|hook| {
        if let Some(hook) = hook.borrow_mut().as_mut() {
            hook(reader);
        }
    });
}

/// The kinds of record that [`earlier`] counts beside the open records: the endings record, the fixture owner's
/// hold record and the recording disk's records, which it takes from [`DISK`]. [`earlier`] states for each why an
/// entry of it stands behind the publication of its start's accepted open record.
fn witnesses() -> impl Iterator<Item = &'static str> {
    ["endings", "hold"].into_iter().chain(DISK)
}

/// `earlier` finds the start that `ordinal` stands behind: the latest start below it whose open record reads warm
/// or cold, with that record. Such a start ran a tenure of the cycle, so the start behind it arms no hold. It reads
/// the open records the directory lists, so its cost follows the directory's bounded entries and not the ordinal.
/// An entry named `cell-open.<ordinal>` that is no regular file, and an entry under `cell-open.` whose name holds
/// no ordinal and is neither a staging name nor a removal name, refuse the lookup at any ordinal, as the cell's
/// scan of its own records does. Between the listing and its first read it runs the thread's [`LISTED`] hook.
///
/// A start whose open record is gone leaves the lookup nothing to read, and an older start or none would answer
/// for it. The records of [`witnesses`] tell such a start: an entry of each is one that its writer leaves only
/// behind the start's accepted open and behind the publication of the open record. The endings record: a gated
/// owner creates it at the first fill or invalidation it ends, behind its open record's publication, and no
/// other command writes one. The recording disk's records, the kinds of [`DISK`]: the disk leaves each for what
/// an ask began, the closing record of a stream among them, or, as its late record, at the hand-back of a tenure in
/// which it took an ask, and its worker hands it an ask only where it reads
/// the start's accepted open record in the directory (`due` of `takeover/worker.rs`). The hold record: the
/// fixture owner alone writes it, at a state of a fill that it serves, and it serves only behind its
/// announcement, which publishes the open record (`tended` of `cell/commands.rs`). So the lookup lists these
/// records beside the open records, by their names alone, and refuses the latest entry of a start below
/// `ordinal` that holds no open record, where that start is later than the start the lookup would answer, or
/// where it would answer none. An entry beside an open record of its start, and one of a start below the start
/// the lookup answers, refuse nothing. A kind that joins [`DISK`] joins the lookup with it, so its writer keeps
/// that order.
///
/// A start that left no open record and none of these is passed over, whatever other record of its owner
/// stands: a kind whose writer can leave an entry ahead of the start's accepted open, or ahead of that open's
/// record, is not counted. A tenure, took, loaded, successor or gated record is what an owner leaves that was
/// cut ahead of its open, and a status, an end or a returned record stands behind a refused open as well. An
/// instant record can stand ahead of the open record: a turn of the gated owner runs the instant's hook ahead of
/// handing the accepted open to its record's writer. A gated owner writes a ready record behind its accepted open
/// alone, and the crash cases' fixture lays one ahead of any open, so the lookup passes it. Where the open record
/// and every counted record of a start are gone, an older start or none answers, and the callers act on that answer:
/// the stream check admits the start, the watch arms and the crash commands see no interruption. A result from
/// such a directory is no evidence of a predecessor, a stream or a hold.
///
/// The lookup lists the counted records first and the open records second, and runs the thread's [`BETWEEN`]
/// hook behind the last listing of a counted kind and ahead of the open records' listing. A `start` reads the
/// lookup under no lock that holds an owner off, and each counted record is published behind the open record of
/// its start. Listed in the other order, the open records can miss the open of a start below `ordinal` whose
/// owner then publishes it and a counted record ahead of that record's listing, and the lookup would refuse a
/// directory that lost no record. In this order a counted entry that its listing holds had its open record
/// published ahead of that listing, so the open records' listing holds that record wherever no entry was
/// removed meanwhile. The order claims nothing against a removal beside the lookup: an open record that leaves
/// the directory between the listings is read as one that was gone ahead of them.
///
/// # Errors
///
/// `earlier` returns the failure of the directory's scan and the refusal of an open record below `ordinal` that
/// the cell's reader refuses. It returns an error for an open record that the listing named and that is absent at
/// its read: an older start would then answer for a start whose open the lookup never read. An open record that
/// stands and reads refused is passed over. It returns an error that names the counted entry that stands with no
/// open record of its start, as stated above: the latest such start's, and of two kinds at that start the one
/// that [`witnesses`] gives first.
pub(crate) fn earlier(
    dir: &Path,
    base: &Base,
    ordinal: u64,
) -> Result<Option<(u64, Opening)>, String> {
    let any_launch = Base {
        launch: None,
        ..base.clone()
    };
    let listed_of = |kind: &str| {
        ordinals(dir, kind).map_err(|error| format!("the {kind} records: {:?}", error.kind()))
    };
    // Where several listings fail, the lookup returns the open records' failure: its answer on a directory that
    // no command changes meanwhile does not follow the order of the listings.
    let counted: Vec<_> = witnesses().map(|kind| (kind, listed_of(kind))).collect();
    hooked(&BETWEEN, "earlier");
    let mut opens = listed_of("open")?;
    opens.retain(|before| *before < ordinal);
    opens.sort_unstable();
    let mut unopened: Option<(u64, &str)> = None;
    for (kind, starts) in counted {
        let lost = |start: &u64| *start < ordinal && opens.binary_search(start).is_err();
        let latest = starts?.into_iter().filter(lost).max();
        if let Some(start) = latest
            && unopened.is_none_or(|(known, _)| known < start)
        {
            unopened = Some((start, kind));
        }
    }
    let opened_above = |answer: Option<u64>| match unopened {
        Some((start, kind)) if answer.is_none_or(|before| before < start) => Err(format!(
            "{} stands with no open record of its start",
            record_name(kind, start)
        )),
        _ => Ok(()),
    };
    listed("earlier");
    for before in opens.into_iter().rev() {
        let Some((opening, _)) = opening(dir, before, &any_launch)? else {
            return Err(format!(
                "{} left its name behind the listing of the open records",
                record_name("open", before)
            ));
        };
        if opening.open != Opened::Refused {
            opened_above(Some(before))?;
            return Ok(Some((before, opening)));
        }
    }
    opened_above(None)?;
    Ok(None)
}

/// `same_stream` holds the start that comes next in `dir` to what sized the tenure of the start it stands
/// behind. It accepts `given` where [`earlier`] finds no such start, and where `given` and that start's armed
/// record agree in the two things that size a tenure, as [`Given::refills`] reads them: whether the instant is
/// `late`, which holds one round of `reuse`, and the stream's rounds, which are none where that start holds no
/// armed record or the record of a held instant or of `loss`. An accepted start that was given an instant holds
/// its armed record, since its owner's command lodges the record ahead of its tenure. A held word, a pace and a
/// timeout size none, so a start given `late` behind a start armed with `late` is accepted whatever its timeout.
///
/// # Errors
///
/// `same_stream` returns the failure of the start history's scan, [`earlier`]'s error, [`Armed::read`]'s refusal
/// of the earlier start's record, and, for another stream or where one of the two starts alone has `late`, a
/// refusal that names the instant's and the rounds' variables, the earlier start and what each was armed with.
pub(crate) fn same_stream(dir: &Path, base: &Base, given: &Given) -> Result<(), String> {
    let last = last_start(dir).map_err(|error| format!("the start history: {:?}", error.kind()))?;
    let Some((before, _)) = earlier(dir, base, last.saturating_add(1))? else {
        return Ok(());
    };
    let armed = Armed::read(dir, base, before)?.map_or((false, 0), |armed| {
        (armed.instant == Instant::Late, armed.rounds.unwrap_or(0))
    });
    let given = (given.instant == Some(Instant::Late), given.streamed());
    if armed == given {
        return Ok(());
    }
    let worded = |(late, rounds): (bool, u64)| match (late, rounds) {
        (true, _) => "late".to_owned(),
        (false, 0) => "no stream".to_owned(),
        (false, rounds) => format!("stream rounds {rounds}"),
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
    /// The record of start `ordinal` that was given `given`; `None` for a start that was given no instant. It takes
    /// a `Given` that [`Given::read`] admitted, as both command routes build theirs.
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
    /// record stands: the start was given no instant, or its owner's command ended ahead of the record.
    ///
    /// # Errors
    ///
    /// `read` returns [`recorded`]'s error, and an error for a record that no start that [`Given::read`] admitted
    /// writes: `streaming` with no rounds, no pace or a stream that [`stream_admitted`] refuses, and a held instant
    /// or `loss` with either.
    pub(crate) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        let armed: Option<Self> = recorded(dir, "armed", ordinal, base)?;
        let whole = |armed: &Self| match (armed.instant, armed.rounds, armed.pace_ms) {
            (Instant::Streaming, Some(rounds), Some(pace_ms)) => {
                stream_admitted(rounds, pace_ms).is_ok()
            }
            (Instant::Streaming, _, _) => false,
            (_, rounds, pace_ms) => rounds.is_none() && pace_ms.is_none(),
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

    /// `unopposed` looks at the armed record's name of start `ordinal` and writes nothing. It passes a name with no
    /// entry, and an entry that reads as the record of `given`.
    ///
    /// # Errors
    ///
    /// `unopposed` returns [`recorded`]'s error, and an error that names the record: for the record of another
    /// instant or stream, and for each record where the start was given no instant.
    pub(super) fn unopposed(
        dir: &Path,
        base: &Base,
        ordinal: u64,
        given: &Given,
    ) -> Result<(), String> {
        let own = Self::of((base, ordinal), given);
        let name = record_name("armed", ordinal);
        match recorded::<Self>(dir, "armed", ordinal, base)? {
            None => Ok(()),
            standing if standing == own => Ok(()),
            _ if own.is_none() => Err(format!("{name} stands, and its start is given no instant")),
            _ => Err(format!("{name} holds another record than this start's")),
        }
    }

    /// `lodged` publishes the armed record of start `ordinal` that was given `given`, and none for a start that
    /// was given no instant. It is the record's first write: an entry that stands at the record's name stays, and
    /// counts as written only where it reads as the record this start writes. The owner's entry lodges the record
    /// under the owner lock and ahead of its tenure record, so an accepted open of a start with an instant stands
    /// beside its armed record, and an owner that is refused ahead of that step leaves none. The start lodges it again
    /// behind its launch.
    ///
    /// # Errors
    ///
    /// `lodged` returns an error that names the record: for a stream outside the domain that [`Given::streams`]
    /// holds, with nothing written; for an entry that reads as another record than this start's; for an entry that
    /// stands where the start was given no instant; and the kind of the publication's failure.
    pub(crate) fn lodged(
        dir: &Path,
        base: &Base,
        ordinal: u64,
        given: &Given,
    ) -> Result<(), String> {
        let Some(record) = Self::of((base, ordinal), given) else {
            return Self::unopposed(dir, base, ordinal, given);
        };
        let name = record_name("armed", ordinal);
        if let Err(why) = given.streams() {
            return Err(format!(
                "{name} is not written for a stream that no start admits: {why}"
            ));
        }
        lodged_once(dir, "armed", (base, ordinal), &record)
    }
}

/// `lodged_once` publishes `record` as `cell-<kind>.<ordinal>` where no entry stands at that name. An entry that
/// stands there stays, and counts as written only where it reads as `record`.
///
/// # Errors
///
/// `lodged_once` returns an error that names the record: for an entry that reads as another record or as none, and
/// with the kind of the publication's failure.
pub(super) fn lodged_once<T: DeserializeOwned + Serialize + PartialEq>(
    dir: &Path,
    kind: &str,
    (base, ordinal): (&Base, u64),
    record: &T,
) -> Result<(), String> {
    let name = record_name(kind, ordinal);
    match state::lodged_first(dir, &name, line(record).as_bytes()) {
        Ok(()) => Ok(()),
        Err(error) if state::replaced(&error) => match recorded::<T>(dir, kind, ordinal, base) {
            Ok(Some(standing)) if standing == *record => Ok(()),
            _ => Err(format!("{name} holds another record than this start's")),
        },
        Err(error) => Err(format!("{name}: {:?}", error.kind())),
    }
}

/// A command's ask for the owner's record, `cell-ask.<ordinal>`. The owner's answer states the ask's number. An ask
/// can carry an order for the pass of an armed tenure, which the owner takes ahead of its answer; an ask with none
/// holds no such member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    form: u64,
    run: String,
    cycle: u64,
    ordinal: u64,
    ask: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order: Option<Order>,
}

impl Ask {
    /// `read` returns the standing ask of start `ordinal`, as [`recorded`] reads it.
    ///
    /// # Errors
    ///
    /// `read` returns [`recorded`]'s error, and an error for an ask numbered 0: [`ask`] numbers from 1, and the
    /// owner answers only a number above 0.
    fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        let standing: Option<Self> = recorded(dir, "ask", ordinal, base)?;
        match standing {
            Some(ask) if ask.ask == 0 => Err(format!(
                "{} states a number that no ask takes",
                record_name("ask", ordinal)
            )),
            standing => Ok(standing),
        }
    }
}

/// `ask` publishes an ask for the owner of start `ordinal` and returns its number: one above the higher of the ask
/// that stands and the ask that the owner's record answers. The owner answers an ask whose number is above the
/// last it answered, so a command that asks behind another's asks is answered too, and a number that a record
/// already answers is not given again where the ask's entry is gone.
///
/// The number confirms that the ask was written, and no more. Behind a publication of its record that failed,
/// the owner tries none again in its tenure: no new answer is then written to an ask, and its asker ends at its
/// limit unless the failed publication left its answer at the record's name; a refused read of the record ends
/// its wait ahead of the limit.
///
/// One command asks a start at a time. `ask` takes no lock between its read and its publication: two commands
/// that ask one start together can publish one number, and the later ask replaces the earlier. `ask` takes its
/// number from the two files that stand, so it relies on an ask's entry that stays until its answer is visible:
/// no command removes the entry, and a cycle's state directory is the cycle's own. An asker whose entry is
/// removed ahead of its answer can be given one number twice.
///
/// # Errors
///
/// `ask` returns the refusal of the standing ask and of the owner's record, an error where the number cannot
/// rise, which leaves the standing ask as it is, and the failure of the publication.
pub(crate) fn ask(dir: &Path, base: &Base, ordinal: u64) -> Result<u64, String> {
    ordering(dir, base, ordinal, None)
}

/// `ordering` is [`ask`] with `order` for the pass of the tenure. The order goes with its ask's entry: an ask that
/// replaces the entry ahead of the owner's look at it takes the order away with it, so an asker waits for its own
/// answer, or for the record of the hold it ordered, ahead of its next ask. The hold's record can replace an
/// answer to its order ahead of every read of that answer. A release goes behind the hold's record: one that stood
/// as the owner began that record is answered and changes nothing. One command at a time orders, and it reads the
/// effect of its order from a later record's member `pass`: the answer shows that an ask of its number was read.
///
/// # Errors
///
/// As [`ask`].
pub(crate) fn ordering(
    dir: &Path,
    base: &Base,
    ordinal: u64,
    order: Option<Order>,
) -> Result<u64, String> {
    let name = record_name("ask", ordinal);
    let standing = Ask::read(dir, base, ordinal)?;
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
        order,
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

    /// The operations outstanding of the kind `instant` holds at; `None` for `streaming`, `late` and `loss`, which
    /// hold at none, and for an instant of the pass, which counts none.
    pub(crate) fn of_kind(&self, instant: Instant) -> Option<u64> {
        match instant {
            Instant::PayloadWrite => Some(self.payload_writes),
            Instant::SuffixWrite => Some(self.metadata_commands),
            Instant::Streaming
            | Instant::Pass(_)
            | Instant::Point(_)
            | Instant::Late
            | Instant::Loss => None,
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
/// written terminal; it is not the certified end. `head` is the open block's LSN, and `end` the LSN behind the last
/// record: one above the head where the open block holds a record. A record from before the member `end` states none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Journal {
    pub(crate) certified: u64,
    pub(crate) persisted: u64,
    pub(crate) head: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) end: Option<u64>,
}

/// The storage's counts of failed and lost lock tries at the record's turn. `pool_gate` is the pool gate's failed
/// tries as the pool's telemetry record counts them, and `shard_gates` sums the failed tries of the shards that
/// report; a gate's failed try found the gate busy or poisoned. A record is written behind a sample of the log,
/// which a live pool alone gives, so `pool_gate` reads 0 for a drained storage in no record, and `shard_gates` is 0
/// where the storage holds no index. Both are read with no lock. `capture_owner` and `capture_lane` are the capture
/// mutex's lost tries at its two ends, from the owner's report: the owner thread's as the pool counts them, and the
/// store lane's by kind as the owner adopted them with its jobs' completions. The gates' counts and
/// `capture_owner` run from the storage's initialization, across every owner and tenure over it, and
/// `capture_lane` from the owner's start. The reads of the log that the tenure's rig and its watch make through the
/// uncounted suffix entry stand in neither count of the capture mutex.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Tries {
    pub(crate) pool_gate: u64,
    pub(crate) shard_gates: u64,
    pub(crate) capture_owner: u64,
    pub(crate) capture_lane: LostTries,
}

impl Tries {
    /// The counts at `turn`: the two gates' from the storage and the capture mutex's from the owner's report.
    fn of(turn: &Turn<'_>) -> Self {
        let storage = turn.storage;
        let shards = storage
            .index_geometry()
            .map_or(0, |index| index.shards().len());
        let failed = |shard| storage.shard_report(crate::index::ShardIndex(shard));
        let shard_gates = (0..shards).filter_map(failed).fold(0_u64, |sum, shard| {
            sum.saturating_add(shard.failed_tries as u64)
        });
        let pool_gate = storage.live_pool().map_or(0, |pool| {
            pool.telemetry()
                .failed_tries
                .load(std::sync::atomic::Ordering::Relaxed) as u64
        });
        let (capture_lane, capture_owner) = turn.capture_lost;
        Self {
            pool_gate,
            shard_gates,
            capture_owner,
            capture_lane,
        }
    }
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
/// `owed` counts the acknowledged acts whose sample of the journal's end lies at or below `journal.persisted`.
/// An act's sample is taken on the turn of its acknowledgment or, where that turn's try of the capture mutex
/// failed, under the first later try that succeeded, the try of the record's own publisher included. That end is
/// at or past the end of the act's journal record, so `owed` may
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
    pub(crate) tries: Tries,
    /// The count of the fills and invalidations that the owner's wire counts as carried in this tenure: an
    /// invalidation from the turn the transport took its first INVALIDATE, and a fill from its acknowledgment.
    /// A fill has no earlier point: the wire reads no answer of the transport for a fill's frame. An act that
    /// the wire took and ended ahead of any frame, and a fill that ended with no acknowledgment, count in none
    /// of the record's counts, and every acknowledged act counts here. So `taken` less `acked` is the count of
    /// the invalidations of which a frame left the wire and which hold no acknowledgment: one in flight at the
    /// record's turn, or one that ended late or refused.
    pub(crate) taken: u64,
    /// The count of the fills and invalidations that the owner's wire ended as acknowledged in this tenure, in
    /// the order it ended them. The wire counts an act where it ends it, ahead of the reply's write on the cell's
    /// socket, so the count holds an act whose reply was never written and whatever a client read of a reply.
    pub(crate) acked: u64,
    /// The count of those acts that are owed, as the record's text defines it: those whose sample of the
    /// journal's end lies at or below the persisted prefix. It is a count of the owner's wire too, whatever reply
    /// was written on the socket and whatever row a client wrote.
    pub(crate) owed: u64,
    pub(crate) in_flight: Option<Flight>,
    /// Each pair is a range `[start, end)` in bytes from the device's first byte, the volume's metadata region
    /// included.
    pub(crate) ranges: Vec<[u64; 2]>,
    pub(crate) unlisted_rise: u64,
    pub(crate) reuse: Option<Reuse>,
    /// What stood of the pass in a tenure that was armed at one of its instants. The record of every other tenure
    /// holds no such member.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pass: Option<Passing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) late: Option<Late>,
}

impl Record {
    /// `read` returns the owner's record of start `ordinal`, as [`recorded`] reads it.
    ///
    /// # Errors
    ///
    /// `read` returns [`recorded`]'s error, which refuses a record that lacks a member, `taken` among them, and
    /// an error for a record whose word and ask do not pair: an answer
    /// states [`ASKED`] with its ask's number, which is above 0, and a hold states a held instant's word with no
    /// number. It returns an error for a hold's record that states what no hold writes, as [`Record::held`]
    /// reads it, for a record whose member of the pass no armed owner states ([`Record::passing`]), and for a
    /// record, an answer and a hold's alike, that counts more owed acts than acknowledged
    /// ones, or fewer taken acts than acknowledged ones: the owner counts its owed acts among its acknowledged
    /// ones, and the wire counts every acknowledged act as carried, so no watch writes either.
    pub(crate) fn read(dir: &Path, base: &Base, ordinal: u64) -> Result<Option<Self>, String> {
        let record: Option<Self> = recorded(dir, "instant", ordinal, base)?;
        let paired = |record: &Self| match record.ask {
            Some(number) => number > 0 && record.instant == ASKED,
            None => Instant::parse(&record.instant).is_some_and(Instant::held),
        };
        match record {
            Some(record) if !paired(&record) => Err(format!(
                "{} states a word that its ask's number does not pair with",
                record_name("instant", ordinal)
            )),
            Some(record) if record.ask.is_none() && !record.held() => Err(format!(
                "{} states a hold that no hold writes",
                record_name("instant", ordinal)
            )),
            Some(record) if !record.passing() => Err(format!(
                "{} states a pass that no armed owner states",
                record_name("instant", ordinal)
            )),
            Some(record) if record.owed > record.acked => Err(format!(
                "{} counts more owed acts than acknowledged ones",
                record_name("instant", ordinal)
            )),
            Some(record) if record.taken < record.acked => Err(format!(
                "{} counts fewer taken acts than acknowledged ones",
                record_name("instant", ordinal)
            )),
            record => Ok(record),
        }
    }

    /// Whether the member `pass`, where the record holds one, is one that an armed owner of the record's session
    /// states, as [`Passing::stated_by`] reads it, beside no range, no rise of the held extents and no reuse.
    fn passing(&self) -> bool {
        let ranged = self.unlisted_rise > 0 || !self.ranges.is_empty();
        let alone = !ranged && self.reuse.is_none();
        (self.pass).is_none_or(|pass| alone && pass.stated_by(self.session))
    }

    /// Whether the record states what a hold at its word writes: no reuse, since a tenure behind an earlier start
    /// arms no hold; an operation of the instant's kind outstanding; beside `suffix-write-outstanding` a persisted
    /// prefix below the head; and no range without a fill in flight. At an instant of the pass it is the pass at
    /// that instant, as [`Passing::stands_at`] reads it; at an instant of a write the record states nothing of a
    /// pass.
    fn held(&self) -> bool {
        let Some(instant) = Instant::parse(&self.instant).filter(|instant| instant.held()) else {
            return false;
        };
        if let Some(stage) = instant.pass() {
            return self.pass.is_some_and(|pass| pass.stands_at(stage));
        }
        let filling = (self.in_flight.as_ref()).is_some_and(|flight| flight.op == Op::Fill.word());
        let written = instant != Instant::SuffixWrite || self.journal.persisted < self.journal.head;
        self.reuse.is_none()
            && self.pass.is_none()
            && (self.outstanding.of_kind(instant)).is_some_and(|count| count > 0)
            && written
            && (self.ranges.is_empty() || filling)
    }
}

/// Why the owner writes its record: it holds at a held instant, or it answers the ask of this number.
#[derive(Clone, Copy)]
enum Cause {
    Held(Instant),
    Asked(u64),
}

/// The outcome of a driver's stop, as a loss record states it. `cut` reads null behind a clean stop and else holds
/// the cut's words: the driver's, or the word of an owner, a table or a volume that the teardown kept and stopped
/// no driver for. The serving loop's own cut, which the tenure's outcome joins ahead of the driver's, is no part
/// of it: the record's `exit` states how the loop ended. `unproven` tells that the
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
/// `outstanding`, `journal`, `taken`, `acked` and `owed` are of one turn: the first on which the owner's `lost()`
/// read true, which is the turn the serving loop ends on. `taken` and `acked` are the wire's counts as
/// [`Record`] states them. `journal` and `owed` are null together where the sample's own try of the capture
/// mutex found the mutex held or the storage closed. Under a try that succeeds, each acknowledgment that took
/// no journal end on an earlier try takes the end this try reads, as [`sampled`] gives it, so `owed` counts as
/// in [`Record`], against that turn's persisted prefix, over every act the turn counts as acknowledged. `exit`
/// is the serving loop's exit in the owner's words, and `stop` the outcome of the driver's stop behind it.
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
    pub(crate) taken: u64,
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
    /// `read` returns [`recorded`]'s error, which refuses a record that lacks a member, `taken` among them; an
    /// error for a record whose word is another than `loss`; an error for one that states one of `journal` and
    /// `owed` and not the other; and an error for a record no watch writes: more owed acts than acknowledged
    /// ones, fewer taken acts than acknowledged ones, or an unproven stop with no cut.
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
            Some(record) if record.taken < record.acked => Err(format!(
                "{} states fewer taken acts than acknowledged ones",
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
    /// The journal's words with the count of owed acts; `None` where the sample's own try of the journal failed.
    journal: Option<(Journal, u64)>,
    taken: u64,
    acked: u64,
    exit: Option<String>,
}

/// What one serving turn shows its watch: the turn clock's reading, the wire's acts, the volume's report and the
/// command table's outstanding commands, the storage whose journal and lenses the watch reads, the tenure's
/// session, whether the turn saw the tenure ending on the owner's thread (the duties' turn chose an exit or the
/// drain is latched), the live read of the tenure's stop, whether the turn's serving turn failed, the directory
/// and the publisher of the tenure's records, `refused`, which reads whether the read gate of the owner's serving
/// authority refuses at a reading of the serving clock it takes, and the owner's reading of whether its device is
/// lost. A watch that keeps no counts never calls `refused`.
pub(super) struct Turn<'t> {
    pub(super) now_us: u64,
    pub(super) acts: Counts,
    pub(super) report: VolumeReport,
    pub(super) table_commands: u64,
    /// The capture mutex's lost tries in the owner's report: the store lane's by kind, and the owner thread's.
    pub(super) capture_lost: (LostTries, u64),
    pub(super) storage: &'t Storage<TestPlatform>,
    pub(super) session: u64,
    /// The count of the INVALIDATEs that the owner took and has not acknowledged.
    pub(super) held_invalidations: usize,
    pub(super) ending: bool,
    /// Whether the tenure is stopping at the call: a stop is requested or raised, the unit's stop is asked, or
    /// the host loop's exit predicate names an exit, as it does for a lost volume. A hold calls it once, as its
    /// last read ahead of its record, and so does an order of the pass ahead of its effect.
    pub(super) stopped: &'t dyn Fn() -> bool,
    /// Whether the turn's serving turn failed. Such a turn is a watch's only where the watch was given `loss`: it
    /// takes its counts and a loss's sample, and neither holds nor answers an ask. The tenure returns the
    /// serving turn's fault behind the watch's turn.
    pub(super) faulted: bool,
    pub(super) dir: &'t Path,
    pub(super) publish: &'t dyn Fn(&str, &[u8]) -> io::Result<()>,
    pub(super) refused: &'t dyn Fn() -> bool,
    /// The owner's reading of whether its device is lost. A watch calls it only where it was given `loss`, once
    /// a turn until the first true answer, which withdraws the storage's readiness as HOLD-OBSERVES states.
    pub(super) lost: &'t dyn Fn() -> bool,
}

thread_local! {
    /// The watch of the tenure that runs on this thread. It holds nothing unless [`watching`] installed one.
    pub(super) static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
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
        let removed = WATCH.take();
        LATE.set(false);
        Pass::uproot();
        // If a captured value's destructor unwinds, `WATCH` is already empty and `LATE` is already false.
        drop(removed);
    }
}

/// `watching` installs `watch` on the calling thread, the owner's, and arms the two seams of the pass there where
/// the watch holds at one of the pass's instants.
///
/// # Panics
///
/// If the calling thread already holds a watch, `watching` panics before replacing it.
pub(crate) fn watching(watch: Watch) -> Watching {
    let held = WATCH.with_borrow(Option::is_some);
    assert!(!held, "the thread already holds a watch");
    if let Some(pass) = &watch.pass {
        pass.plant();
    }
    let late = watch.instant == Some(Instant::Late);
    WATCH.set(Some(watch));
    // An install that panics at the borrow of `WATCH` has left the watch and `LATE` as they stood.
    LATE.set(late);
    Watching(std::marker::PhantomData)
}

/// `lane_ends` ends a hold of the store lane's thread by the calling thread's watch, ahead of the lane's join,
/// which would else wait for it.
pub(super) fn lane_ends() {
    WATCH.with_borrow(|watch| {
        if let Some(pass) = watch.as_ref().and_then(|watch| watch.pass.as_ref()) {
            pass.end();
        }
    });
}

#[cfg(test)]
pub(super) fn watched() -> Option<u64> {
    WATCH.with_borrow(|watch| watch.as_ref().map(|watch| watch.ordinal))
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

/// `stopped` tells the thread's watch the outcome of the driver's stop, behind the tenure's teardown, which stops
/// the driver or keeps an owner that refused to shut down. A watch that holds a loss's sample and the serving
/// loop's exit then hands `publish` its loss record, whatever earlier publication of the watch failed. With no
/// watch installed it reads [`WATCH`] and returns.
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
/// `loss` keeps what stood on the turn of the device's loss for the tenure's loss record. Where it
/// keeps the counts of a tenure that was given `late`, it also reads the serving window once a turn and states
/// the counts and the window in each record.
pub(crate) struct Watch {
    base: Base,
    ordinal: u64,
    keys: u64,
    /// The armed instant of a write or `streaming`. An instant of the pass is held in `pass`.
    instant: Option<Instant>,
    pass: Option<Pass>,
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
    /// What the watch holds of its tenure's loss, from the turn of the loss until the record's publication.
    loss: Option<Loss>,
    /// Whether a publication of the record failed. The watch then tries no further publication of the owner's
    /// record in the tenure: a failed publication can leave another writer's entry at the record's name or at
    /// its staging name, and a further one can replace a file that stands at the record's name where its link at
    /// the staging name succeeds. The loss
    /// record has a name and a staging name of its own, so its one publication is tried beside the latch, and
    /// sets it where it fails.
    failed: bool,
    extents: Vec<HeldExtent>,
    facts: Vec<SlotFact>,
}

impl Watch {
    /// `of` builds the watch of start `ordinal` over a pattern of `keys` keys. Where [`earlier`] finds a start the
    /// tenure stands behind, the watch arms no hold and takes the ranges that start's record of a hold names; an
    /// answer to an ask is a snapshot of a tenure that served on and shows nothing of how its fill in flight
    /// ended, so the watch takes no range from one. `park` runs once, behind the hold's attempt to publish its
    /// record, whether or not a record stands, and does not
    /// return while the tenure serves: the unit's hook returns only with the process's end, and a case's raises
    /// the tenure's stop before it returns. A hold at an instant of the pass runs no `park`.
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
                let shaped = |record: &Record| record.ranges.iter().all(|[start, end]| start < end);
                if !record.as_ref().is_none_or(shaped) {
                    return Err(format!("{name} names a range that is empty or reversed"));
                }
                let held = record.filter(|record| record.ask.is_none());
                let ranges = held.map(|record| record.ranges).unwrap_or_default();
                Some(Earlier {
                    ordinal: before,
                    ranges: ranges.iter().map(|[start, end]| *start..*end).collect(),
                })
            }
        };
        let stage = instant.and_then(Instant::pass);
        let elsewhere = |instant: &Instant| instant.point().is_some() || instant.pass().is_some();
        Ok(Self {
            base: base.clone(),
            ordinal,
            keys,
            instant: instant.filter(|instant| !elsewhere(instant)),
            pass: stage.filter(|_| earlier.is_none()).map(Pass::new),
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
            loss: None,
            failed: false,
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
    /// stands behind no earlier start. The cell's `fill` sends each key's first fill ahead of every other act, so
    /// the count of acknowledged acts is the count of acknowledged first fills up to the key count.
    pub(super) fn armed(&self, acked: u64) -> bool {
        self.instant.is_some_and(Instant::held) && self.earlier.is_none() && acked >= self.keys / 2
    }

    fn turn(&mut self, turn: &Turn<'_>) {
        // A turn whose serving turn failed is a watch's only where the watch was given `loss`.
        if self.parked || (turn.faulted && self.instant != Some(Instant::Loss)) {
            return;
        }
        self.taken(turn);
        self.acknowledged(turn);
        if let Some(pass) = &mut self.pass {
            pass.note_removal(turn);
        }
        if let Some(late) = &mut self.late {
            late.sampled((turn.refused)());
        }
        self.lost(turn);
        // An answer on the turn of a hold's record would replace that record.
        if !turn.faulted && !self.hold(turn) && !self.pass_held(turn) {
            self.asked(turn);
        }
    }

    /// `pass_held` publishes the hold's record on the first turn on which the pass holds at its armed instant and
    /// the journal's words and the standing ask are read, and parks nothing. It publishes none on a turn that saw the
    /// tenure ending. It tries that one publication: behind one that failed, a command that waits for the record ends
    /// at its limit.
    fn pass_held(&mut self, turn: &Turn<'_>) -> bool {
        let Some(stage) = self.pass.as_ref().and_then(Pass::unrecorded) else {
            return false;
        };
        let standing = Ask::read(turn.dir, &self.base, self.ordinal);
        let (Some((journal, _)), Ok(standing)) = (self.sampled(turn), standing) else {
            return false;
        };
        if turn.ending || (turn.stopped)() {
            return false;
        }
        let standing = standing.map_or(0, |ask| ask.ask);
        let published = self.published(turn, Cause::Held(Instant::Pass(stage)), journal);
        if let Some(pass) = &mut self.pass {
            pass.record(published, standing);
        }
        true
    }

    /// Whether the watch asks the owner on this turn whether its device is lost: it was given `loss` and holds no
    /// sample yet, whatever start its tenure stands behind.
    pub(super) fn asks(&self) -> bool {
        self.instant == Some(Instant::Loss) && self.loss.is_none()
    }

    /// A watch that [`asks`](Self::asks) samples the first turn on which the owner reads its device as lost. The
    /// serving loop ends on that turn, so the sample takes one try of the capture mutex, through
    /// [`Watch::sampled`], and no later turn takes another: where that try fails, the sample holds no journal
    /// and no count of owed acts. Under a try that succeeds, an acknowledgment that took no journal end yet
    /// takes the end of this try, so the count of owed acts is over every act the turn counts as acknowledged.
    fn lost(&mut self, turn: &Turn<'_>) {
        if !self.asks() || !(turn.lost)() {
            return;
        }
        let journal = self.sampled(turn).map(|(journal, _)| journal);
        let journal = journal.map(|journal| (journal, owed(&self.ends, journal.persisted)));
        self.loss = Some(Loss {
            session: turn.session,
            outstanding: Outstanding::of(&turn.report, turn.table_commands),
            journal,
            taken: turn.acts.carried,
            acked: turn.acts.acked,
            exit: None,
        });
    }

    /// `stopped` publishes the loss record once, for a loss whose serving loop has returned: the sample of the
    /// turn of the loss, the loop's exit and the outcome of the driver's stop. It tries that publication
    /// whatever earlier publication of the watch failed: the latch bars a second try at one staging name, and
    /// the loss record has a name and a staging name of its own. A
    /// refusal of `publish` is told, and the watch hands the record over no second time.
    fn stopped(&mut self, stopped: &Stopped, publish: &dyn Fn(&str, &[u8]) -> io::Result<()>) {
        let sampled = self.loss.take();
        let Some(Loss {
            session,
            outstanding,
            journal,
            taken,
            acked,
            exit: Some(exit),
        }) = sampled
        else {
            return;
        };
        let name = record_name("loss", self.ordinal);
        let record = Lost {
            form: FORM,
            run: self.base.run.clone(),
            cycle: self.base.cycle,
            ordinal: self.ordinal,
            instant: Instant::Loss,
            session,
            outstanding,
            journal: journal.map(|(journal, _)| journal),
            taken,
            acked,
            owed: journal.map(|(_, owed)| owed),
            exit,
            stop: Stop::of(stopped),
        };
        if let Err(error) = publish(&name, line(&record).as_bytes()) {
            self.failed = true;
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
    /// It reads that end through [`Watch::sampled`]. The watch's one other reader of the journal is
    /// [`Pass::note_removal`], beside an invalidation alone. Where the
    /// turn's try of the capture mutex fails, the acknowledgment takes the end of the first later try
    /// that succeeds, which is no earlier an end: the try of a later turn, or the try of a publisher of the
    /// owner's record on this turn.
    pub(super) fn acknowledged(&mut self, turn: &Turn<'_>) {
        let acked = usize::try_from(turn.acts.acked).unwrap_or(usize::MAX);
        if self.ends.len() < acked {
            let _ = self.sampled(turn);
        }
    }

    /// `sampled` reads the journal for a publisher of the owner's record, as [`sampled`] reads it over the
    /// watch's ends and the turn's count of acknowledged acts: a record's `owed` is counted over every act its
    /// turn counts as acknowledged, also where the acknowledgment's own try found the capture mutex held.
    fn sampled(&mut self, turn: &Turn<'_>) -> Option<(Journal, bool)> {
        sampled(turn.storage, &mut self.ends, turn.acts.acked)
    }

    /// `hold` publishes the record and parks at the end of the first turn of an armed watch on which the
    /// instant's device operation is outstanding and the journal's words are read. It takes one try of the
    /// capture mutex on such a turn, and none on a turn whose report reads no operation of the instant's kind
    /// outstanding; where the try finds the mutex held, the hold waits for the next such turn whose try succeeds,
    /// which can be the turn of a later write. It parks no owner whose stop its own read has seen: as its last
    /// step ahead of the record it reads the tenure's stop, the unit's live stop first, and the host loop's exit
    /// predicate, which names an exit for a lost volume, and it holds nothing where that read or the turn itself
    /// saw the tenure ending. So a write submitted under a drain parks no owner that a stop would end. A stop
    /// behind that read meets a parked owner.
    ///
    /// The owner parks behind a publication that failed too. A publication can fail behind its rename, with the
    /// record at its name, and an owner that served on would end the write its record names outstanding. Where
    /// no record stands, the command that waits for it ends at its limit: that command is the crash exercise's
    /// `fill`, which the exercise's cases add. Behind a publication that failed earlier in the tenure, the hold
    /// parks with no further publication tried and writes at once that its record is not written.
    pub(super) fn hold(&mut self, turn: &Turn<'_>) -> bool {
        let armed = self.armed(turn.acts.acked);
        let Some(instant) = self.instant.filter(|_| armed) else {
            return false;
        };
        let outstanding = Outstanding::of(&turn.report, turn.table_commands);
        if outstanding.of_kind(instant).is_none_or(|count| count == 0) {
            return false;
        }
        let Some((journal, pending)) = self.sampled(turn) else {
            return false;
        };
        let write_outstanding = journal.persisted < journal.head && !pending;
        if instant == Instant::SuffixWrite && !write_outstanding {
            return false;
        }
        let stopped = (turn.stopped)();
        if stopped || turn.ending {
            return false;
        }
        // The record's refusal is written by `published`; the park follows it either way.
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
    /// of its record a look. The owner takes an ask's order for the pass once, whether or not its answer is
    /// published, and the order has its effect behind its published answer alone, where the tenure is not ending by
    /// then. Where the pass cannot take the order yet, or the turn saw the tenure ending, the ask stands with no
    /// answer; a tenure armed at no instant of the pass answers and orders nothing.
    pub(super) fn asked(&mut self, turn: &Turn<'_>) {
        if turn.now_us.saturating_sub(self.looked_us) < ASK_PERIOD_US {
            return;
        }
        self.looked_us = turn.now_us;
        let ask = match Ask::read(turn.dir, &self.base, self.ordinal) {
            Ok(ask) => ask,
            Err(why) => return self.refusal(&why),
        };
        let Some(ask) = ask.filter(|ask| ask.ask > self.answered) else {
            return;
        };
        let Some((journal, _)) = self.sampled(turn) else {
            return;
        };
        if let (Some(pass), Some(order)) = (&mut self.pass, ask.order)
            && (turn.ending || (turn.stopped)() || !pass.ordered(order, ask.ask))
        {
            return;
        }
        let published = self.published(turn, Cause::Asked(ask.ask), journal);
        self.answered = ask.ask;
        if let Some(pass) = &mut self.pass {
            pass.answered(published && !(turn.stopped)());
        }
    }

    /// `published` writes the record of this turn and returns whether the publication succeeded; it tells a
    /// failure, and writes the refusal of a hold's record to the error stream at once, ahead of the park. Behind
    /// a failure of any kind the watch tries no further publication of the owner's record in the tenure, so no
    /// new answer is written to an ask that stands, and a hold writes at once that its record is not written. A
    /// failed publication can leave another writer's entry at the record's name or at its
    /// staging name: the writer's failed write or sync returns its own error where another entry took the
    /// staging name meanwhile, and a further publication can replace a file that stands at the record's name
    /// where its link at the staging name succeeds.
    fn published(&mut self, turn: &Turn<'_>, cause: Cause, journal: Journal) -> bool {
        if self.failed {
            if let Cause::Held(_) = cause {
                let name = record_name("instant", self.ordinal);
                // The refusal of the earlier publication stays with the owner's deferred lines.
                let unwritten = "is not written behind an earlier failed publication";
                said::written(&format_args!("cell: {name} {unwritten}"));
            }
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
            tries: Tries::of(turn),
            taken: turn.acts.carried,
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
            pass: (self.pass.as_ref()).map(|pass| pass.stated(journal.persisted)),
            late: self.late.as_ref().map(Keeping::stated),
        };
        let name = record_name("instant", self.ordinal);
        let Err(error) = (turn.publish)(&name, line(&record).as_bytes()) else {
            return true;
        };
        self.failed = true;
        let why = format!("{name}: {:?}", error.kind());
        match cause {
            // A parked owner writes none of its deferred lines, so the refusal of a hold's record goes out at once.
            Cause::Held(_) => said::written(&format_args!("cell: {why}")),
            Cause::Asked(_) => self.refusal(&why),
        }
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

/// `late` gives each of the `acked` acknowledgments that has no end in `ends` yet `end`, a journal end read on
/// the acknowledgment's turn or behind it.
pub(super) fn late(ends: &mut Vec<u64>, acked: u64, end: u64) {
    let acked = usize::try_from(acked).unwrap_or(usize::MAX);
    if ends.len() < acked {
        ends.resize(acked, end);
    }
}

/// `sampled` reads the journal's words, and whether the log reads a block as pending (a sealed block waits for its
/// write and no block's write is outstanding), under one try of the
/// capture mutex, and under that same try gives each of the `acked` acknowledgments that has no end in `ends`
/// yet the journal's end, as [`late`] does. `None`, with `ends` as they were, where the try finds the mutex held
/// or the storage closed.
pub(super) fn sampled(
    storage: &Storage<TestPlatform>,
    ends: &mut Vec<u64>,
    acked: u64,
) -> Option<(Journal, bool)> {
    let read = storage.with_suffix(|log| {
        let end = end(log);
        let words = Journal {
            certified: log.recorded().certified,
            persisted: log.durable(),
            head: log.head(),
            end: Some(end),
        };
        (words, log.pending(), end)
    });
    let (words, pending, end) = read.ok()?;
    late(ends, acked, end);
    Some((words, pending))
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
