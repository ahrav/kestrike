//! A completed workspace receipt binds `peak-rss.txt`, the lane's record of each test process's
//! peak resident memory. [`peak_gap`] applies [`crate::peak_rss::own_verdict`] to the bytes the
//! receipt binds.

use std::ffi::OsStr;
use std::path::Path;

use super::fault::Fault;
use super::workspace::bound_bytes;
use crate::json::{Integer, Text, Value};
use crate::peak_rss::own_verdict;
use crate::text::text;

const RECORD: &str = "peak-rss.txt";

const UNDECLARED: &str = "scripts/rust-lane.sh declares no COMPILER_PEAK_MIB, the bound of the largest process \
                          of a test process's tree";

/// `peak_gap` returns `None` when the receipt binds `peak-rss.txt` and [`own_verdict`] returns zero
/// for every pattern in `processes` under `bound` and `tree_bound`. It returns the
/// sentence `the library's test process has no peak within its bound of <bound> MiB in the
/// peak-rss.txt the receipt binds` where [`bound_bytes`] yields no bytes, and that sentence with
/// `: ` and the verdict's line for the first pattern, in the order of `processes`, whose verdict
/// code is nonzero.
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
    let gap = text!(
        "the library's test process has no peak within its bound of ",
        *bound,
        " MiB in the peak-rss.txt the receipt binds"
    );
    let Some(record) = bound_bytes(evidence, inputs, RECORD)? else {
        return Ok(Some(gap));
    };
    let Some(tree_bound) = tree_bound else {
        return Ok(Some(text!(gap, ": ", UNDECLARED)));
    };
    let refused = processes.iter().find_map(|process| {
        let (code, line) = own_verdict(&record, OsStr::new(RECORD), process, bound, tree_bound);
        (code != 0).then_some(line)
    });
    Ok(refused.map(|line| text!(gap, ": ", line)))
}
