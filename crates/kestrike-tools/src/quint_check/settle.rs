//! Settle cases check `RECIPES[0]` and `RECIPES[1]`, then [`ROWLESS`], then `RECIPES[2]`, `RECIPES[3]`
//! and `RECIPES[4]` as directed runs, and add one mutant for each listed invariant and [`SUPERSEDE`]. Each
//! settle case's `case.qnt` holds one recipe branch per turn.

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::turned;
use crate::tools::settle_fixtures::RECIPES;

#[cfg(test)]
#[path = "settle_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "settle";
const BOUND: &str = "8";

#[rustfmt::skip]
const WITNESSES: [&str; 25] = [
    "witnessAdmitted", "witnessBusy", "witnessStale", "witnessStaleAfterRefusal", "witnessExhausted",
    "witnessPressure", "witnessSettled", "witnessSettledKept", "witnessRefused", "witnessIgnored",
    "witnessIgnoredBelowRefusal", "witnessEnded", "witnessEndedReplaced", "witnessUnbound", "witnessUnboundRaised",
    "witnessReleased", "witnessReleasedRaised", "witnessReplaced", "witnessReplacedRefusal", "witnessOlder",
    "witnessFresh", "witnessSame", "witnessSuperseded", "witnessSupersededRaised", "witnessSupersededReplaced",
];

/// The settle family checks this standalone run between the runs it takes from [`RECIPES`].
const ROWLESS: (&str, &[&str]) = ("rowless_settle", &["settle(2, false)", "refuse(2)"]);

#[rustfmt::skip]
const RUNS: [forms::Run; 6] = [
    (RECIPES[0], "st.ev.res == \"Stale\" and st.mark == 3 and st.refused == 0 and not(st.row)"),
    (RECIPES[1], "st.ev.res == \"Released\" and st.mark == 3 and st.row and st.answered.size() == 2"),
    (ROWLESS, "st.ev.res == \"Stale\" and st.mark == 2 and not(st.row) and not(witnessStaleAfterRefusal)"),
    (RECIPES[2],
        "st.ev.res == \"Released\" and st.mark == 2 and st.active == 0 and st.answered.size() == 2 and st.table.get(1) == FREE and st.table.get(2) == FREE",
    ),
    (RECIPES[3],
        "st.ev.res == \"Same\" and st.epoch == 2 and st.mark == 3 and st.refused == 0 and st.active == 0 and not(st.row) and st.answered.size() == 5",
    ),
    (RECIPES[4],
        "st.ev.res == \"Released\" and st.epoch == 2 and st.mark == 3 and st.refused == 0 and st.active == 0 and st.raised and st.answered.size() == 3 and st.table.get(1) == FREE and st.table.get(2) == FREE",
    ),
];

/// Each mutant's first field is the invariant that rejects it.
#[rustfmt::skip]
const MUTANTS: [(&str, &[&str], forms::Mutation); 3] = [
    ("AnsweredOnce", &["settle(2, false)", "admit(2, 1)"], ("    else if (g <= st.mark) \"Stale\"\n", "")),
    ("WatermarkCoversAnswered", &["admit(1, 1)", "settle(3, false)", "settle(2, false)"], (
        "val known = g <= st.mark or (st.active != 0 and g <= st.refused) or g == LIMIT",
        "val known = g <= st.mark or g == LIMIT",
    )),
    ("RefusedOnlyWhileBound", &["admit(1, 1)", "settle(3, false)", "end", "release(1)"], (
        "{...s, active: 0, mark: s.refused, row: false, refused: 0, raised: true}",
        "{...s, active: 0, mark: s.refused, row: false, raised: true}",
    )),
];

/// A supersede that clears the binding and leaves the refused generation recorded.
const SUPERSEDE: (&str, &str, &[&str], forms::Mutation) = (
    "settle-mutant-supersede-keeps-the-refusal",
    "RefusedOnlyWhileBound",
    &["admit(1, 1)", "settle(3, false)", "supersede(2)"],
    (
        "st' = {...freed(st), table: st.table.setBy(st.active, r => {...r, ended: true, unbound: true}),",
        "st' = {...st, active: 0, table: st.table.setBy(st.active, r => {...r, ended: true, unbound: true}),",
    ),
);

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = forms::checked(FAMILY_NAME, WITNESSES, &RUNS)?;
    for (invariant, recipe, mutation) in MUTANTS {
        let name = format!("{FAMILY_NAME}-mutant-{invariant}");
        cases.push(forms::mutant(
            FAMILY_NAME,
            name,
            invariant,
            &[recipe],
            mutation,
            None,
        )?);
    }
    let (name, invariant, recipe, mutation) = SUPERSEDE;
    cases.push(forms::mutant(
        FAMILY_NAME,
        name.into(),
        invariant,
        &[recipe],
        mutation,
        None,
    )?);
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, turned),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
