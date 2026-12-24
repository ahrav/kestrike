use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::LazyLock;

use super::admit::{CATALOG, Checkout};
use super::checker::Checker;
use super::fault::Fault;
use super::pointer::module_gap;
use super::pointer_links::{record, text};
use super::pointer_sides::{Tree, spelled};
use super::row::{Arm, Run, Verdict, recorded};
use super::row_copy::Scratch;
use super::row_receipt::{Outcome, refusal};
use super::row_workspace::{CONCISE, entries, inherited, pin, stepped, unlocked, workflow};
use super::values::said;
use crate::environ;
use crate::json::{Object, Value};
use crate::judge_tlc::is_model;
use crate::tla_check::{self, Case};
use crate::tools::weaken_orderings::TERM;

#[cfg(test)]
#[path = "row_tlc_tests.rs"]
mod tests;

pub(super) struct Tlc;

pub(super) const TLC: &str = "tlc";
const MODEL_DIRECTORY: &str = "tla";
const HOSTED_STEPS: [&str; 2] = [
    "exec timeout --kill-after=60s 215m bash scripts/rust-lane.sh tlc \"$1\"",
    "exec bash scripts/rust-lane.sh summary tlc \"$1\"",
];
const WORKFLOW_VALUES: [&str; 2] = ["STABLE", "NIGHTLY"];
const COMPLETED: &str = "ok";
const LANE_EXIT: &str = "exit.txt";
const LANE_FAILURE: &str = "failure.txt";
static CASES: LazyLock<Vec<Case>> = LazyLock::new(tla_check::cases);

fn listed<'a>(cases: &'a [Case], name: &str) -> Result<&'a Case, String> {
    let found: Vec<&Case> = cases.iter().filter(|case| case.name == name).collect();
    match found[..] {
        [found] => Ok(found),
        _ => Err(format!(
            "the TLC runner lists the case {name:?} {} times, not once",
            found.len()
        )),
    }
}

fn outcome(case: &Case) -> Result<&str, String> {
    match tla_check::completes(case) {
        Ok(true) => Ok(COMPLETED),
        Ok(false) => Ok(&case.expected),
        Err(unread) => Err(format!(
            "the case {} declares an outcome that the TLC runner does not read: {unread}",
            case.name
        )),
    }
}

fn one_line<'a>(old: &'a str, new: &'a str) -> (&'a str, &'a str) {
    match (old.strip_suffix('\n'), new.strip_suffix('\n')) {
        (Some(old), Some(new)) => (old, new),
        _ => (old, new),
    }
}

fn own<'a>(run: &Run<'a>) -> Result<&'a Object, Fault> {
    let Some(id) = run.judge.record() else {
        let exact = "the arm of the job tlc judges a record, and the judge selects exact tests";
        return Err(refusal(exact));
    };
    let Some(Value::Object(held)) = record(&run.checkout.catalog, id)? else {
        return Err(refusal(format!("{CATALOG} holds no record {id}")));
    };
    if text(held, "job") != Some(TLC) {
        return Err(refusal(format!(
            "{CATALOG} holds no record {id} of the job {TLC}, which the judge names"
        )));
    }
    match module_gap(run.judge, Some(held)) {
        Some(gap) => Err(refusal(format!(
            "the row is none of its record's profile: {gap}"
        ))),
        None => Ok(held),
    }
}

fn models_held(run: &Run<'_>) -> Result<(), Fault> {
    let committed = run.side.regulars(MODEL_DIRECTORY)?;
    for (name, regular) in Tree::new(run.top, run.environ).listed(MODEL_DIRECTORY)? {
        if !is_model(OsStr::from_bytes(&name)) {
            continue;
        }
        let path = [MODEL_DIRECTORY.as_bytes(), b"/", &name].concat();
        let unheld = match (regular, committed.contains(&path)) {
            (true, true) => continue,
            (false, _) => "is no regular file there",
            (true, false) => "is no regular file of the judged commit",
        };
        return Err(refusal(format!(
            "the checkout holds {}, which {unheld}, among the models under {MODEL_DIRECTORY}, which the lane's judge reads by their names there: the run would rest on a model that the judged commit does not hold; commit it as a regular file or take it out of the checkout",
            spelled(&path)
        )));
    }
    Ok(())
}

fn ended(evidence: &Path) -> Result<(), Fault> {
    let stopped = |why: String| {
        refusal(format!(
            "the lane's judge saved a credited receipt and the lane's own end gives it no verdict: {why}"
        ))
    };
    if recorded(evidence, LANE_FAILURE)?.is_some() {
        return Err(stopped(format!(
            "the evidence holds {LANE_FAILURE}, which the lane writes where it fails"
        )));
    }
    match recorded(evidence, LANE_EXIT)? {
        Some(exit) if exit == b"0\n" => Ok(()),
        Some(exit) => Err(stopped(format!(
            "{LANE_EXIT} holds \"{}\", where a lane that ends behind its judge's credit records 0",
            exit[..exit.len().min(80)].escape_ascii()
        ))),
        None => Err(stopped(format!(
            "the evidence holds no {LANE_EXIT}, which the lane writes behind its judge"
        ))),
    }
}

fn rejection(run: &Run<'_>, cases: &[Case]) -> Result<String, Fault> {
    let (path, old, new) = (run.mutant.path, run.mutant.old, run.mutant.new);
    let held = own(run)?;
    let id = run.judge.record().unwrap_or_default();
    let controls = match held.get("controls") {
        Some(Value::Array(controls)) => controls.as_slice(),
        _ => &[],
    };
    let mut mutants: Vec<&Case> = Vec::new();
    for control in controls {
        let case = match control {
            Value::Object(control) => text(control, "test"),
            _ => None,
        };
        let Some(case) = case else {
            return Err(refusal(format!(
                "a control of the record {id} names no case, so the arm reads no replacement of it"
            )));
        };
        let found = listed(cases, case).map_err(|reason| {
            refusal(format!(
                "the arm reads a control of the record {id} of no one case: {reason}"
            ))
        })?;
        let declares = found.mutation.as_ref().is_some_and(|(was, now)| {
            one_line(was, now) == (old, new)
                && format!("{MODEL_DIRECTORY}/{}", found.target) == path
        });
        if declares && !mutants.iter().any(|mutant| mutant.name == found.name) {
            mutants.push(found);
        }
    }
    let found = match mutants[..] {
        [found] => found,
        [] => {
            return Err(refusal(format!(
                "no control of the record {id} declares the replacement of the mutant's old text by its new text in {path}"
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
    let (outcome, expect) = (outcome(found).map_err(refusal)?, run.mutant.expect);
    if !matches!(tla_check::killing(found), Ok(Some(_))) {
        return Err(refusal(format!(
            "the control {} declares the outcome {outcome:?}, which is no violation of an invariant or of an action property: the arm takes no such outcome as the rejection of a mutant",
            found.name
        )));
    }
    let line = format!("control {}: {outcome}", found.name);
    if !line.ends_with(expect) || expect.len() < outcome.len() {
        return Err(refusal(format!(
            "the row's expected text, its mutant.expect, does not end the line by which the lane's run rejects the mutant with the declared outcome of the mutant's control whole: {line}"
        )));
    }
    Ok(line)
}

impl Arm for Tlc {
    fn jobs(&self) -> &'static [&'static str] {
        &[TLC]
    }

    fn declared(&self) -> Vec<&'static str> {
        let checker = Checker::of(TLC).expect("the TLC lane has a checker");
        vec![checker.declaration()]
    }

    fn entry(&self, _checkout: &Checkout<'_>, name: &str) -> Result<String, Fault> {
        let stated = listed(&CASES, name).and_then(|found| outcome(found).map(str::to_owned));
        match stated {
            Ok(outcome) => Ok(format!("{name}: {outcome}")),
            Err(reason) => Err(refusal(format!(
                "a detail holds no declared outcome of a case of the row's record: {reason}"
            ))),
        }
    }

    fn search(
        &self,
        evidence: &Path,
        receipt: &Value,
        _clean_tree: bool,
    ) -> Result<Option<String>, Fault> {
        let selection = match receipt {
            Value::Object(receipt) => receipt.get("selection"),
            _ => None,
        };
        let (credited, reason) = match selection {
            Some(Value::Object(selection)) => (selection.get("credited"), selection.get("reason")),
            _ => (None, None),
        };
        if credited == Some(&Value::Bool(true)) {
            return ended(evidence).map(|()| None);
        }
        Err(refusal(format!(
            "the lane's judge refused the profile's run as a whole, and its receipt attributes that to no case, so the run gives no verdict on the row: {}",
            said(reason.unwrap_or(&Value::Null))
        )))
    }

    fn closing(&self, run: &Run<'_>) -> Result<(), Fault> {
        models_held(run)
    }

    fn recipe(
        &self,
        run: &Run<'_>,
        copy: &Scratch<'_>,
        evidence: &Path,
    ) -> Result<Option<String>, Fault> {
        let module = run.judge.module.unwrap_or_default();
        let mut environ = inherited(run.environ)?;
        environ::set(&mut environ, "EVIDENCE", evidence.into());
        for (name, value) in TERM.into_iter().chain([CONCISE]) {
            environ::set(&mut environ, name, value.into());
        }
        let stated = entries(&workflow(run)?)?;
        for name in WORKFLOW_VALUES {
            environ::set(&mut environ, name, pin(&stated, name)?.into());
        }
        unlocked(&environ, &copy.tree())?;
        stepped(copy, &environ, &HOSTED_STEPS, Some(module))
    }

    fn planned(
        &self,
        run: &Run<'_>,
        mutant: bool,
    ) -> Result<Result<Option<String>, String>, Fault> {
        own(run)?;
        models_held(run)?;
        if mutant {
            rejection(run, &CASES)?;
        }
        Ok(Ok(None))
    }

    fn mutant(&self, run: &Run<'_>) -> Result<Result<Verdict, String>, Fault> {
        Ok(Ok(Verdict {
            outcome: Outcome::Mismatch,
            detail: rejection(run, &CASES)?,
            said: String::new(),
        }))
    }
}
