//! [`Quint`] is the arm of `row` for the Quint lane. It judges a row over one record of the job
//! `quint` from the evidence of a stored lane run, and gives the row's mutant its verdict by the
//! one control of the record that declares the mutant's replacement.
//!
//! The entry of a case in a credited detail line is `<case>: <declared outcome>`, the outcome
//! as the checkout's Quint runner declares it for the case, which is the text the catalog holds
//! a control's violation to. The arm runs no recipe of its lane, so a row of the lane names
//! its lane run's evidence with `EVIDENCE`.
//!
//! The lane's own run is the mutant's run: each control of a Quint record is a case that makes
//! its replacements in a copy of its model and expects the violation they cause. Behind a
//! live judgment that credited the record, the lane's run gave every control of the record its
//! declared outcome. So the arm reruns nothing: it names the control whose case is the row's
//! mutant.
//!
//! Invariants: the arm starts no child but the listing of the runner's cases and makes no
//! copy. A rejection names a control of the row's record whose case the runner lists once,
//! declares the row's replacement and no other, makes it in the file at the mutant's path and
//! expects a violation, and the rejection's line holds the row's expected text. A row with
//! no such control, or with two, is refused: the arm guesses at no control.

use std::path::Path;

use super::admit::{CATALOG, Checkout};
use super::checker::QUINT;
use super::fault::Fault;
use super::pointer::family_model;
use super::pointer_items::listed_case;
use super::pointer_links::record;
use super::quint_cases::Listed;
use super::row::{Arm, Run, Verdict};
use super::row_copy::Scratch;
use super::row_receipt::{Outcome, refusal};
use crate::json::Value;

#[cfg(test)]
#[path = "row_quint_tests.rs"]
mod tests;

/// The outcome a case expects where its replacements break the property it is judged by.
const VIOLATION: &str = "violation";

/// The arm of the Quint lane.
pub(super) struct Quint;

/// `rejection` is the line by which the lane's run rejects the row's mutant: `control <case>:
/// <declared outcome>`, for the one control of the row's record that is the mutant. A control
/// is the mutant where its case declares one replacement, of the mutant's old text by its new
/// text, and the model file its family names is the mutant's path. A case that declares a
/// further replacement is another mutant than the row's one line, and a control that the
/// record names twice is one control.
///
/// # Errors
///
/// The judge selects no record, or the catalog holds none of that id; a control of the record
/// names no case, or a case that the runner lists not once; no control is the mutant, or two
/// are; the mutant's control expects no violation, so the lane's run rejects nothing by it; and
/// the line does not hold the row's expected text.
fn rejection(run: &Run<'_>) -> Result<String, Fault> {
    let (path, old, new) = (run.mutant.path, run.mutant.old, run.mutant.new);
    let Some(id) = run.judge.record() else {
        let exact = "the arm of the job quint judges a record, and the judge selects exact tests";
        return Err(refusal(exact));
    };
    let Some(Value::Object(held)) = record(&run.checkout.catalog, id)? else {
        return Err(refusal(format!("{CATALOG} holds no record {id}")));
    };
    let controls = match held.get("controls") {
        Some(Value::Array(controls)) => controls.as_slice(),
        _ => &[],
    };
    let listed = run.checkout.quint.cases()?;
    let mut mutants: Vec<&Listed> = Vec::new();
    for control in controls {
        let case = match control {
            Value::Object(control) => control.get("test"),
            _ => None,
        };
        let Some(Value::String(case)) = case else {
            return Err(refusal(format!(
                "a control of the record {id} names no case, so the arm reads no replacement of it"
            )));
        };
        let found = listed_case(listed, case).map_err(|reason| {
            refusal(format!(
                "the arm reads a control of the record {id} of no one case: {reason}"
            ))
        })?;
        let declares = matches!(
            found.replacements.as_slice(),
            [(was, now)] if was == old && now == new
        );
        let named = mutants.iter().any(|mutant| mutant.name == found.name);
        if declares && !named && family_model(&found.family) == path {
            mutants.push(found);
        }
    }
    let found = match mutants[..] {
        [found] => found,
        [] => {
            return Err(refusal(format!(
                "no control of the record {id} declares the replacement of the mutant's old text by its new text, and no other, in {path}"
            )));
        }
        [first, second, ..] => {
            return Err(refusal(format!(
                "{} controls of the record {id} declare the mutant's replacement in {path}, {} and {} among them, where one control is the row's mutant",
                mutants.len(),
                first.name,
                second.name
            )));
        }
    };
    if found.expected != VIOLATION {
        return Err(refusal(format!(
            "the control {} of the record {id} declares the mutant's replacement and expects {}, no violation, so the lane's run rejects nothing by it",
            found.name, found.expected
        )));
    }
    let line = format!("control {}", Quint.entry(run.checkout, &found.name)?);
    if !line.contains(run.mutant.expect) {
        return Err(refusal(format!(
            "the row's expected text, its mutant.expect, does not stand in the line by which the lane's run rejects the mutant: {line}"
        )));
    }
    Ok(line)
}

impl Arm for Quint {
    fn jobs(&self) -> &'static [&'static str] {
        &[QUINT]
    }

    /// The entry is `<case>: <declared outcome>`, the outcome being the case's expected word
    /// and its property as the checkout's runner declares them.
    ///
    /// # Errors
    ///
    /// The runner's cases cannot be listed, or the runner lists no case `name`.
    fn entry(&self, checkout: &Checkout<'_>, name: &str) -> Result<String, Fault> {
        match checkout.quint.outcomes()?.get(name) {
            Some(outcome) => Ok(format!("{name}: {outcome}")),
            None => Err(refusal(format!(
                "the Quint runner lists no case {name}, so a detail holds no declared outcome of it"
            ))),
        }
    }

    /// The arm runs no recipe: the Quint lane's run needs the lane's pinned tools, and no row
    /// is judged by a clean-tree run of it.
    ///
    /// # Errors
    ///
    /// Every call: a row of the Quint lane is judged from a stored lane run's evidence.
    fn recipe(
        &self,
        _run: &Run<'_>,
        _copy: &Scratch<'_>,
        _evidence: &Path,
    ) -> Result<Option<String>, Fault> {
        let stored = "the arm of the job quint runs no recipe of its lane: name the evidence directory of a stored lane run with EVIDENCE";
        Err(refusal(stored))
    }

    /// The plan stands where one control of the row's record is the row's mutant, by
    /// [`rejection`]. It reads the checkout's catalog and the runner's listing, no copy of the
    /// judged commit, so no signal interrupts it.
    fn planned(&self, run: &Run<'_>) -> Result<Option<String>, Fault> {
        rejection(run).map(|_| None)
    }

    /// The verdict is a mismatch with [`rejection`]'s line: the live judgment credited the
    /// record, so the lane's run gave the mutant's control its declared violation.
    fn mutant(&self, run: &Run<'_>) -> Result<Verdict, Fault> {
        Ok(Verdict {
            outcome: Outcome::Mismatch,
            detail: rejection(run)?,
            said: String::new(),
        })
    }
}
