//! Grace cases take their witnesses from the model's text, check `RECIPES[0]` to `RECIPES[3]` as
//! directed runs and add the listed mutants.

use super::dispatch::{Module, WitnessModel};
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::tools::grace_fixtures::RECIPES;

#[cfg(test)]
#[path = "grace_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "grace";
const BOUND: &str = "10";

const READER_FIRST: &[&str] = RECIPES[0].1;

#[rustfmt::skip]
const RUNS: [forms::Run; 4] = [
    (RECIPES[0],
        "st.ev.res == \"Held\" and st.certified == 1 and st.stamp == 1 and st.copies.get(0) and not(st.released)",
    ),
    (RECIPES[1],
        "st.ev.res == \"Held\" and st.certified == 1 and st.stamp == 1 and st.copies.get(0) and not(st.released)",
    ),
    (RECIPES[2], "st.reused and st.certified == 2 and READERS.forall(r => not(st.copies.get(r)))"),
    (RECIPES[3], "st.ev.res == \"Terminal\" and st.pins.get(0) == 1 and st.pins.get(1) == 0 and st.era == 3"),
];

/// Each mutant holds its case name, the invariant that rejects it, its recipe and its one mutation.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, &[&str], forms::Mutation); 4] = [
    ("grace-mutant-release-at-the-certified-era", "Protected", READER_FIRST, (
        "if (s.stamp < s.certified) result(",
        "if (s.stamp <= s.certified) result(",
    )),
    (
        "grace-mutant-certify-from-an-incomplete-pass",
        "Protected",
        &["pin(1)", "observe(1)", "remove", "retire", "begin", "visit", "complete", "release"],
        ("st.pass.next == RECORDS, st' = completed(", "st.pass.next >= 1, st' = completed("),
    ),
    ("grace-mutant-bound-ignores-the-pins", "Protected", READER_FIRST, (
        "val bound = least(s.pass.start, s.pass.low)",
        "val bound = s.pass.start",
    )),
    (
        "grace-mutant-retire-before-the-removal",
        "Protected",
        &["retire", "pin(0)", "observe(0)", "begin", "visit", "visit", "complete", "release"],
        ("st.stamp == 0, not(st.visible), st' = retired(", "st.stamp == 0, st' = retired("),
    ),
];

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

pub(super) const FAMILY: Family = Family {
    constants: &[("BOUND", BOUND)],
    module: &Module {
        witness_model: Some(WitnessModel {
            file: "grace.qnt",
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
