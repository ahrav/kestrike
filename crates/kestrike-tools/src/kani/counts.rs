//! The count of checks of each harness that one whole run measured: the numbers that the declaration's
//! `checks` member holds.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::RUN_RECORD;
use super::compare::compared_run;
use super::declaration::{Declaration, batch_files, batches, declaration_with_unlisted};
use super::evidence::{Entry, Evidence};
use super::judge::{located, recorded_batches};
use super::output::{HarnessResult, judge_batch};
use super::run::{check_run, names_batch_file};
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
/// say which, read once: [`of_a_profile`] takes a lane's and [`of_an_arm`] a comparison's. The run passes
/// each check of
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
    let first = |kind: fn(&OsStr) -> bool| names.iter().filter(|name| kind(name)).min();
    let results = match (first(of_a_profile), first(of_an_arm)) {
        (Some(_), None) => of_the_lane(&held, &names, &expected)?,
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

/// Whether `name` is a file that the lane `kani` writes for a run and clears ahead of the next one: the files
/// of a batch, its end and its build's record, the run record and the list of harnesses. The lane's build
/// directory, `kani-target`, is none of them.
fn of_a_profile(name: &OsStr) -> bool {
    let stem = |name: &str| name == "kani" || name.starts_with("kani-");
    names_batch_file(&Text::from_os(name))
        || name.to_str().is_some_and(|name| {
            [RUN_RECORD, "kani-run.json.tmp", "kani-list.json"].contains(&name)
                || name.strip_suffix(".end").is_some_and(stem)
                || name.strip_suffix(".d").is_some_and(stem)
        })
}

/// Whether `name` is a file that `kani-compare` writes for its runs and its report.
fn of_an_arm(name: &OsStr) -> bool {
    let parts = name.to_str().and_then(|name| name.rsplit_once('.'));
    parts.is_some_and(|(stem, kind)| match stem {
        "compare" => ["json", "txt"].contains(&kind),
        "compare-without" | "compare-with" => {
            ["argv", "txt", "exit", "end", "json"].contains(&kind)
        }
        _ => false,
    })
}

fn of_the_lane(
    evidence: &Evidence,
    names: &[OsString],
    expected: &Declaration,
) -> Result<Results, Error> {
    let record = evidence.json(RUN_RECORD)?;
    let profile = match lookup(&record, "profile") {
        Ok(Some(Value::String(profile))) => profile.to_string(),
        _ => return Err(tool_failure(format!("{RUN_RECORD} names no profile"))),
    };
    let planned = batches(expected, Some(&profile))?;
    let files = batch_files(planned.len());
    let run = check_run(evidence, &profile, planned.len())?;
    let recorded = recorded_batches(evidence, names, expected, &planned, &files, &profile, &run)?;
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
