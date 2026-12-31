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

/// The build of a rerun: the lane builds its target by its package alone, so the reproducer is
/// given no selection over the workspace's packages. The watchdog of a case is the lane's own
/// limit for its whole run, 30 minutes.
const RERUN_BUILD: Build = Build {
    reproducer_words: &["--watchdog", "1800"],
    lane_variables: |_| {},
};

/// The keys by which the job says when and where a hosted runner takes it, and those by which a
/// step names itself, bounds itself or gives an action its input. None changes what a command of
/// the recipe runs under: the recipe's copy stands in the place of the job's checkout.
const PASSED: [&[&str]; 2] = [
    &["if", "needs", "runs-on", "timeout-minutes"],
    &["name", "timeout-minutes", "with"],
];

/// The actions of the job: the one makes the checkout, and the other saves the evidence.
const ACTIONS: [&str; 2] = ["actions/checkout@", "actions/upload-artifact@"];

fn blank(line: &str) -> bool {
    line.trim().is_empty()
}

fn note(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// `command` is the text that a `run` key states: `value` on the key's own line, or, in the
/// folded form `>-`, the lines of `below` at one indent and none blank, joined by one space as
/// YAML joins them. Every other form gives none: a value that goes on behind its line, and one
/// that opens with another character than a letter.
fn command(value: &str, below: &[&str]) -> Option<String> {
    let end = below.iter().rposition(|line| !blank(line));
    let below = &below[..end.map_or(0, |end| end + 1)];
    match (value, below) {
        (">-", [first, ..]) => {
            let even = |line: &&str| !blank(line) && indent(line) == indent(first);
            let folded: Vec<&str> = below.iter().map(|line| line.trim()).collect();
            below.iter().all(even).then(|| folded.join(" "))
        }
        (_, []) if value.starts_with(|first: char| first.is_ascii_alphabetic()) => {
            Some(value.to_owned())
        }
        _ => None,
    }
}

/// `commands` is the command of each step of the job [`LONG_RUN`] of `workflow` that states one,
/// in the job's order.
///
/// # Errors
///
/// `workflow` holds no such job, or more than one; or the job holds a line that this reader does
/// not know, since such a line can change what the lane runs under. It knows, each in its bare
/// form and at its own depth: the keys of [`PASSED`], the job's `steps`, the job's `env` with
/// `EVIDENCE` alone, a step of one of [`ACTIONS`], the condition `always()` and a `run` that
/// [`command`] reads. It knows no line with a character outside printable ASCII, since YAML and
/// this reader part a line in other places at a tab, a carriage return or another space, and,
/// but for a note, none that a quoted text, a list or a map stands open behind, since the job
/// goes on at any depth there.
///
/// What the workflow states for every job outside its `env` block is not read.
fn commands(workflow: &str) -> Result<Vec<String>, Fault> {
    let unread = |why: String| {
        refusal(format!(
            "the lane's recipe is read of no job {LONG_RUN} of {WORKFLOW} at the judged commit: {why}"
        ))
    };
    let unknown = |line: &str| {
        let line = line.trim();
        unread(format!("its line {line:?} is none that the recipe knows"))
    };
    let heads = format!("  {LONG_RUN}:");
    let jobs = workflow.lines().skip_while(|line| *line != "jobs:");
    let found = jobs.clone().filter(|line| line.trim_end() == heads).count();
    if found != 1 {
        return Err(unread(format!(
            "the workflow holds {found} of them, not one"
        )));
    }
    let own = jobs.skip_while(|line| line.trim_end() != heads).skip(1);
    let own: Vec<&str> = own
        .take_while(|line| blank(line) || note(line) || indent(line) > 2)
        .collect();
    let printable = |line: &str| line.bytes().all(|byte| matches!(byte, b' '..=b'~'));
    let whole = |line: &str| {
        let count = |held: char| line.matches(held).count();
        let closed = count('[') == count(']') && !line.replace("${{", "").contains('{');
        closed && count('"') % 2 == 0 && count('\'') % 2 == 0
    };
    let readable = |line: &str| printable(line) && (note(line) || whole(line));
    if let Some(line) = own.iter().find(|line| !readable(line)) {
        return Err(unknown(line));
    }
    let mut commands = Vec::new();
    let mut rest = &own[..];
    while let [line, behind @ ..] = rest {
        rest = behind;
        if blank(line) || note(line) {
            continue;
        }
        let step = (line.strip_prefix("      - ")).or_else(|| line.strip_prefix("        "));
        let depth = if step.is_some() { 8 } else { 4 };
        let said = step.or_else(|| line.strip_prefix("    "));
        let said = said.unwrap_or_default().trim_end();
        let bare = || said.strip_suffix(':').map(|key| (key, ""));
        let (key, value) = said.split_once(": ").or_else(bare).unwrap_or_default();
        let value = value.trim();
        let held = |line: &&&str| blank(line) || indent(line) > depth;
        let (below, behind) = rest.split_at(rest.iter().take_while(held).count());
        let evidence =
            |line: &&str| blank(line) || note(line) || line.starts_with("      EVIDENCE: ");
        let known = match (step.is_some(), key) {
            (false, "steps") => value.is_empty(),
            (false, "env") => value.is_empty() && below.iter().all(evidence),
            (true, "uses") => ACTIONS.iter().any(|action| value.starts_with(action)),
            (true, "if") => value == "always()" && below.iter().all(|line| blank(line)),
            (true, "run") => {
                let command = command(value, below);
                let known = command.is_some();
                commands.extend(command);
                known
            }
            (step, key) => PASSED[usize::from(step)].contains(&key),
        };
        if !known {
            return Err(unknown(line));
        }
        if key != "steps" {
            rest = behind;
        }
    }
    Ok(commands)
}

/// `ahead` is what `command` holds ahead of `words`, where it ends in them as words of its own.
fn ahead<'a>(command: &'a str, words: &str) -> Option<&'a str> {
    let ahead = command.strip_suffix(words)?;
    (ahead.is_empty() || ahead.ends_with(' ')).then_some(ahead)
}

/// `steps` is the two steps by which the hosted job runs the lane and then its summary, as
/// `workflow` states them.
///
/// # Errors
///
/// The refusals of [`commands`]; a command holds a character outside those of a plain word, by
/// which a shell can read a value or a second command in it; a step states another command than
/// one of the job's four, the toolchains, the lane, its summary and its receipt, or the
/// toolchains' one behind more than a time limit, so what a step that the recipe leaves out does
/// to the lane is not known; the job states not one step of each of the lane and its summary; or
/// it states the summary ahead of the lane.
fn steps(workflow: &str) -> Result<[String; 2], Fault> {
    let refused = |why: String| {
        refusal(format!(
            "the job {LONG_RUN} of {WORKFLOW} at the judged commit states {why}"
        ))
    };
    let commands = commands(workflow)?;
    let summary = format!("summary {LONG_RUN}");
    let [toolchains, lane, summary] =
        ["toolchains", LONG_RUN, &summary].map(|words| format!("bash {LANE_SCRIPT} {words}"));
    let receipt = format!("bash scripts/tool.sh verify-receipts credit --job {LONG_RUN} ");
    let limit = |word: &str| {
        let value =
            word.starts_with("--") || word.starts_with(|first: char| first.is_ascii_digit());
        ["exec", "timeout"].contains(&word) || (value && !word.contains('/'))
    };
    for command in &commands {
        let plain = |held: char| held.is_ascii_alphanumeric() || " ./=_-".contains(held);
        if !command.chars().all(plain) {
            return Err(refused(format!(
                "a step whose command is more than plain words, which the lane's recipe does not read: {command}"
            )));
        }
        let bounded =
            ahead(command, &toolchains).is_some_and(|ahead| ahead.split_whitespace().all(limit));
        let run = [&lane, &summary]
            .iter()
            .any(|words| ahead(command, words).is_some());
        if !run && !bounded && !command.starts_with(&receipt) {
            return Err(refused(format!(
                "a step that the lane's recipe does not know: {command}"
            )));
        }
    }
    let one = |words: &str| {
        let found: Vec<usize> = (commands.iter().enumerate())
            .filter_map(|(at, command)| ahead(command, words).map(|_| at))
            .collect();
        match found[..] {
            [at] => Ok(at),
            _ => Err(refused(format!(
                "{} steps that end in `{words}`, not one, so the lane has no recipe",
                found.len()
            ))),
        }
    };
    let (lane, summary) = (one(&lane)?, one(&summary)?);
    if summary < lane {
        return Err(refused("the lane's summary ahead of the lane".to_owned()));
    }
    Ok([commands[lane].clone(), commands[summary].clone()])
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
