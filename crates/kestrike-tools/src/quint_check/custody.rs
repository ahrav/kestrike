//! Custody cases check five directed runs, add one mutant for each listed invariant, and add
//! [`CHARGED`], a second mutant of one listed invariant on that invariant's recipe.

use super::dispatch::Module;
use super::{Case, Family, Refusal, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "custody_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "custody";
const BOUND: &str = "5";

#[rustfmt::skip]
const WITNESSES: [&str; 23] = [
    "witnessSent", "witnessRingFull", "witnessExhausted", "witnessUncertainKept", "witnessUncertainUnkept",
    "witnessUncertainFreed", "witnessPoisoned", "witnessClosed", "witnessReturned", "witnessReturnedQuarantined",
    "witnessIdle", "witnessQuiet", "witnessUnproven", "witnessRecovered", "witnessRecoveredReleased",
    "witnessRecoveredReturned", "witnessDown", "witnessLostAfterRestart", "witnessKept", "witnessCloseUnproven",
    "witnessSettled", "witnessSettledAfterLost", "witnessRested",
];

const RECOVER: &str = "reclaim(false, true, true, true, true)";
const UNPROVEN: &str = "reclaim(true, false, true, true, true)";

#[rustfmt::skip]
const RUNS: [forms::Run; 5] = [
    (("kept-returns-at-the-stop", &["send(3, 1, \"kept\")", "send(1, 1, \"none\")", RECOVER, "send(1, 1, \"none\")"]),
        "st.ev.res == \"Sent\" and st.returned == 1 and st.released == 0 and st.dev == Set(3) and st.pool == Set(3)"),
    (("unkept-releases-locally", &["send(2, 0, \"unkept\")", RECOVER, "close(true)"]),
        "st.ev.res == \"Kept\" and st.released == 1 and st.local == Set(0) and st.pool == Set() and st.stops == 1"),
    (("unproven-stop-holds", &["send(2, 2, \"none\")", UNPROVEN, "send(1, 1, \"none\")", "close(true)", "devReturn"]),
        "st.link == \"Lost\" and st.dev == Set(1) and st.pool == Set(1) and st.stops == 1"),
    (("lost-quarantine-settles-at-close", &["send(2, 1, \"kept\")", UNPROVEN, "close(true)", "rest"]),
        "st.link == \"Lost\" and st.dev == Set() and st.pool == Set() and st.returned == 1 and st.stops == 2"),
    (("failed-restart", &[
        "send(1, 1, \"none\")", "reclaim(true, true, true, false, true)", "reclaim(true, true, true, true, true)",
    ]), "st.ev.res == \"Idle\" and st.link == \"Down\" and st.pool == Set() and st.stops == 2 and st.restarts == 1"),
];

/// Each mutant's first field is the invariant that rejects it.
#[rustfmt::skip]
const MUTANTS: [(&str, &[&str], forms::Mutation); 4] = [
    ("DeviceHeldStaysCharged", &["send(2, 1, \"kept\")"], (
        "val heldU = if (uncertain and fault != \"freed\")",
        "val heldU = if (uncertain and fault == \"unkept\")",
    )),
    ("ExitsOnlyByPortReturn", &["send(1, 0, \"kept\")", RECOVER], (
        "val unkept = s.q != NONE and pool.contains(s.q)",
        "val unkept = s.q != NONE",
    )),
    ("FailedRestartReturnsEvery", &["send(2, 2, \"none\")", "reclaim(true, true, true, false, true)"], (
        "    {...s, dev: Set(), pool: if (unkept)",
        "    {...s, pool: if (unkept)",
    )),
    ("UnprovenStopKeepsHeld", &["send(1, 1, \"none\")", UNPROVEN], (
        "{...episode, link: \"Lost\", stops: st.stops + 1,",
        "{...episode, link: \"Lost\", dev: Set(), pool: st.pool.exclude(st.dev), stops: st.stops + 1,",
    )),
];

/// A proven stop that empties the device and leaves its chains off the free stack: the invariant
/// whose recipe it takes from [`MUTANTS`], its name suffix and its mutation.
const CHARGED: (&str, &str, forms::Mutation) = (
    "FailedRestartReturnsEvery",
    "charged",
    (
        "    val pool = s.pool.exclude(s.dev)\n",
        "    val pool = s.pool\n",
    ),
);

fn recipe_of(
    mutants: &[(&'static str, &'static [&'static str], forms::Mutation)],
    invariant: &str,
) -> Result<&'static [&'static str], Refusal> {
    mutants
        .iter()
        .find(|(name, ..)| *name == invariant)
        .map(|&(_, recipe, _)| recipe)
        .ok_or_else(|| Refusal(format!("{FAMILY_NAME}: no mutant is named {invariant}")))
}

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
    let (invariant, suffix, mutation) = CHARGED;
    let recipe = recipe_of(&MUTANTS, invariant)?;
    let name = format!("{FAMILY_NAME}-mutant-{invariant}-{suffix}");
    cases.push(forms::mutant(
        FAMILY_NAME,
        name,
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
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: false,
};
