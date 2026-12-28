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
const WITNESSES: [&str; 41] = [
    "witnessGet", "witnessAck", "witnessCancelFrame", "witnessRefused", "witnessNothingDue", "witnessGrantAck",
    "witnessFinalAck", "witnessFinalAckRefused", "witnessFinalAckAgain", "witnessBound", "witnessBoundAboveBase",
    "witnessTooLarge", "witnessHeld", "witnessGap", "witnessDuplicate", "witnessBelowBase", "witnessAtGrant",
    "witnessOtherManifest", "witnessHeldBack", "witnessComplete", "witnessMissing", "witnessPressure",
    "witnessFailed", "witnessIncomplete", "witnessErrorIgnored", "witnessCancelled", "witnessCancelledExposed",
    "witnessTaken", "witnessTakeNone", "witnessTakenAfterComplete", "witnessRelease",
    "witnessReleaseAfterClose", "witnessClosed", "witnessCloseWaitsForCancel", "witnessCloseWaitsForAck",
    "witnessRetryGet", "witnessRetryAck", "witnessDeadline", "witnessDeadlineExposed", "witnessSessionEnd",
    "witnessSessionEndKeeps",
];

/// The GET, then fragments 0 and 1 of manifest `A`, the first of which binds it.
const WINDOW_A: &[&str] = &["poll(true)", r#"data(0, "A")"#, r#"data(1, "A")"#];

/// The window of `A` released by one fragment, the raised grant sent and the last fragment received, which
/// decides `Complete`.
const LAST_A: &[&str] = &["take", "release(0)", "poll(true)", r#"data(2, "A")"#];

/// A recipe is the concatenation of its parts.
type Parts = &'static [&'static [&'static str]];

#[rustfmt::skip]
const RUNS: [(&str, Parts, &str); 7] = [
    ("window-run-complete",
        &[WINDOW_A, LAST_A, &["take", "take", "release(1)", "release(2)", "poll(true)", "close"]],
        r#"r.closed and r.outcome == "Complete" and r.handed == 3 and r.granted == 3"#),
    ("window-run-boundAboveBase",
        &[&["poll(true)", r#"data(1, "A")"#, r#"data(0, "B")"#, "take", r#"data(0, "A")"#, "take", "take"]],
        r#"r.handed == 2 and r.base == 2 and not(r.foreign) and r.seenTo == 2 and r.manifest == "A""#),
    ("window-run-incomplete",
        &[&["poll(true)", r#"data(0, "A")"#, "take", r#"error("Missing")"#, "close"]],
        r#"r.closed and r.outcome == "Incomplete" and r.handed == 1"#),
    ("window-run-cancel",
        &[&["poll(true)", r#"data(0, "A")"#, "cancel", "take", "close", "poll(true)", "close"]],
        r#"r.closed and r.outcome == "Failed" and r.handed == 0"#),
    ("window-run-otherManifest",
        &[&["poll(true)", r#"data(0, "A")"#, r#"data(1, "B")"#, r#"data(1, "Big")"#, r#"data(1, "A")"#, "take",
            "take", "release(0)", "release(1)", "poll(true)", r#"data(2, "A")"#]],
        r#"r.outcome == "Complete" and r.manifest == "A" and r.granted == 4 and r.base == 3"#),
    ("window-run-deadline",
        &[&["poll(true)", r#"data(1, "A")"#, "retry", "poll(true)", "deadline", "poll(true)", "close"]],
        r#"r.closed and r.outcome == "Failed" and r.ev.res == "true""#),
    ("window-run-finalAckRefused",
        &[WINDOW_A, LAST_A, &["poll(false)", "close"]],
        r#"r.ev.res == "false" and r.outcome == "Complete" and r.ackDue and not(r.closed)"#),
];

/// Each mutant's first field is the invariant that rejects it.
#[rustfmt::skip]
const MUTANTS: [(&str, Parts, forms::Mutation); 6] = [
    ("InWindow", &[&["poll(true)", r#"data(2, "A")"#]],
        ("val fits = undecided(r) and i >= r.base and i < r.granted and",
         "val fits = undecided(r) and i >= r.base and i <= r.granted and")),
    ("BoundManifest", &[&[r#"data(0, "A")"#, r#"data(1, "B")"#]],
        ("(not(bound(r)) or r.manifest == m)", "true")),
    ("InOrder", &[&[r#"data(0, "A")"#, "take"]],
        ("leases: r.leases.union(Set(r.handed)),", "leases: r.leases.union(Set(r.base)),")),
    ("CompleteNeedsAll", &[&[r#"data(0, "A")"#], LAST_A],
        ("if (undecided(s) and bound(s) and s.base == N)", "if (undecided(s) and bound(s) and s.seenTo == N)")),
    ("ExposedIsIncomplete", &[&[r#"data(0, "A")"#, "take", r#"error("Failed")"#]],
        (r#"outcome: if (s.handed > 0) "Incomplete" else outcome, cancelDue: cancel,"#,
         "outcome: outcome, cancelDue: cancel,")),
    ("ClosedOwesNothing", &[WINDOW_A, LAST_A, &["close"]],
        (r#"not(undecided(r)) and r.cancelDue == "" and not(r.ackDue)"#, r#"not(undecided(r)) and r.cancelDue == """#)),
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
