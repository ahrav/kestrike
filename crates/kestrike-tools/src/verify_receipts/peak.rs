//! A completed workspace receipt binds `peak-rss.txt`, the lane's record of each test process's
//! peak resident memory. [`peak_gap`] applies [`crate::peak_rss::own_verdict`] to the bytes the
//! receipt binds.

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
    let words = log.to_str().unwrap_or_default();
    let ran: Vec<&str> = log
        .line_ranges()
        .map(|line| strip_str(&words[line]))
        .filter(|header| header.starts_with("Running ") && target_of(header).is_some())
        .filter_map(executable_of)
        .map(|path| path.rsplit('/').next().unwrap_or(path))
        .collect();
    let unrun = processes
        .iter()
        .find_map(|process| unrun(&record, OsStr::new(RECORD), process, &ran));
    Ok(unrun.map(|line| text!(gap, ": ", line)))
}
