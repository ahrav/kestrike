//! `met` verifies the interrupted start's hold at the armed point, and `ruled` applies the point's rules to
//! the verdict of `check`.
//!
//! Invariants:
//!
//! - HOLD-OF-THE-START: [`met`] returns `Ok` only where the writes record and the trip record are the
//!   interrupted start's, state the armed point, and the writes record counts a publication ahead of the
//!   held write.
//! - FAILURE-FIRST: [`ruled`] keeps a verdict that fails with `check:1` or `check:2`, and a verdict that is
//!   already `Err`.
//! - CREDIT-BY-HIT: [`ruled`] requires a warm open and an exact `reuse` hit before the judged session's
//!   first refill.
//! - LINE-BY-THE-CHECK'S-RULES: [`credited`] passes the records of a cycle for a line of a hold by no rule
//!   of its own. Behind the trip record that [`held`] admits, it calls the functions by which the cycle's
//!   check and its next start admit the same records: no form of a takeover and no record of a crash
//!   exercise ([`super::check::unarmed_cycle`]), the start history with no owner's record above its last
//!   start, that start's record, the writes record as the check replays it for the next start
//!   ([`super::check::replayed`]) and the trip record as the reading takes it beside that replay
//!   ([`reading::tripped`]).

use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::commands::{PATTERN, patterned};
use super::super::cell::exercise::{Exercise, started};
use super::super::cell::inputs::Base;
use super::super::cell::ledger::{self, BOUNDS, LEDGER, Ledger};
use super::super::cell::owner::Opened;
use super::super::cell::rules::Opening;
use super::super::cell::units::none_above;
use super::crash::Reused;
use super::hold::{Removed, TRIP, Trip, WRITES};
use super::instant::Instant;
use super::reading::{self, Start};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Met {
    pub(super) kept: bool,
    pub(super) start: u64,
    pub(super) len: u32,
    pub(super) published: u64,
    pub(super) removed: Vec<Removed>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Invalidated {
    pub(super) key: Option<u64>,
    pub(super) named: String,
    pub(super) version: u64,
    pub(super) sent: bool,
    pub(super) acknowledged: bool,
    pub(super) answer: Option<&'static str>,
}

/// `held` treats `Ok(None)` and `Err` from [`Trip::standing`] as `Ok(None)`. It returns the line after the
/// record passes validation.
///
/// # Errors
///
/// `held` returns an error for a trip record of another run, cycle, start or point, and the error of
/// [`super::hold::Header::created`].
pub(super) fn held(
    dir: &Path,
    start: (&Base, u64),
    point: Instant,
) -> Result<Option<String>, String> {
    Ok(stood(dir, start, point)?.map(|trip| trip.line()))
}

/// `stood` is the trip record that [`held`] returns the line of.
fn stood(
    dir: &Path,
    (base, ordinal): (&Base, u64),
    point: Instant,
) -> Result<Option<Trip>, String> {
    let Ok(Some(trip)) = Trip::standing(dir) else {
        return Ok(None);
    };
    let of = &trip.of;
    let own = (of.run.as_str(), of.cycle, of.ordinal, of.instant);
    if own != (base.run.as_str(), base.cycle, ordinal, point) {
        return Err(format!(
            "{TRIP} states another run, cycle, start or point than start {ordinal} and {}",
            point.name()
        ));
    }
    of.created(dir)?;
    Ok(Some(trip))
}

/// `credited` is whether a line of the hold of start `ordinal` at `point` may stand over the records of
/// `dir`, ahead of the cycle's cut. It is `false` where no trip record stands ([`held`]). Behind a trip
/// record that stands it holds no rule of its own: it asks the records what the cycle's check and its next
/// start will ask them, by their functions, in this order.
///
/// - No start of the cycle was given a form of a takeover and no record of a crash exercise stands, as the
///   check's witness reads the cycle it judges ([`super::check::unarmed_cycle`]).
/// - `ordinal` is the last start of the history, no record that only an owner writes stands above it
///   ([`none_above`]), and its start record reads as this run's and cycle's ([`started`]), as the cell's
///   check and its fill read the last start.
/// - The writes record replays for the start that the directory numbers next, under the bytes of the
///   exercise, states `point`, was armed by no point, and its writer left its start record, by its digest,
///   and its tenure record ([`super::check::replayed`]), as the check admits the record it judges a
///   reading by.
/// - The trip record is of that record's tenure, states the hold of the record's last line and, for a
///   landed hold, the digests of the write whose completion that record lacks ([`reading::tripped`]), as
///   the next start's reading and the check take it.
///
/// # Errors
///
/// As [`held`]; and, for a trip record that stands, the refusal of each function named above, and the
/// reason where `ordinal` is not the history's last start.
pub(super) fn credited(
    dir: &Path,
    (base, ordinal): (&Base, u64),
    point: Instant,
) -> Result<bool, String> {
    if stood(dir, (base, ordinal), point)?.is_none() {
        return Ok(false);
    }
    let within = Base {
        state: dir.to_path_buf(),
        ..base.clone()
    };
    let last = super::check::unarmed_cycle(&within)?;
    if last != ordinal {
        return Err(format!(
            "{TRIP} is of start {ordinal}, and the cycle's last start is {last}"
        ));
    }
    none_above(dir, last)?;
    started(dir, last, base)?;
    let next = Start {
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: last
            .checked_add(1)
            .ok_or("the cycle's starts are past u64")?,
    };
    let replay = super::check::replayed(dir, &next, point, base.bytes)?;
    Ok(reading::tripped(dir, &replay)?.is_some())
}

/// `filled` reads the two records of a cycle's fill in the state directory of `exercise`, ahead of the
/// cycle's cut, by the functions the cell's check reads them by, and returns the ledger, or `None` where
/// none stands. It holds no rule of its own. The pattern record stands as the exact text that `exercise`
/// and `workload` make ([`patterned`]), which that check demands of an open it accepts. The ledger is
/// read through a descriptor of its own that writes nothing and takes no lock, by the reader that the
/// ledger's open runs ([`ledger::streamed`]): its header is this cycle's, each row is one the header
/// admits, and bytes behind the last line feed, which an append in flight leaves, are dropped.
///
/// # Errors
///
/// The refusal of [`patterned`], a pattern record that does not stand, a ledger that is no regular file or
/// does not open, and the ledger's own refusal ([`ledger::refusal`]).
pub(super) fn filled(exercise: &Exercise, workload: &[u8]) -> Result<Option<Ledger>, String> {
    use std::os::unix::fs::OpenOptionsExt as _;
    if !patterned(exercise, workload)?.1 {
        return Err(format!(
            "no {PATTERN} stands beside {TRIP}: the cycle's check takes no open beside none"
        ));
    }
    let unread = |error: std::io::Error| format!("the ledger: {:?}", error.kind());
    let opened = (std::fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(exercise.base.state.join(LEDGER));
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unread(error)),
    };
    if !file.metadata().map_err(unread)?.is_file() {
        return Err("the ledger is no regular file".to_owned());
    }
    let (reader, header) = (std::io::BufReader::new(file), exercise.header());
    let read = ledger::streamed(reader, Some(&header), BOUNDS, &mut Vec::new());
    read.map(|read| Some(read.ledger)).map_err(ledger::refusal)
}

/// For `judged`'s check, `met` verifies `interrupted`'s hold at `point`.
///
/// # Errors
///
/// `met` returns the errors of [`reading::record`] and [`reading::tripped`]. It returns an error where the
/// writes record states a start other than `interrupted` or an instant other than `point`, where no trip
/// record stands, where [`reading::Replay::published`] is `None`, and where the trip record's `old` and
/// `new` images are equal.
pub(super) fn met(
    dir: &Path,
    (base, judged): (&Base, u64),
    (interrupted, point): (u64, Instant),
) -> Result<Met, String> {
    let by = Start {
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: judged,
    };
    let replay = reading::record(dir, &by, base.bytes)?;
    let (writer, stated) = (replay.header.ordinal, replay.header.instant);
    if (writer, stated) != (interrupted, point) {
        return Err(format!(
            "{WRITES} states start {writer} and {}, and start {interrupted} was armed with {}",
            stated.name(),
            point.name()
        ));
    }
    let Some(trip) = reading::tripped(dir, &replay)? else {
        return Err(format!(
            "no {TRIP} stands: the owner of start {interrupted} held no write at {}",
            point.name()
        ));
    };
    let Some(published) = replay.published else {
        return Err(format!(
            "{WRITES} states a hold that waited for no publication"
        ));
    };
    if trip.old == trip.new {
        return Err(format!(
            "{TRIP} states one image of the held range ahead of the write and in it: the device held \
             the write's bytes ahead of the hold"
        ));
    }
    Ok(Met {
        kept: trip.kept,
        start: trip.start,
        len: trip.len,
        published,
        removed: trip.removed,
    })
}

/// `ruled` adds the member `point` to `report`. `refills` counts the ledger's rows under the judged
/// start's session.
///
/// `ruled` preserves `Err`, `check:1`, and `check:2` verdicts. For other verdicts, `ruled` sets `result`
/// to null, records the reason in `no_result`, and returns `Err` for the first matching condition: `met`
/// is `Err`; the open is cold or refused; `reused` is `None`; `refills` differs from `reused.exact`;
/// `reused.exact` is 0.
pub(super) fn ruled(
    (interrupted, point, met): (u64, Instant, Result<Met, String>),
    opening: &Opening,
    (reused, refills): (Option<&Reused>, u64),
    invalidated: Option<Vec<Invalidated>>,
    (mut report, verdict): (Value, Result<Value, String>),
) -> (Value, Result<Value, String>) {
    let hits = reused.map(|reused| (reused.read, reused.exact, reused.missed.len()));
    let held = met.as_ref().ok();
    let described = |removed: &Invalidated| {
        json!({
            "key": removed.key,
            "version": removed.version,
            "acknowledged": removed.acknowledged,
            "answer": removed.answer,
        })
    };
    let removed =
        (invalidated.as_ref()).map(|removed| removed.iter().map(described).collect::<Vec<_>>());
    report["point"] = json!({
        "word": point.name(),
        "kept": held.map(|met| met.kept),
        "start": held.map(|met| met.start),
        "len": held.map(|met| met.len),
        "published": held.map(|met| met.published),
        "open": opening.open.word(),
        "owed": hits.map(|(read, ..)| read),
        "hit": hits.map(|(_, exact, _)| exact),
        "missing": hits.map(|(.., missed)| missed),
        "invalidated": removed,
    });
    let failed = |result: &Value| {
        let rule = result["reason_code"].as_str();
        result["ok"].as_bool() == Some(false) && [Some("check:1"), Some("check:2")].contains(&rule)
    };
    let Ok(result) = verdict else {
        return (report, verdict);
    };
    if failed(&result) {
        return (report, Ok(result));
    }
    let unmet = || -> Option<String> {
        if let Err(why) = &met {
            return Some(why.clone());
        }
        let unasked = |removed: &&Invalidated| !removed.sent;
        if let Some(removed) = invalidated.iter().flatten().find(unasked) {
            return Some(format!(
                "the held block removes version {} of the key {}, which no invalidation that the \
                 ledger shows sent asked for",
                removed.version, removed.named
            ));
        }
        if opening.open != Opened::Warm {
            return Some(format!(
                "the open behind the kill of start {interrupted} reads {} ({}), and a point's recovery \
                 loads warm",
                opening.open.word(),
                opening.reason_code
            ));
        }
        let Some((read, exact, missed)) = hits else {
            return Some("no reuse record stands: no hit was read ahead of a refill".to_owned());
        };
        if exact.checked_add(missed as u64) != Some(read) {
            return Some(format!(
                "the reuse record counts {read} keys read, {exact} exact hits and {missed} misses: a \
                 read gave neither a hit nor a miss"
            ));
        }
        if refills != exact {
            return Some(format!(
                "the ledger holds {refills} rows of the judged start's session and the reuse record \
                 counts {exact} exact hits: a refill stands ahead of a hit"
            ));
        }
        (exact == 0).then(|| format!("each of the {read} keys that the reuse read is missing"))
    };
    match unmet() {
        None => (report, Ok(result)),
        Some(why) => {
            (report["result"], report["no_result"]) = (Value::Null, why.clone().into());
            (report, Err(why))
        }
    }
}
