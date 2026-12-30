//! For the model of two owners on one controller (`quint/siblings.qnt`), `forms::checked` creates a typecheck
//! case, a `safety` case, one reach case per `WITNESSES` entry and two directed cases per `RUNS` row.
//!
//! Invariants:
//!
//! - ONE-FAILING-FORM: each of the model's six safety properties has a mutant that ends in that property's
//!   violation at its recipe's last action. `tenuresLandInOrder` has a separate mutant for each of three
//!   requirements: a start waits for the drain, a made-up completion leaves `owed` unchanged, and a posted
//!   error leaves `owed` unchanged.
//! - BOUND-HELD: the judge requires a completed safety log to report a search depth of `BOUND + 1` states,
//!   and a witness trace to contain between two and `BOUND + 1` states, inclusive.

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "siblings_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "siblings";
const BOUND: &str = "16";

#[rustfmt::skip]
const WITNESSES: [&str; 6] = [
    "witnessRestartBesideSibling", "witnessEndBehindUndrained", "witnessTenuresBehindCut",
    "witnessLossFindsBoth", "witnessKept", "witnessServesBehindOwnEnd",
];

/// A row is a run's name, its recipe and the outcome that holds at the recipe's last turn.
#[rustfmt::skip]
pub(crate) const RUNS: [forms::Run; 5] = [
    (
        ("restart_beside_sibling", &[
            "start(0)", "start(1)", "submit(0)", "stop(0)", "hit(1)", "land(0, 0)",
            "complete(0, 0, \"success\")", "giveUp(0)", "start(0)", "outlived(0)", "hit(1)",
        ]),
        "witnessRestartBesideSibling and rng(0).word == \"serving\" and not(anyOpen)",
    ),
    (
        ("undrained_ends_process", &[
            "start(0)", "start(1)", "submit(0)", "stop(0)", "overdue(0)", "giveUp(0)", "stop(1)", "giveUp(1)",
            "disable", "end",
        ]),
        "witnessEndBehindUndrained and rng(0).owed == 1 and rng(1).owed == 0 and not(anyOpen)",
    ),
    (
        ("kill_then_two_tenures", &[
            "start(0)", "start(1)", "submit(0)", "submit(1)", "kill", "land(1, 0)", "connect", "start(0)",
            "start(1)", "submit(0)",
        ]),
        "witnessTenuresBehindCut and RANGES.forall(r => rng(r).tenure == 2) and rng(0).owed == 1",
    ),
    (
        ("loss_stops_both", &["start(0)", "start(1)", "lose", "hit(1)", "poll(0)", "poll(1)"]),
        "st.ctrl == \"lost\" and RANGES.forall(r => rng(r).owner == \"stopping\" and rng(r).heard)",
    ),
    (
        ("stuck_owner_kept", &[
            "start(0)", "start(1)", "stop(0)", "stop(1)", "giveUp(1)", "overdue(0)", "keep",
        ]),
        "witnessKept and rng(0).owner == \"stopping\" and rng(0).word == \"overdue\"",
    ),
];

/// In the model's `complete`, `counts` determines whether a completion lowers the range's `owed` count.
const COUNTS: &str = "val counts = kind == \"success\"";
/// These three `disable` guards follow `counted` and the process-state guard.
const DISABLE: &str = "st.ctrl != \"disabled\", noneServes, allGaveUp,";

/// The submitted write stays in the table after owner 0 gives up its native calls.
const STOPPED: [&str; 4] = ["start(0)", "submit(0)", "stop(0)", "giveUp(0)"];
/// The write in slot 0 lands after the next tenure's start.
const LATE: [&str; 2] = ["start(0)", "land(0, 0)"];

/// A row is a mutant's case name, the invariant that rejects it, the parts of the recipe that reaches the
/// violation, the model text it replaces and the replacement.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, &[&[&str]], forms::Mutation); 10] = [
    (
        "siblings-mutant-start-ahead-of-the-drain",
        "tenuresLandInOrder",
        &[&STOPPED, &LATE],
        ("    drained(r), rng(r).tenure < TENURES,", "    rng(r).tenure < TENURES,"),
    ),
    (
        "siblings-mutant-made-up-completion-counts",
        "tenuresLandInOrder",
        &[&["start(0)", "submit(0)", "stop(0)", "complete(0, 0, \"madeup\")", "giveUp(0)"], &LATE],
        (COUNTS, "val counts = kind == \"success\" or kind == \"madeup\""),
    ),
    (
        "siblings-mutant-posted-error-counts",
        "tenuresLandInOrder",
        &[&["start(0)", "submit(0)", "complete(0, 0, \"error\")", "stop(0)", "giveUp(0)"], &LATE],
        (COUNTS, "val counts = kind == \"success\" or kind == \"error\""),
    ),
    (
        "siblings-mutant-submit-on-the-other-range",
        "writesStayInRange",
        &[&["start(0)", "submit(0)", "land(0, 0)"]],
        ("unit: r, landed: false", "unit: 1 - r, landed: false"),
    ),
    (
        "siblings-mutant-disable-spares-the-sibling",
        "resetEndsEveryTenure",
        &[&["start(0)", "start(1)", "stop(0)", "giveUp(0)", "disable"]],
        (DISABLE, "st.ctrl != \"disabled\", allGaveUp,"),
    ),
    (
        "siblings-mutant-loss-stops-one-owner",
        "lossReachesEvery",
        &[&["start(0)", "start(1)", "lose", "poll(0)", "poll(1)", "hit(1)"]],
        (
            "owner: if (lost) \"stopping\" else old.owner",
            "owner: if (lost and r == 0) \"stopping\" else old.owner",
        ),
    ),
    (
        "siblings-mutant-disable-ahead-of-a-give-up",
        "disableWaitsForEvery",
        &[&["start(0)", "stop(0)", "disable", "poll(0)"]],
        (DISABLE, "st.ctrl != \"disabled\", noneServes,"),
    ),
    (
        "siblings-mutant-end-with-a-write-open",
        "noEndWithOpenCommand",
        &[&["start(0)", "submit(0)", "stop(0)", "end"]],
        (
            "action end = all {counted, st.proc == \"running\", st.ctrl == \"disabled\",",
            "action end = all {counted, st.proc == \"running\", noneServes,",
        ),
    ),
    (
        "siblings-mutant-disable-ahead-of-an-overdue-owner",
        "disableWaitsForEvery",
        &[&["start(0)", "stop(0)", "overdue(0)", "disable", "poll(0)"]],
        (" and rng(r).word != \"overdue\")", ")"),
    ),
    (
        "siblings-mutant-older-tenure-moves-the-word",
        "resetEndsEveryTenure",
        &[&["start(0)", "stop(0)", "giveUp(0)", "start(0)", "outlived(0)", "disable"]],
        ("if (own == old.tenure) \"quiet\"", "if (own < old.tenure) \"quiet\""),
    ),
];

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let checked = forms::checked(FAMILY_NAME, WITNESSES, &RUNS)?;
    let mut cases = forms::bounded(FAMILY_NAME, BOUND, &WITNESSES, checked)?;
    for (name, invariant, parts, mutation) in MUTANTS {
        cases.push(forms::mutant(
            FAMILY_NAME,
            name.into(),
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
