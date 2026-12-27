//! For the Starting-order model (`quint/starting.qnt`), `forms::checked` creates a typecheck case, a `safety`
//! case, one reach case per `WITNESSES` entry and two directed cases per `RUNS` row.
//!
//! Invariants:
//!
//! - ONE-TABLE: the directed runs are the first rows of the fixture tool's `RECIPES`, so the trace the
//!   replay reads under a run's name follows the recipe the model checker ran under that name.
//! - ONE-FAILING-FORM: each of the model's four safety properties has a mutant that ends in that property's
//!   violation, and `startingFirst` has one for each action that records its history: `serve` and `leave`.
//! - BOUND-HELD: the free safety case declares the depth of a complete search of `BOUND` steps, and each free
//!   witness a trace of two states to `BOUND + 1`, so the judge refuses a completed log of another depth and a
//!   witness trace past the bound. Each case takes its bound by its name, wherever the listing holds it.

use std::collections::BTreeSet;

use super::dispatch::Module;
use super::{Case, Depth, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::json::Integer;
use crate::tools::starting_fixtures::RECIPES;

#[cfg(test)]
#[path = "starting_tests.rs"]
pub(super) mod tests;

const FAMILY_NAME: &str = "starting";
const BOUND: &str = "16";

#[rustfmt::skip]
const WITNESSES: [&str; 21] = [
    "witnessFirstStart", "witnessZeroTick", "witnessWake", "witnessTickKeeps", "witnessAnnounced", "witnessServed",
    "witnessTaken", "witnessKilled", "witnessLeftPublished", "witnessLeftUnpublished", "witnessAccepted",
    "witnessRetried", "witnessAbandoned", "witnessRestartBehindKill", "witnessStartingBehindHandOver",
    "witnessUntakenReplaced", "witnessForwarded", "witnessStopKeeps", "witnessStoppedAtOnce",
    "witnessStoppedBehindKill", "witnessStoppedBehindLeave",
];

#[rustfmt::skip]
const RUNS: [forms::Run; 3] = [
    (RECIPES[0], "witnessRestartBehindKill and st.child == 2 and st.cell == NONE"),
    (RECIPES[1], "st.sup == \"Running\" and st.behind == \"leave\" and st.agent == {inc: 2, phase: \"Starting\"}"),
    (RECIPES[2], "witnessUntakenReplaced and st.cell == {inc: 2, phase: \"Starting\"} and not(st.replaced)"),
];

/// The model's rule for a tick that starts an incarnation.
const DUE: &str = "val due = st.sup == \"Idle\" or (st.sup == \"Backoff\" and now >= st.until)";
/// When `st.sup` is `HandingOver` and `now >= st.until`, a tick starts a successor while the caller still
/// holds the publish try.
const OVER_HAND_OVER: &str = "val due = st.sup == \"Idle\" or ((st.sup == \"Backoff\" or st.sup == \"HandingOver\") and now >= st.until)";

/// The guard of the model's `leave` with the line that follows it: an incarnation leaves behind its `Starting`
/// status alone.
const LEAVE_BEHIND_STARTING: &str =
    "    all {counted, alive, st.announced,\n      st' = if (st.sup == \"Stopping\") {...left,";
/// A `leave` with no such guard, so a final status leaves ahead of the incarnation's `Starting` status.
const LEAVE_AT_ANY_TIME: &str =
    "    all {counted, alive,\n      st' = if (st.sup == \"Stopping\") {...left,";

/// A row is a mutant's case name, the invariant that rejects it, the recipe that reaches the violation, the
/// model text it replaces and the replacement.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, &[&str], forms::Mutation); 5] = [
    (
        "starting-mutant-hand-over-after-start",
        "finalNeverReplacesSuccessor",
        &["tick(1)", "announce", "leave(false)", "tick(1)", "announce", "handOver(true)"],
        (DUE, OVER_HAND_OVER),
    ),
    (
        "starting-mutant-final-status-taken-late",
        "takenInOrder",
        &["tick(1)", "announce", "leave(false)", "tick(1)", "announce", "take", "handOver(true)", "take"],
        (DUE, OVER_HAND_OVER),
    ),
    (
        "starting-mutant-start-over-a-running-incarnation",
        "oneAtATime",
        &["tick(1)", "tick(1)"],
        (DUE, "val due = st.sup == \"Idle\" or st.sup == \"Running\" or (st.sup == \"Backoff\" and now >= st.until)"),
    ),
    (
        "starting-mutant-serve-before-starting",
        "startingFirst",
        &["tick(1)", "serve"],
        ("action serve = all {counted, alive, st.announced,", "action serve = all {counted, alive,"),
    ),
    (
        "starting-mutant-leave-before-starting",
        "startingFirst",
        &["tick(1)", "leave(true)"],
        (LEAVE_BEHIND_STARTING, LEAVE_AT_ANY_TIME),
    ),
];

/// `bounded` gives the family's free cases their bounds, each by its name: the safety case the depth of a
/// complete search of `BOUND` steps, and the reach case of each witness a trace past its first state. Every
/// other case of `cases` stays as it is, wherever it stands.
///
/// # Errors
///
/// `bounded` returns a `Refusal` where `cases` holds the safety case or a witness's reach case twice or
/// lacks one, and the refusal of a case the bound does not fit.
fn bounded(mut cases: Vec<Case>) -> Result<Vec<Case>, Refusal> {
    let bound: u64 = BOUND.parse().expect("BOUND is a decimal literal");
    let safety = format!("{FAMILY_NAME}-safety");
    let reach = format!("{FAMILY_NAME}-reach-");
    let mut given = BTreeSet::new();
    for case in &mut cases {
        let mut fields = case.fields().clone();
        let witness = fields.name.strip_prefix(&reach);
        if fields.name == safety {
            fields.depth = Some(Depth::after(&Integer::from(bound)));
        } else if witness.is_some_and(|witness| WITNESSES.contains(&witness)) {
            fields.after = Some(Integer::from(1u64));
        } else {
            continue;
        }
        if !given.insert(fields.name.clone()) {
            return Err(Refusal(format!(
                "{}: the case is listed twice",
                fields.name
            )));
        }
        *case = Case::try_from(fields)?;
    }
    if given.len() != 1 + WITNESSES.len() {
        return Err(Refusal(format!(
            "{FAMILY_NAME}: {} cases take a bound, not the safety case and the reach case of each of the \
             {} witnesses",
            given.len(),
            WITNESSES.len()
        )));
    }
    Ok(cases)
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = bounded(forms::checked(FAMILY_NAME, WITNESSES, &RUNS)?)?;
    for (name, invariant, recipe, mutation) in MUTANTS {
        cases.push(forms::mutant(
            FAMILY_NAME,
            name.into(),
            invariant,
            &[recipe],
            mutation,
            None,
        )?);
    }
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
