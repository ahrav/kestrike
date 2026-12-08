//! Board cases check two directed runs and two lease mutants, each rejected by
//! `OrphanConservation`. Each board case's `case.qnt` holds one recipe branch per turn.

use super::dispatch::Module;
use super::{Case, Family, Refusal, forms};
use crate::fixtures::case::turned;

#[cfg(test)]
#[path = "board_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "board";
const BOUND: &str = "12";

#[rustfmt::skip]
const WITNESSES: [&str; 12] = [
    "witnessAdmitted", "witnessGenerations", "witnessHanded", "witnessCredited", "witnessFreed",
    "witnessFreedEarlierCore", "witnessFreedBesideOpen", "witnessClosed", "witnessClosedHolding",
    "witnessAttached", "witnessAttachedClosing", "witnessOrphans",
];

#[rustfmt::skip]
const RUNS: [forms::Run; 2] = [
    (("later-generation", &[
        "admit(1)", "hand(1)", "close(1)", "admit(1)", "hand(1)", "giveBackStale(1)", "giveBack(1)", "close(1)",
    ]), "st.orphans == 0 and st.ev.res == \"Closed\" and st.leases.get(1).live == 3"),
    (("later-core", &[
        "admit(1)", "hand(1)", "hand(1)", "attach", "admit(1)", "giveBackStale(1)", "hand(1)", "giveBackStale(1)",
        "close(1)", "giveBackStale(1)",
    ]), "st.orphans == 0 and st.ev.res == \"Freed\" and st.core == 2 and st.next == 3"),
];

const INVARIANT: &str = "OrphanConservation";

const CREDITS: &str = "val credits = l.open and l.score == st.core and l.sgen == l.gen";

#[rustfmt::skip]
const MUTANTS: [(&str, &[&str], forms::Mutation); 2] = [
    ("lease-without-core", &["admit(1)", "hand(1)", "attach", "admit(1)", "giveBackStale(1)"],
        (CREDITS, "val credits = l.open and l.sgen == l.gen")),
    ("lease-without-generation", &["admit(1)", "hand(1)", "close(1)", "admit(1)", "giveBackStale(1)"],
        (CREDITS, "val credits = l.open and l.score == st.core")),
];

fn cases(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = forms::checked(FAMILY_NAME, WITNESSES, &RUNS)?;
    for (name, recipe, mutation) in MUTANTS {
        let name = format!("{FAMILY_NAME}-mutant-{name}");
        cases.push(forms::mutant(
            FAMILY_NAME,
            name,
            INVARIANT,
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
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, turned),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: false,
};
