//! [`LongRun`] judges one record of the job `long-run` on a run of that lane: the cases of the
//! inventory's `qualified` entry for it, which the lane runs by their exact ids in one test
//! target. A case's outcome is the lane's own, through the shared judgment of the command.
//!
//! The recipe of a clean-tree run is the hosted job's own: its two steps of the lane and of the
//! lane's summary, the workflow's pins and its counts of Cargo's jobs and of test threads are
//! read of the judged commit's workflow, and the place of the native install stays the caller's.
//! A mutant run reruns the record's cases, each built as the lane builds its one target, by the
//! package alone, and reads no witness line of a case.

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

/// The keys, beside `env`, by which a job or a step says how its commands run.
const SETTINGS: [&str; 4] = ["shell", "working-directory", "defaults", "container"];

/// The build of a rerun: the lane builds its target by its package alone, so the reproducer is
/// given no selection over the workspace's packages. The watchdog of a case is the lane's own
/// limit for its whole run, 30 minutes.
const RERUN_BUILD: Build = Build {
    reproducer_words: &["--watchdog", "1800"],
    lane_variables: |_| {},
};

/// `commands` is the command of each step of the job [`LONG_RUN`] of `workflow` that states one
/// on its own line, or in the folded form `>-` with its lines at one indent and none blank, those
/// lines joined by one space as YAML joins them, in the job's order. A step that states its
/// command in another form, or goes on behind its line, gives none.
///
/// # Errors
///
/// `workflow` holds no such job, or more than one; or the job gives a step what the recipe does
/// not run under: an environment entry other than `EVIDENCE`, whatever notes stand among the
/// entries, a line for the file `GITHUB_ENV` or `GITHUB_PATH`, or one of [`SETTINGS`]. What the
/// workflow states for every job outside its `env` block is not read.
fn commands(workflow: &str) -> Result<Vec<String>, Fault> {
    let unread = |why: String| {
        refusal(format!(
            "the lane's recipe is read of no job {LONG_RUN} of {WORKFLOW} at the judged commit: {why}"
        ))
    };
    let indent = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let blank = |line: &str| line.trim().is_empty();
    let heads = format!("  {LONG_RUN}:");
    let jobs = workflow.lines().skip_while(|line| *line != "jobs:");
    let found = jobs.clone().filter(|line| line.trim_end() == heads).count();
    if found != 1 {
        return Err(unread(format!(
            "the workflow holds {found} of them, not one"
        )));
    }
    let own = jobs.skip_while(|line| line.trim_end() != heads).skip(1);
    let inside = |line: &&str| blank(line) || line.trim().starts_with('#') || indent(line) > 2;
    let own: Vec<&str> = own.take_while(inside).collect();
    let mut commands = Vec::new();
    for (at, line) in own.iter().enumerate() {
        let said = line.trim_start_matches([' ', '-']);
        let depth = line.len() - said.len();
        let nested = |line: &&str| blank(line) || indent(line) > depth;
        let note = |line: &str| line.trim().starts_with('#');
        let below = own[at + 1..].iter().copied();
        let mut held = (below.clone()).take_while(|line| nested(line) || note(line));
        let mut below: Vec<&str> = below.take_while(nested).collect();
        while below.pop_if(|line| blank(line)).is_some() {}
        let kept = |line: &str| blank(line) || note(line) || line.trim().starts_with("EVIDENCE:");
        let (key, value) = said.split_once(':').unwrap_or((said, ""));
        let (key, value) = (key.trim_matches([' ', '"', '\'']), value.trim());
        let environment = key == "env" && (!value.is_empty() || !held.all(kept));
        let file = ["GITHUB_ENV", "GITHUB_PATH"]
            .iter()
            .any(|name| said.contains(name));
        if environment || file || SETTINGS.contains(&key) {
            let line = line.trim();
            return Err(unread(format!(
                "its line {line:?} gives a step what the recipe does not run under"
            )));
        }
        if key != "run" {
            continue;
        }
        let form = value.is_empty() || value.starts_with(['|', '>', '"', '\'', '*', '&']);
        match (value, &below[..]) {
            (">-", [first, ..]) => {
                let even = |line: &&str| !blank(line) && indent(line) == indent(first);
                if below.iter().all(even) {
                    let folded: Vec<&str> = below.iter().map(|line| line.trim()).collect();
                    commands.push(folded.join(" "));
                }
            }
            (_, []) if !form => commands.push(value.to_owned()),
            _ => {}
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
        let own = |(_, command): &(usize, &String)| {
            let ahead = command.strip_suffix(ends.as_str());
            ahead.is_some_and(|ahead| ahead.is_empty() || ahead.ends_with(' '))
        };
        let found: Vec<(usize, &String)> = commands.iter().enumerate().filter(own).collect();
        let [(at, command)] = found[..] else {
            return Err(refusal(format!(
                "the job {LONG_RUN} of {WORKFLOW} at the judged commit states {} steps that end in `{ends}`, not one, so the lane has no recipe",
                found.len()
            )));
        };
        if command.contains(['$', '`']) {
            return Err(refusal(format!(
                "the job {LONG_RUN} of {WORKFLOW} at the judged commit states a step with an expression, which the lane's recipe has no value for: {command}"
            )));
        }
        Ok((at, command.clone()))
    };
    let (lane, summary) = (step(LONG_RUN)?, step(&format!("summary {LONG_RUN}"))?);
    if summary.0 < lane.0 {
        return Err(refusal(format!(
            "the job {LONG_RUN} of {WORKFLOW} at the judged commit states the lane's summary ahead of the lane"
        )));
    }
    Ok([lane.1, summary.1])
}

/// `reruns` is each case of the judge's record as the reproducer takes it: under the package
/// and the target of the inventory's `qualified` entry for the lane. The admission holds the
/// record's cases to the rows of that entry.
///
/// # Errors
///
/// The inventory holds no such entry with a package and a target; and the refusals of
/// [`rerunnable`].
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
    let id = run.judge.record().unwrap_or_default();
    let own = record(&run.checkout.catalog, id)?.and_then(|own| texts(held(own, "tests")));
    let own = own.unwrap_or_default().into_iter().map(|test| Rerun {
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
