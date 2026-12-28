//! A lane's second judgment at aggregation derives the lane's receipt from its evidence at the
//! expected revision, compares the saved receipt with it, and gives the derived receipt to
//! credit. The saved receipt earns credit only where it is the derived one, so the judgment
//! reads the lane's saved `credit.json` at no point.
//!
//! The judgment starts a judge only for a saved receipt that passes [`receipt_object_gap`] and a
//! catalog whose every record passes the catalog's shape rule.

use std::path::Path;

use super::barrier::refused;
use super::checker::{Checker, Run};
use super::credit::Refused;
use super::evidence::named;
use super::fault::Fault;
use super::receipt::{LaneRun, build_receipt, declared_lanes, selection_args};
use super::shapes::receipt_object_gap;
use super::shared::{Crash, same_json};
use crate::json::{Object, Text, Value};
use crate::ownership;
use crate::text::text;

/// The directory of the Quint join's raw shard runs inside its artifact.
const QUINT_SHARDS: &str = "shards";

/// The judgments a lane's second judgment calls outside this module.
pub trait LaneJudges {
    /// # Errors
    ///
    /// `malformed_records` returns a fault where the checkout's committed inputs or the
    /// catalog's records cannot be read.
    fn malformed_records(&self) -> Result<Vec<Refused>, Fault>;

    /// `derive` returns the receipt the judge of `checker` derives from `evidence` at
    /// `revision`, under the profile `module` and for the shard runs of `run`, and whether the
    /// lane's `report.json` is the report of that judgment.
    ///
    /// # Errors
    ///
    /// `derive` returns a crash where the judge derives no receipt.
    fn derive(
        &self,
        checker: &Checker,
        module: Option<&Text>,
        evidence: &Path,
        revision: &Text,
        run: &Run,
    ) -> Result<(Value, bool), Crash>;

    /// `credit` returns the refusals credit gives the records of `job` and `module` against
    /// `receipt` at `revision`.
    ///
    /// # Errors
    ///
    /// `credit` returns a fault where the receipt or the evidence cannot be judged.
    fn credit(
        &self,
        receipt: &Value,
        job: &Text,
        module: Option<&Text>,
        revision: &Text,
        evidence: &Path,
    ) -> Result<Vec<Refused>, Fault>;
}

/// The run a lane's second judgment expects: the committed files it judges against and the
/// revision, run and attempt the workflow passed.
#[derive(Clone, Copy, Debug)]
pub struct Expectation<'a> {
    /// The checkout's top directory.
    pub top: &'a Path,
    /// The value of the committed inventory file.
    pub inventory: &'a Value,
    pub revision: &'a Text,
    pub run: &'a Text,
    pub attempt: &'a Text,
}

fn unbound(reason: Text) -> Refused {
    refused("unbound-input", Value::String(reason))
}

/// `recredit` returns the refusals credit gives the lane of the saved `receipt` when its
/// `evidence` is judged again.
///
/// A Quint artifact with no `shards` directory holds no shard run to judge and is
/// `saved-join-only`. A job with neither a checker judge, a fuzz lane nor [`selection_args`] is
/// `unbound-lane`. For every other lane, the refusals of `judges.malformed_records` are the
/// lane's refusals where there are any, and no judge derives or credits a receipt. Otherwise a
/// checker's receipt comes from `judges.derive` and any other from [`build_receipt`]; the
/// derived receipt takes the saved receipt's `ci`. The refusals are `unbound-input` for a
/// checker's `report.json` that differs from the derived report, `unbound-input` for a saved
/// receipt that differs from the derived one by [`same_json`], and then those of
/// `judges.credit` for the derived receipt. A catalog whose records cannot be read, and a
/// receipt that cannot be derived or credited, is one `unbound-input` with the reason, unless
/// the fault that ended the read, the derivation or the credit is one of
/// [`Fault::found_no_room`].
///
/// # Errors
///
/// `recredit` returns a `Crash` fault with the sentence of [`receipt_object_gap`] for a
/// `receipt` that fails it, before it chooses or calls a judge. It returns a fault where the
/// status of the `shards` directory cannot be read or the inventory's `qualified` lanes are no
/// object of objects. It returns, unchanged, a fault of [`Fault::found_no_room`] that
/// `judges.malformed_records`, the derivation or `judges.credit` ends with: a refused
/// reservation says nothing of the lane's evidence, so it is no refusal of the lane.
pub fn recredit(
    judges: &dyn LaneJudges,
    expected: &Expectation<'_>,
    receipt: &Object,
    evidence: &Path,
) -> Result<Vec<Refused>, Fault> {
    if let Some(gap) = receipt_object_gap(receipt) {
        return Err(Fault::new("Crash", gap));
    }
    let job = match receipt.get("job") {
        Some(Value::String(job)) => job.clone(),
        _ => Text::new(),
    };
    let module = match receipt.get("module") {
        Some(Value::String(module)) => Some(module),
        _ => None,
    };
    if job == "quint" && !ownership::is_dir(&named(evidence, QUINT_SHARDS))? {
        let reason = "the quint artifact holds the join's saved report and manifest and no shards directory to judge";
        return Ok(vec![refused(
            "saved-join-only",
            Value::String(reason.into()),
        )]);
    }
    let checker = job.to_str().and_then(Checker::of);
    if checker.is_none()
        && !declared_lanes(expected.inventory, false)?.contains(&job)
        && selection_args(expected.inventory, &job, module)?.is_none()
    {
        let reason = text!(
            "no judge in this checkout derives the credit of job ",
            job.repr()
        );
        return Ok(vec![refused("unbound-lane", Value::String(reason))]);
    }
    let cannot = |fault: &Fault| {
        unbound(text!(
            "the lane's evidence cannot be judged again: ",
            fault.reason()
        ))
    };
    match judges.malformed_records() {
        Ok(malformed) if malformed.is_empty() => {}
        Ok(malformed) => return Ok(malformed),
        Err(fault) if fault.found_no_room() => return Err(fault),
        Err(fault) => return Ok(vec![cannot(&fault)]),
    }
    let ci = receipt.get("ci").cloned().unwrap_or(Value::Null);
    let derive = || -> Result<(Value, bool), Fault> {
        match checker {
            Some(checker) => {
                let (run, attempt) = (expected.run.to_os(), expected.attempt.to_os());
                let (Some(run), Some(attempt)) = (run, attempt) else {
                    return Err(Fault::new(
                        "ValueError",
                        "the expected run or attempt names no run",
                    ));
                };
                let run = Run::new(&run, &attempt);
                Ok(judges.derive(checker, module, evidence, expected.revision, &run)?)
            }
            None => {
                let empty = Object::new();
                let lane = LaneRun {
                    top: expected.top,
                    inventory: expected.inventory,
                    job: &job,
                    module,
                    revision: expected.revision,
                    ci: &empty,
                };
                Ok((build_receipt(&lane, evidence)?, true))
            }
        }
    };
    let judged = derive().and_then(|(derived, reported)| {
        let Value::Object(mut derived) = derived else {
            return Err(Fault::new("TypeError", "the derived receipt is no object"));
        };
        derived.insert("ci", ci);
        let derived = Value::Object(derived);
        let judged = judges.credit(&derived, &job, module, expected.revision, evidence)?;
        Ok((derived, reported, judged))
    });
    let (derived, reported, judged) = match judged {
        Ok(judged) => judged,
        Err(fault) if fault.found_no_room() => return Err(fault),
        Err(fault) => return Ok(vec![cannot(&fault)]),
    };
    let mut refusals = Vec::new();
    if !reported {
        refusals.push(unbound(Text::from(
            "report.json differs from the report derived from the evidence",
        )));
    }
    if !same_json(&Value::Object(receipt.clone()), &derived) {
        refusals.push(unbound(Text::from(
            "the receipt differs from the receipt derived from the evidence",
        )));
    }
    refusals.extend(judged);
    Ok(refusals)
}

#[cfg(test)]
#[path = "rejudge_tests.rs"]
mod tests;
