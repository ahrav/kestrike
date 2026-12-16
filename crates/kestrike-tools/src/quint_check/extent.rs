//! The extent-allocator family covers `quint/extent.qnt` and gives each case's input texts and command.
//! Its cases are the typecheck, `safety` and one reach case per declared witness.
//! Each directed run follows with its `-reached` twin, and one mutant per invariant comes last.

use super::dispatch::{Module, WitnessModel};
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;

#[cfg(test)]
#[path = "extent_tests.rs"]
pub(super) mod tests;

const FAMILY_NAME: &str = "extent";
const BOUND: &str = "15";

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: Some(WitnessModel {
            file: "extent.qnt",
            bare_names: false,
        }),
        cases,
    },
    inputs: |case, source| forms::instance(case, source, FAMILY_NAME, BOUND, grouped),
    argv: |case, quint, directory, port, _| {
        forms::instance_argv(case, quint, directory, port, FAMILY_NAME)
    },
    binds_traces: Traces::None,
};

#[rustfmt::skip]
const BEST_FIT: &[&str] = &["reserve(3)", "reserve(2)", "reserve(1)", "release(0, 3)", "reserve(1)"];

#[rustfmt::skip]
const RUNS: [forms::Run; 4] = [
    (("bestFit", BEST_FIT),
     "st.ev == {act: \"reserve\", res: \"Indexed\", start: 6, len: 1} and \
      st.index == Set({len: 3, start: 0}, {len: 1, start: 7})"),
    (("fullIndexDrop",
      &["reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "release(0, 1)",
        "release(1, 1)", "release(3, 1)", "release(4, 1)"]),
     "st.drops == 2 and st.index == Set({len: 2, start: 6}, {len: 2, start: 3}) and \
      runs(st.free) == Set({len: 2, start: 0}, {len: 2, start: 3}, {len: 2, start: 6})"),
    (("fallback",
      &["reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "release(0, 1)",
        "release(1, 1)", "release(3, 1)", "release(4, 1)", "reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)",
        "reserve(2)"]),
     "st.ev == {act: \"reserve\", res: \"Fallback\", start: 0, len: 2} and st.index == Set() and st.free == Set()"),
    (("notHeld", &["reserve(2)", "release(1, 2)", "release(0, 2)", "release(0, 2)"]),
     "st.ev.res == \"NotHeld\" and st.free == UNITS and st.index == Set({len: 8, start: 0}) and st.held == Set()"),
];

/// Each row holds a mutant's name, the invariant that rejects it and the recipe that reaches the violation.
/// The final pair specifies the model fragment to replace and its replacement.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, &[&str], forms::Mutation); 5] = [
    ("extent-mutant-join-keeps-neighbour-key", "IndexNamesMaximalRuns",
     &["reserve(1)", "reserve(1)", "release(0, 1)", "release(1, 1)"],
     ("val apart = {...freed, index: freed.index.exclude(Set({len: start - low, start: low}, \
       {len: high - end, start: end}))}",
      "val apart = freed")),
    ("extent-mutant-split-forgets-remainder", "NoDropsMeansWholeFreeSet", &["reserve(1)"],
     (".union(if (rest.len > 0) Set(rest) else Set())}", "}")),
    ("extent-mutant-full-offer-drops-nothing", "IndexWithinCapacity",
     &["reserve(1)", "reserve(1)", "reserve(1)", "reserve(1)", "release(0, 1)", "release(2, 1)"],
     ("index: s.index.exclude(Set(least(s.index))).union(Set(r))}", "index: s.index.union(Set(r))}")),
    ("extent-mutant-indexed-fit-by-start", "PlacementFollowsFit", BEST_FIT,
     ("val best = least(indexed)", "val best = lowest(indexed)")),
    ("extent-mutant-reservation-leaves-units-free", "HeldDisjoint", &["reserve(1)"],
     ("val taken = {...s, free: s.free.exclude(units({len: n, start: from.start})),",
      "val taken = {...s, free: s.free,")),
];

pub(crate) fn recipes() -> Vec<(&'static str, &'static [&'static str])> {
    RUNS.iter().map(|&(row, _)| row).collect()
}

fn cases(model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut cases = forms::checked(
        FAMILY_NAME,
        forms::model_witnesses(FAMILY_NAME, model)?,
        &RUNS,
    )?;
    for (name, invariant, recipe, mutation) in MUTANTS {
        cases.push(forms::mutant(
            FAMILY_NAME,
            name.into(),
            invariant,
            &[recipe],
            mutation,
            None,
        )?);
    }
    Ok(cases)
}
