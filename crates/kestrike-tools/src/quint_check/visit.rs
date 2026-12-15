//! `cases` returns the typecheck, `safety` and one reach case for each `WITNESSES` name, in that order.
//! The two directed cases of each `RUNS` row follow, and the `MUTANTS` rows come last.

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "visit_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "visit";
const CONSTANTS: &[(&str, &str)] = &[("BOUND", "8")];

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| {
        let bindings = forms::bindings(CONSTANTS, case);
        forms::framed(case, source, FAMILY_NAME, &bindings, grouped)
    },
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};

#[rustfmt::skip]
const WITNESSES: [&str; 15] = [
    "witnessPublished", "witnessLeased", "witnessRetired", "witnessRetiredLeased", "witnessCertified",
    "witnessCertifyIdle", "witnessDropped", "witnessRead", "witnessHeldByAnchor", "witnessHeldByRight",
    "witnessNothingRetired", "witnessPartialOfThree", "witnessSecondPartial", "witnessReturned",
    "witnessReturnedDirect",
];

#[rustfmt::skip]
const THREE_EXTENTS: &[&str] =
    &["publish(0, 3, false)", "invalidate(0)", "visit", "certify", "visit", "visit", "visit", "visit"];
#[rustfmt::skip]
const RIGHT_HELD: &[&str] =
    &["publish(0, 2, true)", "invalidate(0)", "certify", "visit", "read", "release", "visit", "visit"];

#[rustfmt::skip]
const RUNS: [forms::Run; 2] = [
    (("three_extents", THREE_EXTENTS), "st.ev.res == \"Idle\" and st.ret.ver == 0 and st.charge == 0"),
    (("right_held", RIGHT_HELD), "st.ev.res == \"Returned\" and st.charge == 0"),
];

/// Each row holds the invariant that rejects the mutant `visit-mutant-<invariant>`, the recipe that
/// reaches the violation, and the original and replacement model fragments, in that order.
#[rustfmt::skip]
const MUTANTS: [(&str, &[&str], forms::Mutation); 4] = [
    ("OneExtentPerVisit", &["publish(0, 3, false)", "invalidate(0)", "certify", "visit"],
     ("{...st, ret: {...st.ret, held: st.ret.held - 1}, charge: st.charge - 1,\n          \
       ev: event(\"visit\", \"Partial\", 0, st.ret.n, st.ret.held - 1)}",
      "{...st, ret: {...st.ret, held: st.ret.held - 2}, charge: st.charge - 2,\n          \
       ev: event(\"visit\", \"Partial\", 0, st.ret.n, st.ret.held - 2)}")),
    ("BlockersHold", &["publish(0, 2, true)", "invalidate(0)", "certify", "visit"],
     ("if (st.ret.ver == 0 or blocked(st.ret))", "if (st.ret.ver == 0 or st.ret.anchor)")),
    ("SlotUntilLastExtent", &["publish(0, 1, false)", "invalidate(0)", "certify", "visit"],
     ("else {...st, ret: GONE, charge: st.charge - 1,",
      "else {...st, ret: {...st.ret, held: 0}, charge: st.charge - 1,")),
    ("ChargeFollowsExtents", &["publish(0, 2, false)", "invalidate(0)", "certify", "visit"],
     ("held: st.ret.held - 1}, charge: st.charge - 1,", "held: st.ret.held - 1}, charge: st.charge,")),
];

#[rustfmt::skip]
const BESIDE: &[&str] = &[
    "publish(0, 3, true)", "publish(1, 2, false)", "invalidate(0)", "certify", "visit", "read", "publish(0, 1, false)",
    "release", "visit", "visit", "visit", "invalidate(1)", "visit", "certify", "visit", "visit", "visit",
];

#[rustfmt::skip]
const DIRECT: &[&str] = &[
    "visit", "certify", "publish(1, 1, false)", "invalidate(1)", "certify", "visit", "visit", "publish(1, 1, true)",
    "invalidate(1)", "release", "visit", "certify", "visit",
];

pub(crate) fn recipes() -> Vec<(&'static str, &'static [&'static str])> {
    let runs = RUNS.iter().map(|&(row, _)| row);
    runs.chain([("beside", BESIDE), ("direct", DIRECT)])
        .collect()
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = forms::checked(FAMILY_NAME, WITNESSES, &RUNS)?;
    for (invariant, recipe, mutation) in MUTANTS {
        cases.push(forms::mutant(
            FAMILY_NAME,
            format!("visit-mutant-{invariant}"),
            invariant,
            &[recipe],
            mutation,
            None,
        )?);
    }
    Ok(cases)
}
