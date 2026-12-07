use std::path::Path;

use super::dispatch::{Family, Module};
use super::extent::{Run, argv, groups, mutant, texts};
use super::{Case, InputTexts, Refusal, Settings};

#[cfg(test)]
#[path = "visit_tests.rs"]
mod tests;

const CONSTANTS: &[(&str, &str)] = &[("BOUND", "8")];

pub(super) const FAMILY: Family = Family {
    constants: CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs,
    argv: |case, quint, directory, port, _| argv("visit", case, quint, directory, port),
    binds_traces: false,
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
pub(crate) const RUNS: [Run; 2] = [
    ("visit-run-three-extents", THREE_EXTENTS, "st.ev.res == \"Idle\" and st.ret.ver == 0 and st.charge == 0"),
    ("visit-run-right-held", RIGHT_HELD, "st.ev.res == \"Returned\" and st.charge == 0"),
];

#[rustfmt::skip]
pub(super) type MutantRow =
    (&'static str, &'static [&'static str], (&'static str, &'static str), &'static [(&'static str, &'static str)]);

/// Each row holds the invariant that rejects the mutant `visit-mutant-<invariant>`, the recipe that
/// reaches the violation, the model fragment to replace with its replacement, and the mutant's settings.
#[rustfmt::skip]
const MUTANTS: [MutantRow; 4] = [
    ("OneExtentPerVisit", &["publish(0, 3, false)", "invalidate(0)", "certify", "visit"],
     ("{...st, ret: {...st.ret, held: st.ret.held - 1}, charge: st.charge - 1,\n          \
       ev: event(\"visit\", \"Partial\", 0, st.ret.n, st.ret.held - 1)}",
      "{...st, ret: {...st.ret, held: st.ret.held - 2}, charge: st.charge - 2,\n          \
       ev: event(\"visit\", \"Partial\", 0, st.ret.n, st.ret.held - 2)}"), &[]),
    ("BlockersHold", &["publish(0, 2, true)", "invalidate(0)", "certify", "visit"],
     ("if (st.ret.ver == 0 or blocked(st.ret))", "if (st.ret.ver == 0 or st.ret.anchor)"), &[]),
    ("SlotUntilLastExtent", &["publish(0, 1, false)", "invalidate(0)", "certify", "visit"],
     ("else {...st, ret: GONE, charge: st.charge - 1,",
      "else {...st, ret: {...st.ret, held: 0}, charge: st.charge - 1,"), &[]),
    ("ChargeFollowsExtents", &["publish(0, 2, false)", "invalidate(0)", "certify", "visit"],
     ("held: st.ret.held - 1}, charge: st.charge - 1,", "held: st.ret.held - 1}, charge: st.charge,"), &[]),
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

#[rustfmt::skip]
pub(crate) fn recipes() -> Vec<(&'static str, &'static [&'static str])> {
    vec![("three_extents", THREE_EXTENTS), ("right_held", RIGHT_HELD), ("beside", BESIDE), ("direct", DIRECT)]
}

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    generate(&MUTANTS)
}

pub(super) fn generate(mutants: &[MutantRow]) -> Result<Vec<Case>, Refusal> {
    let mut cases = groups("visit", &WITNESSES, &RUNS)?;
    for &(invariant, recipe, mutation, settings) in mutants {
        let name = format!("visit-mutant-{invariant}");
        cases.push(mutant(
            "visit", &name, invariant, recipe, settings, mutation,
        )?);
    }
    Ok(cases)
}

fn inputs(case: &Case, source: &Path) -> Result<InputTexts, Refusal> {
    let mut bound = Settings::default();
    for &(key, value) in CONSTANTS {
        bound.insert(key.into(), value.into());
    }
    for (key, value) in case.fields().settings.entries() {
        bound.insert(key.clone(), value.clone());
    }
    let bindings: Vec<_> = bound
        .entries()
        .iter()
        .map(|(k, v)| format!("{k} = {v}"))
        .collect();
    texts("visit", &bindings.join(", "), case, source)
}
