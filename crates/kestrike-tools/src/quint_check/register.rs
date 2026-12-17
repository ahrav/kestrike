//! Register cases take their witnesses from the model's text, check `RECIPES[0]` to `RECIPES[2]` as
//! directed runs and add the listed mutants.

use super::dispatch::{Module, WitnessModel};
use super::{Case, Family, Refusal, Traces, forms};
use crate::fixtures::case::grouped;
use crate::tools::register_fixtures::RECIPES;

#[cfg(test)]
#[path = "register_tests.rs"]
mod tests;

const FAMILY_NAME: &str = "register";
const BOUND: &str = "8";

#[rustfmt::skip]
const RUNS: [forms::Run; 3] = [
    (RECIPES[0],
        "st.ev.res == \"Closed\" and st.closed and st.recs.get(0).pin == 0 and st.recs.get(0).intervals == 1 and not(st.recs.get(1).claimed)",
    ),
    (RECIPES[1],
        "st.ev.res == \"Ok\" and st.recs.get(0).intervals == 2 and st.recs.get(0).pin == 0 and not(st.recs.get(0).leaked)",
    ),
    (RECIPES[2], "st.ev.res == \"Closed\" and st.closed and not(st.recs.get(0).claimed) and st.recs.get(1).claimed"),
];

/// Each mutant holds its case name, the invariant that rejects it, its recipe and its one mutation.
#[rustfmt::skip]
const MUTANTS: [(&str, &str, &[&str], forms::Mutation); 6] = [
    ("register-mutant-registration-after-the-close", "AdmittedOnlyWhileOpen", &["close", "register"], (
        "if (s.closed) result(s, \"Closed\", NONE)\n    else if (r == NONE)",
        "if (false) result(s, \"Closed\", NONE)\n    else if (r == NONE)",
    )),
    ("register-mutant-registration-across-the-close", "AdmittedOnlyWhileOpen", &["registerRacingClose"], (
        "else if (closing) result({...s, closed: true}, \"Closed\", NONE)",
        "else if (false) result({...s, closed: true}, \"Closed\", NONE)",
    )),
    ("register-mutant-entry-across-the-close", "AdmittedOnlyWhileOpen", &["register", "intervalRacingClose(0)"], (
        "val closed = s.closed or closing",
        "val closed = s.closed",
    )),
    (
        "register-mutant-refused-entry-keeps-its-pin",
        "RefusedEntryKeepsNoNewPin",
        &["register", "close", "interval(0)"],
        ("recs: s.recs.set(r, {...rec, pin: INACTIVE})}, \"Closed\", 0)", "recs: s.recs.set(r, {...rec, pin: ERA})}, \"Closed\", 0)"),
    ),
    (
        "register-mutant-entry-clears-a-leaked-pin",
        "RefusedEntryKeepsNoNewPin",
        &["register", "leak(0)", "interval(0)"],
        ("if (rec.leaked) result(s, \"Leaked\", 0)", "if (rec.leaked) result({...s, recs: s.recs.set(r, {...rec, pin: INACTIVE})}, \"Leaked\", 0)"),
    ),
    ("register-mutant-leaked-guard-drops-its-pin", "LeakedPinStays", &["register", "leak(0)"], (
        "pin: if (leaks) ERA else INACTIVE, leaked: leaks",
        "pin: INACTIVE, leaked: leaks",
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
            file: "register.qnt",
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
