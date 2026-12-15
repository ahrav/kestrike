//! A completed workspace receipt binds `peak-rss.txt`, the lane's record of each test process's
//! peak resident memory. [`peak_gap`] judges the bytes the receipt binds by
//! [`crate::peak_rss::verdict`], the check the lane's own step runs on the record, so one record
//! has one verdict in the lane and at credit.

use std::ffi::OsStr;
use std::path::Path;

use super::fault::Fault;
use super::workspace::bound_bytes;
use crate::json::{Integer, Text, Value};
use crate::peak_rss::verdict;
use crate::text::text;

const RECORD: &str = "peak-rss.txt";

/// `peak_gap` returns `None` where the bytes of `peak-rss.txt` that `inputs` bind hold, for each
/// pattern of `processes`, a process at or below `bound` MiB by [`verdict`]. It returns the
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
) -> Result<Option<Text>, Fault> {
    let gap = text!(
        "the library's test process has no peak within its bound of ",
        *bound,
        " MiB in the peak-rss.txt the receipt binds"
    );
    let Some(record) = bound_bytes(evidence, inputs, RECORD)? else {
        return Ok(Some(gap));
    };
    let refused = processes.iter().find_map(|process| {
        let (code, line) = verdict(&record, OsStr::new(RECORD), process, bound, None);
        (code != 0).then_some(line)
    });
    Ok(refused.map(|line| text!(gap, ": ", line)))
}
