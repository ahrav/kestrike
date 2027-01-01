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
//! - LINE-BESIDE-ITS-RECORDS: [`credited`] passes a trip record for a line of a hold only beside the writes
//!   record whose header states its tenure and the tenure record of its start, the two records the
//!   cycle's next start holds a trip record to.

use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::exercise::entered;
use super::super::cell::inputs::Base;
use super::super::cell::owner::Opened;
use super::super::cell::rules::Opening;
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

/// `credited` is whether a line of the hold of start `ordinal` at `point` may stand: the trip record of
/// that start and point stands ([`held`]) beside the two records that the cycle's next start holds it
/// to, the writes record whose header states the trip record's tenure ([`super::hold::armed`]) and the
/// tenure record of that start ([`super::commands::written`]). It is `false` where no trip record
/// stands.
///
/// # Errors
///
/// As [`held`]; and, for a trip record that stands, the reason where no writes record stands, where
/// its header states another tenure than the trip record, where the writes record or the tenure record
/// does not read, and where the tenure record of the start does not stand as the run's and cycle's.
pub(super) fn credited(
    dir: &Path,
    (base, ordinal): (&Base, u64),
    point: Instant,
) -> Result<bool, String> {
    let Some(trip) = stood(dir, (base, ordinal), point)? else {
        return Ok(false);
    };
    let refused = |lacks: &str| {
        format!(
            "{TRIP} of start {ordinal} stands beside {lacks}: the cycle's next start refuses the trip \
             record there"
        )
    };
    if super::hold::standing(dir)? != Some(trip.of) {
        return Err(refused(&format!("no {WRITES} of its tenure")));
    }
    match entered(dir, ordinal, base)? {
        true => Ok(true),
        false => Err(refused("no tenure record of that start")),
    }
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
