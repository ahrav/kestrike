//! [`LongRun`] judges one record of the job `long-run` on a run of that lane: the cases of the
//! inventory's `qualified` entry for it, which the lane runs by their exact ids in one test
//! target. A case's outcome is the lane's own, through the shared judgment of the command.
//!
//! The recipe of a clean-tree run is the hosted job's own: its two steps of the lane and of the
//! lane's summary, and the values of the names that those steps read, are read of the judged
//! commit's workflow. A mutant run reruns the record's cases, each built as the lane builds its
//! one target, by the package alone.

use std::path::Path;

use super::admit::{Checkout, INVENTORY, WORKFLOW};
use super::command::judged;
use super::fault::Fault;
use super::pointer_links::{record, texts};
use super::row::{Arm, Run, Verdict};
use super::row_copy::Scratch;
use super::row_loom::held;
use super::row_receipt::refusal;
use super::row_workspace::{
    Build, CONCISE, Rerun, entries, housed, inherited, pin, pinned, rerun, rerunnable, stepped,
    surveyed, unlocked, unrerunnable, workflow,
};
use super::unheld::LANE_SCRIPT;
use crate::environ;
use crate::json::{Text, Value};
use crate::tools::weaken_orderings::TERM;

#[cfg(test)]
#[path = "row_long_run_tests.rs"]
mod tests;

/// The arm of the job [`LONG_RUN`].
pub(super) struct LongRun;

pub(super) const LONG_RUN: &str = "long-run";

/// The names of the workflow's `env` block, beside its pins ([`pinned`]), whose values the lane's
/// steps run under.
const COUNTS: [&str; 2] = ["CARGO_BUILD_JOBS", "RUST_TEST_THREADS"];

/// The build of a rerun: the lane builds its target by its package alone, so the reproducer is
/// given no selection over the workspace's packages. The watchdog of a case is the lane's own
/// limit for its whole run, 30 minutes.
const RERUN_BUILD: Build = Build {
    reproducer_words: &["--watchdog", "1800"],
    lane_variables: |_| {},
};

/// `commands` is the command of each step of the job [`LONG_RUN`] of `workflow` that states one
/// as a plain value or in the folded form `>-`, its lines joined by one space, in the job's
/// order. A step that states its command in another form gives none.
///
/// # Errors
///
/// `workflow` holds no such job, or more than one; or a line of the job names one of [`COUNTS`]:
/// the hosted step can then run under another value than the workflow's.
fn commands(workflow: &str) -> Result<Vec<String>, Fault> {
    let unread = |why: String| {
        refusal(format!(
            "the lane's recipe is read of no job {LONG_RUN} of {WORKFLOW} at the judged commit: {why}"
        ))
    };
    let indent = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let blank = |line: &str| {
        let said = line.trim();
        said.is_empty() || said.starts_with('#')
    };
    let lines: Vec<&str> = workflow.lines().collect();
    let heads = format!("  {LONG_RUN}:");
    let jobs = lines.iter().position(|line| *line == "jobs:");
    let jobs = jobs.map_or(&[][..], |at| &lines[at..]);
    let found = jobs.iter().filter(|line| line.trim_end() == heads).count();
    if found != 1 {
        return Err(unread(format!(
            "the workflow holds {found} of them, not one"
        )));
    }
    let own = jobs.iter().skip_while(|line| line.trim_end() != heads);
    let own = own
        .skip(1)
        .take_while(|line| blank(line) || indent(line) > 2);
    let own: Vec<&str> = own.copied().filter(|line| !blank(line)).collect();
    for name in COUNTS {
        if let Some(line) = own.iter().find(|line| line.contains(name)) {
            let line = line.trim();
            return Err(unread(format!("its line {line:?} names {name}")));
        }
    }
    let mut commands = Vec::new();
    for (at, line) in own.iter().enumerate() {
        let said = line.trim_start_matches([' ', '-']);
        let Some(value) = said.strip_prefix("run:").map(str::trim) else {
            continue;
        };
        let depth = line.len() - said.len();
        match value {
            ">-" => {
                let folded = own[at + 1..].iter().take_while(|line| indent(line) > depth);
                let folded: Vec<&str> = folded.map(|line| line.trim()).collect();
                commands.push(folded.join(" "));
            }
            _ if value.is_empty() || value.starts_with(['|', '>', '"', '\'']) => {}
            _ => commands.push(value.to_owned()),
        }
    }
    Ok(commands)
}

/// `steps` is the two steps by which the hosted job runs the lane and then its summary, as
/// `workflow` states them.
///
/// # Errors
///
/// The refusals of [`commands`]; the job states not one step of each of the two, or the summary
/// ahead of the lane; or a step holds an expression that the hosted workflow fills in.
fn steps(workflow: &str) -> Result<[String; 2], Fault> {
    let commands = commands(workflow)?;
    let step = |words: &str| {
        let ends = format!("bash {LANE_SCRIPT} {words}");
        let own = |command: &&String| {
            let ahead = command.strip_suffix(ends.as_str());
            ahead.is_some_and(|ahead| ahead.is_empty() || ahead.ends_with(' '))
        };
        let found = commands.iter().filter(own).count();
        let at = commands.iter().position(|command| own(&command));
        match at.filter(|_| found == 1) {
            Some(at) if !commands[at].contains(['$', '`']) => Ok(at),
            Some(at) => Err(refusal(format!(
                "the job {LONG_RUN} of {WORKFLOW} at the judged commit states a step with an expression, which the lane's recipe has no value for: {}",
                commands[at]
            ))),
            None => Err(refusal(format!(
                "the job {LONG_RUN} of {WORKFLOW} at the judged commit states {found} steps that end in `{ends}`, not one, so the lane has no recipe"
            ))),
        }
    };
    let [lane, summary] = [step(LONG_RUN)?, step(&format!("summary {LONG_RUN}"))?];
    if summary < lane {
        return Err(refusal(format!(
            "the job {LONG_RUN} of {WORKFLOW} at the judged commit states the lane's summary ahead of the lane"
        )));
    }
    Ok([lane, summary].map(|at| commands[at].clone()))
}

/// `reruns` is each case of the judge's record as the reproducer takes it: under the package
/// and the target of the inventory's `qualified` entry for the lane.
///
/// # Errors
///
/// The inventory holds no such entry with a package and a target; a case of the record stands in
/// no row of the entry, so the lane runs no such case; and the refusals of [`rerunnable`].
fn reruns<'a>(run: &Run<'a>) -> Result<Vec<Rerun<'a>>, Fault> {
    let lane = held(&run.checkout.inventory, "qualified").and_then(|lanes| held(lanes, LONG_RUN));
    let named = |name: &str| match lane.and_then(|lane| held(lane, name)) {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    };
    let (Some(package), Some(target)) = (named("crate"), named("target")) else {
        return Err(refusal(format!(
            "{INVENTORY} declares no qualified lane {LONG_RUN} with a crate and a target"
        )));
    };
    let rows = match lane.and_then(|lane| held(lane, "rows")) {
        Some(Value::Array(rows)) => rows.as_slice(),
        _ => &[],
    };
    let cases = |holder: &'a Value| texts(held(holder, "tests")).unwrap_or_default();
    let listed: Vec<&str> = rows.iter().flat_map(cases).collect();
    let id = run.judge.record().unwrap_or_default();
    let own = record(&run.checkout.catalog, id)?.map_or_else(Vec::new, cases);
    if let Some(test) = own.iter().find(|test| !listed.contains(test)) {
        return Err(refusal(format!(
            "no row of the qualified lane {LONG_RUN} of {INVENTORY} lists the case {test} of the record {id}, so the lane runs no such case"
        )));
    }
    let own = own.into_iter().map(|test| Rerun {
        package,
        target,
        test,
    });
    rerunnable(run, own.collect())
}

impl Arm for LongRun {
    fn jobs(&self) -> &'static [&'static str] {
        &[LONG_RUN]
    }

    fn entry(&self, _checkout: &Checkout<'_>, name: &str) -> Result<String, Fault> {
        Ok(format!("{name} ... ok"))
    }

    fn recipe(
        &self,
        run: &Run<'_>,
        copy: &Scratch<'_>,
        evidence: &Path,
    ) -> Result<Option<String>, Fault> {
        let workflow = workflow(run)?;
        let steps = steps(&workflow)?;
        let mut environ = inherited(run.environ)?;
        housed(&mut environ, run.environ, &copy.fresh("home")?);
        environ::set(&mut environ, "EVIDENCE", evidence.into());
        for (name, value) in TERM.into_iter().chain([CONCISE]) {
            environ::set(&mut environ, name, value.into());
        }
        pinned(&mut environ, &workflow)?;
        let stated = entries(&workflow)?;
        for name in COUNTS {
            environ::set(&mut environ, name, pin(&stated, name)?.into());
        }
        unlocked(&environ, copy)?;
        let steps = steps.each_ref().map(String::as_str);
        let stopped = stepped(copy, &environ, &steps, None, true)?;
        if stopped.is_some() {
            return Ok(stopped);
        }
        copy.stands()?;
        let checkout_top = copy.tree();
        let checkout = Checkout::read(&checkout_top)?;
        let (job, revision) = (Text::from(LONG_RUN), Text::from(run.commit));
        let lane = ("receipt", &job, None, evidence, None, false);
        judged(&checkout, lane, Vec::new(), &revision, &environ)?;
        Ok(None)
    }

    fn planned(
        &self,
        run: &Run<'_>,
        mutant: bool,
    ) -> Result<Result<Option<String>, String>, Fault> {
        if !mutant {
            return Ok(Ok(None));
        }
        let tests = reruns(run)?;
        let listing = match surveyed(run)? {
            Ok(listing) => listing,
            Err(interrupted) => return Ok(Err(interrupted)),
        };
        let first = tests.first();
        match first.and_then(|rerun| unrerunnable(&listing, rerun.package, rerun.target)) {
            Some(reason) => Err(refusal(reason)),
            None => Ok(Ok(None)),
        }
    }

    fn mutant(&self, run: &Run<'_>) -> Result<Result<Verdict, String>, Fault> {
        let tests = reruns(run)?;
        Scratch::within(run.top, run.environ, run.commit, |copy| {
            rerun(run, copy, &tests, &RERUN_BUILD).map(Ok)
        })
    }
}
