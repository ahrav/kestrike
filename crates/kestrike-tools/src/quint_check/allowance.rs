//! Allowance cases check two directed runs and add one mutant for each listed invariant. Each case
//! binds every constant of [`CONSTANTS`].

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "allowance_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "allowance";
const CONSTANTS: [(&str, &str); 2] = [("BOUND", "8"), ("T", "2")];

#[rustfmt::skip]
const WITNESSES: [&str; 13] = [
    "witnessPublished", "witnessLeased", "witnessPublishPressure", "witnessReplaced", "witnessReplacePressure",
    "witnessRetired", "witnessPastAllowance", "witnessCertified", "witnessDropped", "witnessReturned",
    "witnessReturnRestoresClaims", "witnessHeldAfterCertify", "witnessIdle",
];

#[rustfmt::skip]
const RUNS: [forms::Run; 2] = [
    (("mass-invalidation", &[
        "publish(0, false)", "publish(1, false)", "publish(2, false)", "invalidate(0)", "invalidate(1)",
        "invalidate(2)", "publish(3, false)", "certify", "visit", "publish(3, false)",
    ]), "st.ev.res == \"Published\" and st.charge == 0"),
    (("reader-held", &[
        "publish(0, true)", "publish(1, false)", "invalidate(0)", "certify", "visit", "replace(1)",
        "publish(2, false)", "release", "certify", "visit",
    ]), "st.ev.res == \"Returned\" and st.charge == 0"),
];

const PRESSURED: &[&str] = &[
    "publish(0, false)",
    "publish(1, false)",
    "publish(2, false)",
    "invalidate(0)",
    "invalidate(1)",
    "replace(2)",
];

type Mutant = (
    &'static str,
    &'static [&'static str],
    forms::Mutation,
    &'static [(&'static str, &'static str)],
);

/// Each mutant entry lists the invariant that rejects it, the recipe that exposes the violation,
/// the mutation, and the case settings, in that order.
#[rustfmt::skip]
const MUTANTS: [Mutant; 3] = [
    ("PressureGatesClaims", PRESSURED, (
        "if (st.charge >= T) {...st, ev: event(\"replace\", \"RetiredPressure\", key, 0)}",
        "if (st.charge >= T + 1) {...st, ev: event(\"replace\", \"RetiredPressure\", key, 0)}",
    ), &[]),
    ("RefusalChangesNothing", PRESSURED, (
        "if (st.charge >= T) {...st, ev: event(\"replace\", \"RetiredPressure\", key, 0)}",
        "if (st.charge >= T) {...st, vis: st.vis.set(key, ABSENT), ev: event(\"replace\", \"RetiredPressure\", key, 0)}",
    ), &[]),
    ("ChargeCountsRetired", &["publish(0, false)", "invalidate(0)", "certify", "visit"], (
        "charge: st.charge - gone.size(),",
        "charge: st.charge,",
    ), &[]),
];

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = forms::checked(FAMILY_NAME, WITNESSES, &RUNS)?;
    for (invariant, recipe, mutation, settings) in MUTANTS {
        let name = format!("{FAMILY_NAME}-mutant-{invariant}");
        let mutant = forms::mutant(FAMILY_NAME, name, invariant, &[recipe], mutation, None)?;
        cases.push(forms::settled(mutant, settings)?);
    }
    Ok(cases)
}

pub(super) const FAMILY: Family = Family {
    constants: &CONSTANTS,
    module: &Module {
        witness_model: None,
        cases,
    },
    inputs: |case, source| {
        let bindings = forms::bindings(&CONSTANTS, case);
        forms::framed(case, source, FAMILY_NAME, &bindings, grouped)
    },
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};
