//! The gated `check`: the cell's check, with its result's format version as text and, under an instant, the
//! verdict of the reading the cycle's second start made.
//!
//! Invariant:
//!
//! - ONE-RESULT: The case prints at most one `RESULT` line, the cell's object with its six members. A status
//!   other than 0 of the cell's check passes through with no line. Under an instant, `ok` is true only where
//!   the cell's `ok` is true and [`reading::Report::fact`] passes the reading of the start the cell judged.

use std::io::Write;

use serde_json::{Value, json};

use super::super::cell::binding::Host;
use super::super::cell::commands::{self, Var, answering, own_euid, remote, told};
use super::super::cell::exercise::last_start;
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::measure::{clock_us, tagged};
use super::super::cell::tools::Printed;
use super::commands::{named, usage, written};
use super::hold::Armed;
use super::instant::Instant;
use super::reading::{self, Start, UNREAD};

/// The gated check's command: [`check_by`] over the cell's own check with its own seams.
pub(crate) fn check_command(var: Var<'_>) -> i32 {
    let caller = (0, (own_euid(), &Host::system()));
    let cell = |printed: &mut Vec<u8>| {
        commands::check_as(var, caller, (answering, remote), &mut clock_us, printed)
    };
    check_by(var, cell, &mut Printed)
}

/// `check_by` runs the cell's check `cell` with a buffer as its writer and prints the gated result to `out`.
/// It returns 2, with `cell` not run, for an arm's or an instant's word the gated start refuses; the status of
/// `cell` where that is not 0, with nothing printed; and behind a status of 0 what [`judged`] returns.
pub(crate) fn check_by(
    var: Var<'_>,
    cell: impl FnOnce(&mut Vec<u8>) -> i32,
    out: &mut impl Write,
) -> i32 {
    let instant = match named(var) {
        Ok(instant) => instant,
        Err(why) => return usage(&why),
    };
    let mut printed = Vec::new();
    match cell(&mut printed) {
        0 => judged(var, instant, &printed, out),
        exit => exit,
    }
}

/// `judged` prints the gated result for the output `cell` of a cell's check that ended 0, under the words of
/// `var`. A check that names an `instant` reads the cycle's reading; under the control arm and with no
/// instant it reads none. It returns 0 for the lines printed and 1, with the reason told, where they are not.
pub(crate) fn judged(
    var: Var<'_>,
    instant: Option<Instant>,
    cell: &[u8],
    out: &mut impl Write,
) -> i32 {
    let read = instant.map(|instant| read(var, instant));
    match printed(cell, read.as_ref(), out) {
        Ok(()) => 0,
        Err(why) => {
            told(format_args!("{why}"));
            1
        }
    }
}

/// What a check under an instant reads of the cycle's reading.
pub(crate) enum Read {
    /// No report of a reading stands, the entry at its name does not read or is no report's line, or the
    /// words that name the state directory, the run and the cycle do not read.
    Missing,
    /// The report that stands: its line, and the first fact of it that fails, or none.
    Stands {
        line: String,
        fact: Option<&'static str>,
    },
}

impl Read {
    fn fact(&self) -> Option<&'static str> {
        match self {
            Self::Missing => Some(UNREAD),
            Self::Stands { fact, .. } => *fact,
        }
    }
}

/// `read` reads the reading for the start the cell's check judged: the last start of the state directory the
/// words of `var` name, of their run and cycle. It replays the writes record beside the report, so the report
/// is held to the start and the count of pieces the record states. The record counts as one that does not
/// replay where the check does not admit it as the cycle's second start does, or where the report is not of
/// it: a record whose header states another instant than `instant`, the one the check's words name, or whose
/// writer left no start record or no tenure record; one that is not, by the digest of its bytes, the record
/// the report states it replayed; and a report that does not state the digest of the start record that
/// stands for its start, which another start of the same ordinal would have left.
fn read(var: Var<'_>, instant: Instant) -> Read {
    let reader = Reader(var);
    let checked = reader.path("STATE").ok().and_then(|dir| {
        let by = Start {
            run: reader.run().ok()?,
            cycle: reader.number("CYCLE").ok()?,
            ordinal: last_start(&dir).ok()?,
        };
        Some((dir, by))
    });
    let Some((dir, by)) = checked else {
        return Read::Missing;
    };
    let Ok(Some(report)) = reading::standing(&dir) else {
        return Read::Missing;
    };
    let base = Base {
        run: by.run.clone(),
        cycle: by.cycle,
        ..super::authority::based(dir.clone())
    };
    let launch = reading::launched(&dir, by.ordinal);
    let declared = reading::record(&dir, &by)
        .ok()
        .filter(|replay| {
            let writer = Armed::Later(instant, replay.header.ordinal);
            replay.header.instant == instant
                && written(writer, &base).is_ok()
                && report.writes.as_ref() == Some(&replay.sha256)
                && launch.is_some()
                && report.started == launch
        })
        .map(|replay| (replay.header.ordinal, replay.judged.len() as u64));
    Read::Stands {
        line: report.line(),
        fact: report.fact(&by, declared),
    }
}

/// `resulted` is the gated result for the cell's result object `cell`: the same members, with `format_version`
/// as its decimal text. Where the cell's `ok` is true and the reading has a failing `fact`, `ok` is false and
/// `reason_code` is that fact. `None` for an object whose `format_version` is no whole number or whose `ok` is
/// no boolean.
pub(crate) fn resulted(cell: &Value, fact: Option<&str>) -> Option<Value> {
    let mut result = cell.clone();
    result["format_version"] = json!(cell["format_version"].as_u64()?.to_string());
    if let (true, Some(fact)) = (cell["ok"].as_bool()?, fact) {
        result["ok"] = json!(false);
        result["reason_code"] = json!(fact);
    }
    Some(result)
}

/// The tag of the line that states the report of the reading, `cell-reading`, behind a check's `CLOCK` line.
pub(crate) const READING_TAG: &str = "READING";

/// `printed` reads the `RESULT` and `CLOCK` lines of the cell's check from `cell` and writes the gated ones to
/// `out`: the `RESULT` line of [`resulted`], the cell's `CLOCK` line as it stands and, where a check under an
/// instant found a report, that report as one `READING` line.
///
/// # Errors
///
/// The reason, where `cell` holds no one line of each tag, where its result is no object [`resulted`] takes,
/// and where `out` fails.
pub(crate) fn printed(
    cell: &[u8],
    read: Option<&Read>,
    out: &mut impl Write,
) -> Result<(), String> {
    let text = std::str::from_utf8(cell).map_err(|_| "the cell's check printed no text")?;
    let lined = |tag: &str| {
        let mut lines = (text.lines()).filter_map(|line| line.strip_prefix(tag)?.strip_prefix(' '));
        let line = lines.next().filter(|_| lines.next().is_none());
        line.ok_or_else(|| format!("the cell's check printed no one {tag} line"))
    };
    let (result, clock) = (lined("RESULT")?, lined("CLOCK")?);
    let result = (serde_json::from_str::<Value>(result).ok())
        .and_then(|cell| resulted(&cell, read.and_then(Read::fact)))
        .ok_or("the cell's result states no format version and verdict")?;
    let written = tagged(out, "RESULT", &result.to_string())
        .and_then(|()| tagged(out, "CLOCK", clock))
        .and_then(|()| match read {
            Some(Read::Stands { line, .. }) => tagged(out, READING_TAG, line.trim_end()),
            Some(Read::Missing) | None => Ok(()),
        });
    written.map_err(|error| format!("standard output: {:?}", error.kind()))
}
