//! The gated `check`: the cell's check, with its result's format version as text and, under an instant, the
//! verdict of the reading the cycle's second start made.
//!
//! Invariant:
//!
//! - ONE-RESULT: The case prints at most one `RESULT` line, the cell's object with its six members. A status
//!   other than 0 of the cell's check passes through with no line. Under an instant, `ok` is true only where
//!   the cell's `ok` is true and [`reading::fact`] passes the reading of the start the cell judged.

use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::binding::Host;
use super::super::cell::channel::Call;
use super::super::cell::commands::{self, Var, answering, own_euid, remote, told};
use super::super::cell::exercise::{Exercise, last_start};
use super::super::cell::inputs::Reader;
use super::super::cell::measure::{clock_us, tagged};
use super::super::cell::pattern::Pattern;
use super::super::cell::rules::Opening;
use super::super::cell::tools::Printed;
use super::commands::{named, usage};
use super::instant::Instant;
use super::reading::{self, Start, UNREAD};

pub(crate) fn check_command(var: Var<'_>) -> i32 {
    let caller = (own_euid(), &Host::system());
    check_under(
        var,
        (0, caller),
        (answering, remote),
        &mut clock_us,
        &mut Printed,
    )
}

/// `check_under` runs the cell's check over its own seams with a buffer as its writer and prints the gated
/// result to `out`. It returns 2 for words the gated start refuses, the cell's status where that is not 0,
/// with nothing printed, and 1 where the cell's output or `out` fails; else 0, whatever the result's `ok`.
pub(crate) fn check_under<C: Call>(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    seams: (
        impl FnOnce(&Path) -> Result<bool, String>,
        impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<C, String>,
    ),
    clock: &mut dyn FnMut() -> Option<u64>,
    out: &mut impl Write,
) -> i32 {
    let instant = match named(var) {
        Ok(instant) => instant,
        Err(why) => return usage(&why),
    };
    let mut cell = Vec::new();
    match commands::check_as(var, caller, seams, clock, &mut cell) {
        0 => gated(var, instant, &cell, out),
        exit => exit,
    }
}

/// `gated` prints the gated result for the output `cell` of a cell's check that ended 0, under the words of
/// `var`. A check that names an `instant` reads the cycle's reading; under the control arm and with no
/// instant it reads none. It returns 0 for the lines printed and 1, with the reason told, where they are not.
pub(crate) fn gated(
    var: Var<'_>,
    instant: Option<Instant>,
    cell: &[u8],
    out: &mut impl Write,
) -> i32 {
    let read = instant.map(|_| read(var));
    match printed(cell, read.as_ref(), out) {
        Ok(()) => 0,
        Err(why) => {
            told(format_args!("{why}"));
            1
        }
    }
}

/// What a check under an instant reads of the cycle's reading: the first failing fact, or none, and the
/// report's line where a report stands.
pub(crate) struct Read {
    pub(crate) fact: Option<&'static str>,
    pub(crate) line: Option<String>,
}

/// `read` reads the reading for the start the cell's check judged: the last start of the state directory the
/// words of `var` name, of their run and cycle. Words or a directory that do not read give [`UNREAD`].
fn read(var: Var<'_>) -> Read {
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
        return Read {
            fact: Some(UNREAD),
            line: None,
        };
    };
    let standing = reading::standing(&dir);
    let fact = match &standing {
        Ok(Some(report)) => report.fact(&by),
        Ok(None) | Err(_) => Some(UNREAD),
    };
    Read {
        fact,
        line: standing.ok().flatten().map(|report| report.line()),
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
        .and_then(|cell| resulted(&cell, read.and_then(|read| read.fact)))
        .ok_or("the cell's result states no format version and verdict")?;
    let report = read.and_then(|read| read.line.as_deref());
    let written = tagged(out, "RESULT", &result.to_string())
        .and_then(|()| tagged(out, "CLOCK", clock))
        .and_then(|()| match report {
            Some(report) => tagged(out, READING_TAG, report.trim_end()),
            None => Ok(()),
        });
    written.map_err(|error| format!("standard output: {:?}", error.kind()))
}

/// The tag of the line that states the report of the reading, `cell-reading`, behind a check's `CLOCK` line.
pub(crate) const READING_TAG: &str = "READING";
