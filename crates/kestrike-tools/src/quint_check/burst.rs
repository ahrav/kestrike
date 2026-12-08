//! Burst cases check `RECIPES[0]` and `RECIPES[1]` as directed runs and add one mutant for each
//! listed invariant.

use super::dispatch::Module;
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::tools::burst_fixtures::RECIPES;

#[cfg(test)]
#[path = "burst_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "burst";
const BOUND: &str = "6";

#[rustfmt::skip]
const WITNESSES: [&str; 24] = [
    "witnessSent", "witnessRingFull", "witnessUncertainKept", "witnessUncertainUntaken", "witnessUncertainFreed",
    "witnessPoisoned", "witnessSendClosed", "witnessReturned", "witnessReturnedQuarantine", "witnessIdle",
    "witnessReclaimClosed", "witnessCleanup", "witnessLost", "witnessLostHolding", "witnessRecovered",
    "witnessRecoveredReleased", "witnessRecoveredReturned", "witnessDown", "witnessLostAfterRestart", "witnessHanded",
    "witnessSettled", "witnessSettledLost", "witnessUnsettled", "witnessGone",
];

#[rustfmt::skip]
const RUNS: [forms::Run; 2] = [
    (RECIPES[0],
        "st.link == \"Up\" and st.held == 0 and st.dev == 0 and st.quar == \"none\" and st.released == 1 and st.returned == 0 and st.recoveries == 1 and st.sent == 2",
    ),
    (RECIPES[1],
        "st.link == \"Lost\" and st.held == 0 and st.dev == 0 and st.gone and st.returned == 1 and st.released == 0 and st.resets == 1 and st.recoveries == 0",
    ),
];

/// Each mutant's first field is the invariant that rejects it.
#[rustfmt::skip]
const MUTANTS: [(&str, &[&str], forms::Mutation); 3] = [
    ("HeldUntilProvenStop", &["send(2, 1, \"kept\")"], (
        "val charged = if (uncertain and unc != \"freed\") 1 else 0",
        "val charged = 0",
    )),
    ("UncertainPoisons", &["send(2, 1, \"untaken\")", "send(1, 1, \"no\")"], (
        "      else if (st.quar != \"none\") {...st, ev: event(\"send\", \"Poisoned\", 0)}\n",
        "",
    )),
    ("UnprovenStopKeepsHeld", &["send(2, 1, \"untaken\")", "reclaim(false, false, \"ok\", true)"], (
        "else if (not(proven)) {...st, resets: st.resets + 1, link: \"Lost\",",
        "else if (not(proven)) {...settled, link: \"Lost\",",
    )),
];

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
