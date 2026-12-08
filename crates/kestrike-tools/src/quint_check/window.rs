//! Window cases bound each reach case at fourteen actions, check seven directed runs and add one
//! mutant for each listed invariant.

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "window";
const BOUND: &str = "14";

#[rustfmt::skip]
const WITNESSES: [&str; 42] = [
    "witnessGet", "witnessAck", "witnessCancelFrame", "witnessRefused", "witnessNothingDue", "witnessGrantAck",
    "witnessBound", "witnessBoundDropsHeld", "witnessBoundExposesHeld", "witnessStartRepeat", "witnessStartOther",
    "witnessTooLarge", "witnessHeld", "witnessHeldBeforeStart", "witnessGap", "witnessDuplicate",
    "witnessBelowBase", "witnessAtGrant", "witnessOtherManifest", "witnessHeldBack", "witnessComplete",
    "witnessEarlyComplete", "witnessMissing", "witnessPressure", "witnessFailed", "witnessIncomplete",
    "witnessErrorIgnored", "witnessCancelled", "witnessCancelledExposed", "witnessTaken", "witnessTakeNone",
    "witnessTakenAfterComplete", "witnessRelease", "witnessReleaseAfterClose", "witnessClosed",
    "witnessCloseWaitsForCancel", "witnessRetryGet", "witnessRetryAck", "witnessDeadline",
    "witnessDeadlineExposed", "witnessSessionEnd", "witnessSessionEndKeeps",
];

const BOUND_A: &[&str] = &["poll(true)", r#"start("A")"#];

/// A recipe is the concatenation of its parts.
type Parts = &'static [&'static [&'static str]];

#[rustfmt::skip]
const RUNS: [(&str, Parts, &str); 7] = [
    ("window-run-complete",
        &[BOUND_A, &[r#"data(0, "A")"#, r#"data(1, "A")"#, "take", "release(0)", "poll(true)", r#"data(2, "A")"#,
                     "take", "take", r#"complete("A")"#, "release(1)", "release(2)", "close"]],
        r#"r.closed and r.outcome == "Complete" and r.handed == 3 and r.granted == 3"#),
    ("window-run-heldBeforeStart",
        &[&["poll(true)", r#"data(1, "A")"#, r#"data(0, "B")"#, "take", r#"start("A")"#, r#"data(0, "A")"#,
            "take", "take"]],
        "r.handed == 2 and r.base == 2 and not(r.foreign) and r.seenTo == 2"),
    ("window-run-incomplete",
        &[BOUND_A, &[r#"data(0, "A")"#, "take", r#"error("Missing")"#, "close"]],
        r#"r.closed and r.outcome == "Incomplete" and r.handed == 1"#),
    ("window-run-cancel",
        &[BOUND_A, &[r#"data(0, "A")"#, "cancel", "take", "close", "poll(true)", "close"]],
        r#"r.closed and r.outcome == "Failed" and r.handed == 0"#),
    ("window-run-otherManifest",
        &[BOUND_A, &[r#"data(0, "B")"#, r#"start("B")"#, r#"data(0, "A")"#, r#"complete("B")"#, r#"data(1, "A")"#,
                     "take", "take", "release(0)", "release(1)", "poll(true)", r#"data(2, "A")"#,
                     r#"complete("A")"#]],
        r#"r.outcome == "Complete" and r.granted == 4 and r.base == 3"#),
    ("window-run-deadline",
        &[BOUND_A, &[r#"data(1, "A")"#, "retry", "poll(true)", "deadline", "poll(true)", "close"]],
        r#"r.closed and r.outcome == "Failed" and r.ev.res == "true""#),
    ("window-run-startHoldingNothing",
        &[&[r#"start("A")"#]],
        r#"r.ev.res == "bound" and r.manifest == "A" and not(witnessBoundDropsHeld)"#),
];

/// Each mutant's first field is the invariant that rejects it.
#[rustfmt::skip]
const MUTANTS: [(&str, Parts, forms::Mutation); 5] = [
    ("InWindow", &[BOUND_A, &[r#"data(2, "A")"#]],
        ("val fits = undecided(r) and i >= r.base and i < r.granted and",
         "val fits = undecided(r) and i >= r.base and i <= r.granted and")),
    ("BoundManifest", &[&[r#"data(0, "B")"#, r#"start("A")"#]],
        ("val kept = r.held.keys().filter(i => r.held.get(i) == m)", "val kept = r.held.keys()")),
    ("InOrder", &[&[r#"data(0, "A")"#, "take"]],
        ("if (live(r) and r.handed < r.base and has(r, r.handed))",
         "if (live(r) and r.handed <= r.base and has(r, r.handed))")),
    ("CompleteNeedsAll", &[BOUND_A, &[r#"complete("A")"#]],
        ("if (live(r) and undecided(r) and r.manifest == m and r.base == N)",
         "if (live(r) and undecided(r) and r.manifest == m)")),
    ("ExposedIsIncomplete", &[BOUND_A, &[r#"data(0, "A")"#, "take", r#"error("Failed")"#]],
        (r#"outcome: if (s.handed > 0) "Incomplete" else outcome, cancelDue: cancel,"#,
         "outcome: outcome, cancelDue: cancel,")),
];

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = vec![forms::typecheck(FAMILY_NAME)?, forms::safety(FAMILY_NAME)?];
    for witness in WITNESSES {
        let mut f = forms::reach(FAMILY_NAME, witness)?.fields().clone();
        f.settings.insert("BOUND".into(), BOUND.into());
        cases.push(Case::try_from(f)?);
    }
    for (name, parts, outcome) in RUNS {
        cases.extend(forms::directed(
            FAMILY_NAME,
            name,
            &parts.concat(),
            outcome,
        )?);
    }
    for (invariant, parts, mutation) in MUTANTS {
        let name = format!("{FAMILY_NAME}-mutant-{invariant}");
        cases.push(forms::mutant(
            FAMILY_NAME,
            name,
            invariant,
            parts,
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
