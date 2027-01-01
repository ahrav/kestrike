//! The count of checks of each harness that one whole run measured: the numbers that the declaration's
//! `checks` member holds.

use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::RUN_RECORD;
use super::compare::compared_run;
use super::declaration::{Declaration, batch_files, batches, declaration_with_unlisted};
use super::evidence::{Entry, Evidence};
use super::judge::{located, recorded_batches};
use super::output::{HarnessResult, judge_batch};
use super::run::check_run;
use crate::genmc::refusal::{Error, lookup, tool_failure};
use crate::json::{self, Value};
use crate::text::Text;

/// The output of a comparison's run under the CBMC arguments, the arguments of the lane's own runs.
const COMPARED: &str = "compare-with.txt";

/// The counts of the harnesses that a run measured.
#[derive(Debug)]
pub struct Counted {
    /// The `checks` member with the measured harnesses alone, one a line.
    pub member: String,
    /// How many declared harnesses the run did not measure, and how many are declared.
    pub left: (usize, usize),
}

/// `counts` reads the counts of one whole run in `evidence`: a run of the lane `kani`, by its run record, or
/// the run of `kani-compare` under the CBMC arguments, by its command and exit. The names of the directory
/// say which: a lane's files start with `kani`, a comparison's with `compare`. The run passes each check of
/// the judge that reads its output, but the one of the stored counts, so a run that this one check refused
/// gives its counts. It does not say at which revision the run was made.
///
/// # Errors
///
/// `counts` gives a tool failure for evidence with no file of either kind or with files of both, and
/// propagates the errors of the declaration's reader, of the run's or the comparison's records and of
/// [`judge_batch`].
pub fn counts(top: &Path, evidence: &Path) -> Result<Counted, Error> {
    let mut expected = declaration_with_unlisted(top)?;
    for harness in expected.harnesses.values_mut() {
        harness.checks = None;
    }
    let held = Evidence::new(evidence);
    let names = held.names()?;
    let first = |kind: &[u8]| {
        names
            .iter()
            .filter(|name| name.as_bytes().starts_with(kind))
            .min()
    };
    let results = match (first(b"kani"), first(b"compare")) {
        (Some(_), None) => of_the_lane(&held, &expected)?,
        (None, Some(_)) => of_a_comparison(evidence, &held, &expected)?,
        (Some(lane), Some(compared)) => {
            return Err(tool_failure(format!(
                "the evidence holds {} of the lane kani and {} of kani-compare; counts reads one run",
                Text::from_os(lane),
                Text::from_os(compared)
            )));
        }
        (None, None) => {
            return Err(tool_failure(
                "the evidence holds no run of the lane kani and none of kani-compare".to_owned(),
            ));
        }
    };
    let lines: Vec<String> = results
        .iter()
        .map(|(name, result)| {
            let name = json::line(&Value::String(Text::from(name.as_str())));
            format!("    {name}: {}", result.checks)
        })
        .collect();
    let declared = expected.harnesses.len();
    Ok(Counted {
        member: format!("  \"checks\": {{\n{}\n  }},\n", lines.join(",\n")),
        left: (declared - results.len(), declared),
    })
}

type Results = Vec<(String, HarnessResult)>;

fn of_the_lane(evidence: &Evidence, expected: &Declaration) -> Result<Results, Error> {
    let record = evidence.json(RUN_RECORD)?;
    let profile = match lookup(&record, "profile") {
        Ok(Some(Value::String(profile))) => profile.to_string(),
        _ => return Err(tool_failure(format!("{RUN_RECORD} names no profile"))),
    };
    let planned = batches(expected, Some(&profile))?;
    let files = batch_files(planned.len());
    let run = check_run(evidence, &profile, planned.len())?;
    let recorded = recorded_batches(evidence, expected, &planned, &files, &profile, &run)?;
    let mut results = Results::new();
    for (at, (names, (code, text))) in planned.iter().zip(&recorded).enumerate() {
        let judged = judge_batch(expected, &version(expected), names, *code, text);
        results.extend(located(judged, at + 1, files.len())?);
    }
    results.sort_by(|(left, _), (right, _)| left.cmp(right));
    Ok(results)
}

fn of_a_comparison(
    directory: &Path,
    evidence: &Evidence,
    expected: &Declaration,
) -> Result<Results, Error> {
    let (names, _) = compared_run(directory, expected, "with")?;
    let entry = evidence.file(COMPARED)?;
    let Some(Entry::File { bytes, .. }) = entry.as_deref() else {
        return Err(tool_failure(format!(
            "the evidence holds no regular file {COMPARED}"
        )));
    };
    let text = String::from_utf8_lossy(bytes);
    let results = judge_batch(expected, &version(expected), &names, 0, &text)?;
    Ok(results.into_iter().collect())
}

/// The line that the declared Kani writes ahead of its output.
fn version(expected: &Declaration) -> Text {
    Text::from(format!(
        "Kani Rust Verifier {} (cargo plugin)",
        expected.kani
    ))
}

#[cfg(test)]
#[path = "counts_tests.rs"]
mod tests;
