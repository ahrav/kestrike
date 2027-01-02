//! A completed workspace receipt binds `peak-rss.txt`, the lane's record of each test process's
//! peak resident memory. [`peak_gap`] applies [`crate::peak_rss::own_verdict`] to the bytes the
//! receipt binds.
//!
//! Invariant: [`failed_tests_exit`] says yes only for a record that agrees with the bound run
//! log row for row but for exits of test processes whose tests failed, each of one program
//! that the log starts once. The row judge passes over no other gap of the record.

use std::ffi::OsStr;
use std::path::Path;

use super::fault::Fault;
use super::workspace::bound_bytes;
use crate::json::{Integer, Text, Value};
use crate::peak_rss::{own_verdict, unrun};
use crate::selector::{executable_of, read_bytes, target_of};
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

/// The words by which [`unrun`] closes its gap of a row that did not exit 0.
const NOT_EXIT_0: &str = "), which did not exit 0";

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
    let unrun = processes
        .iter()
        .find_map(|process| unrun(&record, OsStr::new(RECORD), process, &ran));
    Ok(unrun.map(|line| text!(gap, ": ", line)))
}

/// `fields` is the executable's name and the end of `row`, a row of the record: its first two
/// fields of three or more that tabs part.
fn fields(row: &str) -> Option<(&str, &str)> {
    let (binary, rest) = row.split_once('\t')?;
    Some((binary, rest.split_once('\t')?.0))
}

/// `failed_tests_exit` says whether `reason` is [`run_gap`]'s gap of a row that did not exit
/// 0 over a record whose every such row is the exit of a test process whose tests failed, and
/// which holds no other gap. It looks once at the rows of the record that the receipt binds
/// in `evidence`, beside the `Running` lines of the bound run log, and says yes where a row
/// did not end as `exit 0`, each row names an executable that the log starts as often as
/// the record holds a row of it, each started executable has a row, and each row that did
/// not end as `exit 0` ended by an exit status and stands once, for an executable that the
/// log starts once, under a target that the log starts once and that `failed` names: the
/// targets under which the receipt's derivation read a failed name. A target that two
/// `Running` lines name tells no one run's failed tests, so where two rows could be meant
/// the answer is no. A record that is no text, or that holds a row of fewer than three
/// fields, is no such record.
///
/// # Errors
///
/// `failed_tests_exit` returns the fault of [`bound_bytes`].
pub(super) fn failed_tests_exit(
    evidence: &Path,
    inputs: &Value,
    reason: &str,
    failed: &[Text],
) -> Result<bool, Fault> {
    let row = reason.strip_prefix(GAP);
    let row = row.and_then(|reason| reason.strip_prefix(": "));
    if !row.is_some_and(|row| row.starts_with(RECORD) && row.ends_with(NOT_EXIT_0)) {
        return Ok(false);
    }
    let record = bound_bytes(evidence, inputs, RECORD)?;
    let log = bound_bytes(evidence, inputs, LOG)?.map(|log| read_bytes(LOG, log));
    let (Some(record), Some(Ok(log))) = (record, log) else {
        return Ok(false);
    };
    let rows: Option<Vec<(&str, &str)>> = str::from_utf8(&record)
        .ok()
        .and_then(|rows| rows.split_terminator('\n').map(fields).collect());
    let Some(rows) = rows else {
        return Ok(false);
    };
    let started = started(&log);
    let held = |binary: &str| rows.iter().filter(|(row, _)| *row == binary).count();
    let runs = |binary: &str| started.iter().filter(|(ran, _)| *ran == binary).count();
    let failed = |binary: &str| {
        let target = started.iter().find(|(ran, _)| *ran == binary);
        target.is_some_and(|(_, target)| {
            let named = started.iter().filter(|(_, other)| other == target);
            named.count() == 1 && failed.iter().any(|name| *name == target.as_str())
        })
    };
    let agrees = |(binary, end): &(&str, &str)| match *end {
        "exit 0" => held(binary) == runs(binary),
        end => end.starts_with("exit ") && held(binary) == 1 && runs(binary) == 1 && failed(binary),
    };
    let rowed = |(ran, _): &(&str, String)| held(ran) > 0;
    let unmet = rows.iter().any(|(_, end)| *end != "exit 0");
    Ok(unmet && rows.iter().all(agrees) && started.iter().all(rowed))
}
