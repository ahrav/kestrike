//! Reclaim cases take their witnesses from the model's text, check `RECIPES[0]` to `RECIPES[3]` as
//! directed runs and add the listed mutants.

use super::dispatch::{Module, WitnessModel};
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::tools::reclaim_fixtures::RECIPES;

#[cfg(test)]
#[path = "reclaim_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "reclaim";
const BOUND: &str = "11";

const ANCHOR_LAST: &[&str] = RECIPES[0].1;
const PINNED: &[&str] = RECIPES[2].1.split_at(6).0;

#[rustfmt::skip]
const RUNS: [forms::Run; 4] = [
    (RECIPES[0],
        "st.ev.returned and st.ev.released and st.phase == \"Free\" and st.certified == 2 and st.returns == 1",
    ),
    (RECIPES[1], "st.ev.returned and not(st.ev.released) and st.phase == \"Free\" and st.returns == 1"),
    (RECIPES[2], "st.ev.returned and st.ev.released and st.certified == 2 and st.phase == \"Free\""),
    (RECIPES[3], "st.inc == 3 and st.phase == \"Resident\" and st.era == 3 and st.rights == 1"),
];

/// Each mutant holds its case name, the invariant that rejects it, the parts its recipe joins and
/// its one mutation.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, &[&[&str]], forms::Mutation); 5] = [
    ("reclaim-mutant-return-under-a-right", "ReadersPrecedeReuse", &[&["retire", "certify", "certify", "service"]], (
        "val returns = not(anchored) and s.rights == 0",
        "val returns = not(anchored)",
    )),
    ("reclaim-mutant-bound-ignores-the-pins", "ReadersPrecedeReuse", &[PINNED], (
        "val bound = least(s.pass.start, s.pass.low)",
        "val bound = s.pass.start",
    )),
    ("reclaim-mutant-release-at-the-certified-era", "ReadersPrecedeReuse", &[PINNED], (
        "val releases = s.anchored and s.stamp < s.certified",
        "val releases = s.anchored and s.stamp <= s.certified",
    )),
    ("reclaim-mutant-return-keeps-the-slot-retired", "ReturnsOnce", &[ANCHOR_LAST, &["service"]], (
        "phase: if (returns) \"Free\" else s.phase,",
        "phase: s.phase,",
    )),
    ("reclaim-mutant-republish-keeps-the-incarnation", "ReusedAsNext", &[ANCHOR_LAST, &["republish"]], (
        "result({...s, inc: s.inc + 1, phase: \"Resident\"",
        "result({...s, inc: s.inc, phase: \"Resident\"",
    )),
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
            recipe,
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
            file: "reclaim.qnt",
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
