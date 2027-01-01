//! The count of checks of each harness, read from the terse output of a run: the numbers that the
//! declaration's `checks` member holds.

use super::declaration::declaration_with_unlisted;
use super::evidence::{Entry, Evidence};
use super::is_batch_file;
use super::output::{blocks, summaries};
use crate::genmc::refusal::{Error, tool_failure};
use crate::json::Integer;
use std::path::Path;

/// The output of a comparison's run under the CBMC arguments, the arguments of the lane's own runs.
const COMPARED: &str = "compare-with.txt";

/// `counts` prints the `checks` member of the declaration under `top`, a harness a line, with the count
/// that a run recorded in `evidence` reports in place of the stored one. It reads the batch outputs of the
/// lane `kani` and the output of `kani-compare` under the CBMC arguments, also where the run's judgment
/// refused a count.
///
/// # Errors
///
/// `counts` propagates the errors of the declaration's reader, of the evidence's reads and of [`blocks`]
/// and [`summaries`]. It gives a tool failure for evidence with no such output, for an output that is not
/// UTF-8, for a harness the declaration lacks and for a harness without one check summary or with a failed
/// check.
pub fn counts(top: &Path, evidence: &Path) -> Result<String, Error> {
    let expected = declaration_with_unlisted(top)?;
    let evidence = Evidence::new(evidence);
    let mut counted = expected.harnesses;
    let mut read = false;
    let mut names = evidence.names()?;
    names.sort();
    for name in names.iter().filter_map(|name| name.to_str()) {
        if name != COMPARED && !(is_batch_file(name) && name.ends_with(".txt")) {
            continue;
        }
        let Some(entry) = evidence.file(name)? else {
            continue;
        };
        let Entry::File { bytes, .. } = &*entry else {
            continue;
        };
        let text = std::str::from_utf8(bytes)
            .map_err(|error| tool_failure(format!("{name} is not UTF-8: {error}")))?;
        for (harness, lines) in blocks(text)?.found {
            let checks = summaries(&lines, "failed", &harness, "check summary")?;
            let &[[0, total, ..]] = checks.as_slice() else {
                return Err(tool_failure(format!(
                    "{harness} has no one summary of checks that all hold in {name}"
                )));
            };
            let Some(declared) = counted.get_mut(&harness) else {
                return Err(tool_failure(format!(
                    "{name} reports {harness}, which the declaration lacks"
                )));
            };
            declared.checks = Some(Integer::from(total));
            read = true;
        }
    }
    if !read {
        return Err(tool_failure(
            "the evidence holds no result of a Kani run".to_owned(),
        ));
    }
    let lines: Vec<String> = counted
        .iter()
        .filter_map(|(name, harness)| Some(format!("    \"{name}\": {}", harness.checks.as_ref()?)))
        .collect();
    Ok(format!("  \"checks\": {{\n{}\n  }},\n", lines.join(",\n")))
}

#[cfg(test)]
#[path = "counts_tests.rs"]
mod tests;
