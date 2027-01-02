//! A completed workspace receipt binds `peak-rss.txt`, the lane's record of each test process's
//! peak resident memory. [`peak_gap`] applies [`crate::peak_rss::own_verdict`] to the bytes the
//! receipt binds, and [`run_gap`] holds the record's rows to the executables that the bound
//! run log names.
//!
//! Invariant: [`run_gap`] sets a row aside only where it names a test process that ended by an
//! exit status and whose tests failed, by the summaries of the bound run log, and names such a
//! row as the gap only where the record holds no other gap. [`failed_tests_exit`] tells that
//! gap by those two facts, so the row judge passes over no other.

use std::ffi::OsStr;
use std::path::Path;

use super::fault::Fault;
use super::workspace::bound_bytes;
use crate::json::{Integer, Text, Value};
use crate::peak_rss::{own_verdict, unrun};
use crate::selector::{executable_of, parse_summaries, read_bytes, target_of};
use crate::text::{strip_str, text};

const RECORD: &str = "peak-rss.txt";
const LOG: &str = "run.txt";

const GAP: &str =
    "no peak-rss.txt that the receipt binds shows each library test process within its bounds";

const UNDECLARED: &str = "scripts/rust-lane.sh declares no LIBRARY_TREE_PEAK_MIB, the bound of the largest \
                          process of a test process's tree";
const UNLISTED: &str = "scripts/rust-lane.sh lists no test process in UNIT_TEST_PROCESSES";
const UNBOUND_LOG: &str = "the receipt binds no run.txt that names the executables the run started";
const UNREAD_LOG: &str = "the bound run.txt is no text that the selection judge reads";

/// The words of [`unrun`] around the binary and the end of a row that did not exit 0.
const FAILED_ROW: (&str, &str) = (" holds a row of ", "), which did not exit 0");

/// `peak_gap` returns `None` when the receipt binds `peak-rss.txt`, `tree_bound` is `Some`, and
/// [`own_verdict`] returns zero under `bound` and `tree_bound` for every pattern in a nonempty
/// `processes` slice. It returns [`GAP`] where [`bound_bytes`] yields no bytes. It returns `GAP`,
/// `: ` and [`UNDECLARED`] where `tree_bound` is `None`, and `GAP`, `: ` and [`UNLISTED`] where
/// `processes` is empty. Otherwise it returns `GAP`, `: ` and the verdict's line for the first
/// pattern, in the order of `processes`, whose verdict code is nonzero.
///
/// # Errors
///
/// `peak_gap` returns the fault of [`bound_bytes`].
pub fn peak_gap(
    evidence: &Path,
    inputs: &Value,
    processes: &[&OsStr],
    bound: &Integer,
    tree_bound: Option<&Integer>,
) -> Result<Option<Text>, Fault> {
    let gap = Text::from(GAP);
    let Some(record) = bound_bytes(evidence, inputs, RECORD)? else {
        return Ok(Some(gap));
    };
    let Some(tree_bound) = tree_bound else {
        return Ok(Some(text!(gap, ": ", UNDECLARED)));
    };
    if processes.is_empty() {
        return Ok(Some(text!(gap, ": ", UNLISTED)));
    }
    let refused = processes.iter().find_map(|process| {
        let (code, line) = own_verdict(&record, OsStr::new(RECORD), process, bound, tree_bound);
        (code != 0).then_some(line)
    });
    Ok(refused.map(|line| text!(gap, ": ", line)))
}

/// `started` is each executable that a `Running` line of `log` names, by its file's name, beside
/// the target that the selection judge reads of that line.
fn started(log: &Text) -> Vec<(&str, String)> {
    let words = log.to_str().unwrap_or_default();
    let headers = log.line_ranges().map(|line| strip_str(&words[line]));
    headers
        .filter(|header| header.starts_with("Running "))
        .filter_map(|header| Some((executable_of(header)?, target_of(header)?)))
        .map(|(path, target)| (path.rsplit('/').next().unwrap_or(path), target))
        .collect()
}

/// `failed` is each executable of `started` whose target holds a failed test by the summaries
/// of `log`, which is the run that `started` was read of. A log whose summaries the selection
/// judge refuses names none.
fn failed<'a>(log: &Text, started: &[(&'a str, String)]) -> Vec<&'a str> {
    let summaries = parse_summaries(log).unwrap_or_default();
    let holds = |target: &String| {
        let held = summaries.iter().find(|(name, _)| name == target);
        held.is_some_and(|(_, summary)| !summary.failed_names().is_empty())
    };
    let failed = started.iter().filter(|(_, target)| holds(target));
    failed.map(|(executable, _)| *executable).collect()
}

/// `exited` is the status of `end` where it reads `exit <N>` as the record's check takes it,
/// with `N` from 1 to 255 and written without a sign or a leading zero.
fn exited(end: &str) -> Option<u8> {
    let digits = end.strip_prefix("exit ")?;
    let status = digits.parse::<u8>().ok().filter(|status| *status != 0)?;
    (status.to_string() == digits).then_some(status)
}

/// `settled` is `record` with the end `exit 0` in each row that names one of `failed` and ends
/// by another exit status, by [`exited`]: the record as it would stand had those processes'
/// tests passed. Every other row, and every other byte of such a row, stands as it is.
fn settled(record: &[u8], failed: &[&str]) -> Vec<u8> {
    let mut settled = Vec::with_capacity(record.len());
    for row in record.split_inclusive(|byte| *byte == b'\n') {
        let fields = str::from_utf8(row).ok().and_then(|row| {
            let (binary, rest) = row.split_once('\t')?;
            let (end, peaks) = rest.split_once('\t')?;
            (failed.contains(&binary) && exited(end).is_some()).then_some((binary, peaks))
        });
        match fields {
            Some((binary, peaks)) => {
                settled.extend_from_slice(format!("{binary}\texit 0\t{peaks}").as_bytes());
            }
            None => settled.extend_from_slice(row),
        }
    }
    settled
}

/// `run_gap` returns `None` where the receipt binds `peak-rss.txt` and `run.txt`, and
/// [`unrun`] finds no gap for a pattern of `processes` between the record's rows and the
/// executables that the `Running` lines of the log name. It returns [`GAP`] where the receipt
/// binds no record, and `GAP`, `: ` and the reason where it binds no log, where the log is no
/// text the selection judge reads, and for the gap of the first pattern, in the order of
/// `processes`, that holds one.
///
/// A row of a test process that ended by an exit status other than 0 and whose tests failed,
/// by [`failed`], is the run's own outcome and no fault of the record. Where the record holds
/// a gap beside such rows, in another row or for another pattern, `run_gap` names that gap:
/// the first that the record holds with those rows set aside, by [`settled`]. So the gap
/// names a row of such a process only where the record holds no other gap.
///
/// # Errors
///
/// `run_gap` returns the fault of [`bound_bytes`].
pub fn run_gap(
    evidence: &Path,
    inputs: &Value,
    processes: &[&OsStr],
) -> Result<Option<Text>, Fault> {
    let gap = Text::from(GAP);
    let Some(record) = bound_bytes(evidence, inputs, RECORD)? else {
        return Ok(Some(gap));
    };
    let Some(log) = bound_bytes(evidence, inputs, LOG)? else {
        return Ok(Some(text!(gap, ": ", UNBOUND_LOG)));
    };
    let Ok(log) = read_bytes(LOG, log) else {
        return Ok(Some(text!(gap, ": ", UNREAD_LOG)));
    };
    let started = started(&log);
    let ran: Vec<&str> = started.iter().map(|(executable, _)| *executable).collect();
    let first = |record: &[u8]| {
        let mut gaps = processes.iter();
        gaps.find_map(|process| unrun(record, OsStr::new(RECORD), process, &ran))
    };
    let Some(whole) = first(&record) else {
        return Ok(None);
    };
    let beside = first(&settled(&record, &failed(&log, &started)));
    Ok(Some(text!(gap, ": ", beside.unwrap_or(whole))))
}

/// `failed_tests_exit` says whether `reason` is the gap of [`run_gap`] for a row of a test
/// process that ended by an exit status other than 0 and whose tests failed, by the run log
/// that the receipt binds in `evidence`: the reason is [`GAP`] with [`unrun`]'s words for such
/// a row, its end is an exit status by [`exited`], and the executable it names is one of
/// [`failed`]. [`run_gap`] names such a row only where the record holds no other gap, so a
/// run with this gap has no fault in its record of the test processes but those tests'
/// failure.
///
/// # Errors
///
/// `failed_tests_exit` returns the fault of [`bound_bytes`].
pub(super) fn failed_tests_exit(
    evidence: &Path,
    inputs: &Value,
    reason: &str,
) -> Result<bool, Fault> {
    let (ahead, behind) = FAILED_ROW;
    let row = reason
        .strip_prefix(GAP)
        .and_then(|reason| reason.strip_prefix(": "))
        .and_then(|reason| reason.strip_prefix(RECORD))
        .and_then(|reason| reason.strip_prefix(ahead))
        .and_then(|reason| reason.strip_suffix(behind))
        .and_then(|row| row.rsplit_once(" ("));
    let Some((binary, _)) = row.filter(|(_, end)| exited(end).is_some()) else {
        return Ok(false);
    };
    let log = bound_bytes(evidence, inputs, LOG)?;
    let Some(Ok(log)) = log.map(|log| read_bytes(LOG, log)) else {
        return Ok(false);
    };
    Ok(failed(&log, &started(&log)).contains(&binary))
}
