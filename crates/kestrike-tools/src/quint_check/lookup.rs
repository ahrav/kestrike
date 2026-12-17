//! Lookup cases take their witnesses from the model's text, check `RECIPES[0]` to `RECIPES[2]` as
//! directed runs and add the listed mutants.

use super::dispatch::{Module, WitnessModel};
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::tools::lookup_fixtures::RECIPES;

#[cfg(test)]
#[path = "lookup_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "lookup";
const BOUND: &str = "8";

#[rustfmt::skip]
const RUNS: [forms::Run; 3] = [
    (RECIPES[0],
        "st.ev.serviced == 1 and st.objs.get(1).phase == \"Returned\" and st.objs.get(2).rights == 1 and st.names.get(0) == 2",
    ),
    (RECIPES[1],
        "st.objs.get(1).phase == \"Returned\" and st.ev.released == 1 and st.ev.serviced == 1 and not(st.bad)",
    ),
    (RECIPES[2],
        "st.closed and st.late and st.objs.get(2).phase == \"Retired\" and IDS.forall(id => st.objs.get(id).rights == 0)",
    ),
];

/// Each mutant holds its case name, the invariant that rejects it, its recipe and its one mutation.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, &[&str], forms::Mutation); 6] = [
    ("lookup-mutant-hit-on-the-replaced-object", "HitOnVisible", &["publish(0)", "replace(0)", "lookup(0)"], (
        "val id = s.names.get(k)",
        "val id = if (s.names.get(k) > 1) s.names.get(k) - 1 else s.names.get(k)",
    )),
    ("lookup-mutant-hit-on-the-other-key", "HitOnVisible", &["publish(0)", "publish(1)", "lookup(0)"], (
        "val id = s.names.get(k)",
        "val id = s.names.get(1 - k)",
    )),
    ("lookup-mutant-hit-after-the-removal", "HitOnVisible", &["publish(0)", "remove(0)", "lookup(0)"], (
        "{...s, era: s.era + 1, names: s.names.set(k, NONE),",
        "{...s, era: s.era + 1, names: s.names,",
    )),
    ("lookup-mutant-hit-past-the-deadline", "HitOnVisible", &["publish(0)", "expire", "lookup(0)"], (
        "else if (s.late) result(s, \"Expired\", NONE)",
        "else if (false) result(s, \"Expired\", NONE)",
    )),
    ("lookup-mutant-hit-after-the-close", "HitOnVisible", &["publish(0)", "close", "lookup(0)"], (
        "if (s.closed) result(s, \"Closed\", NONE)",
        "if (false) result(s, \"Closed\", NONE)",
    )),
    (
        "lookup-mutant-return-under-a-lease",
        "HitRetained",
        &["publish(0)", "lookup(0)", "remove(0)", "certify", "service"],
        ("phase: if (not(anchored) and o.rights == 0) \"Returned\" else o.phase}", "phase: if (not(anchored)) \"Returned\" else o.phase}"),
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
            file: "lookup.qnt",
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
